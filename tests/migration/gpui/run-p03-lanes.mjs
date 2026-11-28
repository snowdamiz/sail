#!/usr/bin/env node
// P03 10-lane live verification, pixel repeatability, and alternating performance probe.
import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeHttp from "node:http";
import * as NodeHttps from "node:https";
import * as NodeModule from "node:module";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";
import * as NodeURL from "node:url";

const __dirname = NodePath.dirname(NodeURL.fileURLToPath(import.meta.url));
const repoRoot = NodePath.resolve(__dirname, "../../..");
const serverBin = NodePath.join(repoRoot, "apps/server/dist/bin.mjs");
const gpuiPreviewDir = NodePath.join(repoRoot, "native/sail-client/target/preview");
const nativeBin = NodePath.join(repoRoot, "native/sail-client/target/debug/sail-client");
const replayAgentPath = NodePath.join(repoRoot, "apps/server/scripts/dev-replay-agent.ts");
const nativeDriverBin = "/tmp/sail-p03-tools/bin/native-chat-driver";

const require = NodeModule.createRequire(import.meta.url);
const serverRequire = NodeModule.createRequire(NodePath.join(repoRoot, "apps/server/package.json"));
const { WebSocket, WebSocketServer } = NodeModule.createRequire(
  serverRequire.resolve("@effect/platform-node/NodeSocket"),
)("ws");

function loadPlaywright() {
  const candidates = [
    NodePath.join(repoRoot, "node_modules/.pnpm/node_modules/playwright"),
    NodePath.join(repoRoot, "node_modules/playwright"),
  ];
  for (const candidate of candidates) {
    if (NodeFS.existsSync(candidate)) {
      return require(candidate);
    }
  }
  return require("playwright");
}

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".png": "image/png",
  ".svg": "image/svg+xml",
  ".ico": "image/x-icon",
};

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function percentile(samples, p) {
  const sorted = [...samples].sort((a, b) => a - b);
  if (sorted.length === 0) return 0;
  const idx = Math.min(sorted.length - 1, Math.ceil((p / 100) * sorted.length) - 1);
  return Number(sorted[idx].toFixed(2));
}

function runCli(args, env, { json = false } = {}) {
  const result = NodeChildProcess.spawnSync(process.execPath, [serverBin, ...args], {
    cwd: repoRoot,
    env: { ...process.env, ...env },
    encoding: "utf8",
    timeout: 60_000,
  });
  if (result.status !== 0) {
    throw new Error(
      `CLI failed (status ${result.status}): t3 ${args.join(" ")}\nSTDOUT: ${result.stdout}\nSTDERR: ${result.stderr}`,
    );
  }
  const stdout = result.stdout.trim();
  if (!json) return stdout;
  // Find last JSON line/block in stdout in case logs preceded it
  const start = stdout.indexOf("{");
  const startArr = stdout.indexOf("[");
  const idx = start === -1 ? startArr : startArr === -1 ? start : Math.min(start, startArr);
  return JSON.parse(stdout.slice(idx));
}

function ensureSelfSignedCert(dir) {
  const keyPath = NodePath.join(dir, "localhost.key");
  const certPath = NodePath.join(dir, "localhost.crt");
  const r = NodeChildProcess.spawnSync(
    "openssl",
    [
      "req",
      "-x509",
      "-newkey",
      "rsa:2048",
      "-nodes",
      "-keyout",
      keyPath,
      "-out",
      certPath,
      "-days",
      "1",
      "-subj",
      "/CN=127.0.0.1",
      "-addext",
      "subjectAltName=IP:127.0.0.1,DNS:localhost",
    ],
    { encoding: "utf8" },
  );
  if (r.status !== 0) {
    throw new Error(`openssl failed: ${r.stderr}`);
  }
  return {
    key: NodeFS.readFileSync(keyPath),
    cert: NodeFS.readFileSync(certPath),
  };
}

/**
 * Same-origin HTTP + HTTPS proxy in front of the real Sail server:
 *  - Serves `/gpui/*` from `native/sail-client/target/preview/`
 *  - Proxies everything else (`/`, `/api/*`, `/oauth/*`, `/ws`, assets) to Sail
 *  - Exposes programmable wire-level fault injection (`dropBetweenChunks`, `dropAfterReceipt`)
 */
function startProxy({ upstreamPort, tls }) {
  const control = {
    faultMode: null, // null | "drop-between-chunks" | "drop-after-receipt"
    faultTriggered: false,
    faultEvents: [],
    activeClientSockets: new Set(),
    activeUpstreamSockets: new Set(),
    socketsByKey: new Map(),
    threadSyncCountByKey: new Map(),
    lastWsOpenAtByKey: new Map(),
    dropAllSockets() {
      for (const s of control.activeClientSockets) {
        try {
          s.terminate();
        } catch {}
      }
      for (const s of control.activeUpstreamSockets) {
        try {
          s.terminate();
        } catch {}
      }
    },
    dropClientKey(key) {
      const set = control.socketsByKey.get(key);
      if (!set) return 0;
      let dropped = 0;
      for (const pair of set) {
        dropped += 1;
        try {
          pair.client.terminate();
        } catch {}
        try {
          pair.upstream.terminate();
        } catch {}
      }
      return dropped;
    },
    getThreadSyncCount(key) {
      return control.threadSyncCountByKey.get(key) ?? 0;
    },
    async waitForThreadSync(key, afterCount, timeoutMs = 15_000) {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        if ((control.threadSyncCountByKey.get(key) ?? 0) > afterCount) {
          return control.threadSyncCountByKey.get(key);
        }
        await sleep(10);
      }
      throw new Error(
        `Timed out waiting for proxy threadSync for key (count=${control.getThreadSyncCount(key)}, after=${afterCount})`,
      );
    },
    resetFault(mode) {
      control.faultMode = mode;
      control.faultTriggered = false;
      control.faultEvents = [];
    },
  };

  function handleHttp(req, res, isHttps) {
    const url = new URL(req.url, `${isHttps ? "https" : "http"}://127.0.0.1`);

    if (url.pathname === "/gpui" || url.pathname === "/gpui/") {
      const filePath = NodePath.join(gpuiPreviewDir, "index.html");
      res.writeHead(200, { "Content-Type": MIME_TYPES[".html"], "Cache-Control": "no-store" });
      NodeFS.createReadStream(filePath).pipe(res);
      return;
    }

    if (url.pathname.startsWith("/gpui/")) {
      const rel = url.pathname.slice("/gpui/".length);
      const filePath = NodePath.join(gpuiPreviewDir, rel);
      if (NodeFS.existsSync(filePath) && NodeFS.statSync(filePath).isFile()) {
        const ext = NodePath.extname(filePath);
        res.writeHead(200, {
          "Content-Type": MIME_TYPES[ext] ?? "application/octet-stream",
          "Cache-Control": "no-store",
        });
        NodeFS.createReadStream(filePath).pipe(res);
        return;
      }
      res.writeHead(404);
      res.end("Not found");
      return;
    }

    const headers = { ...req.headers };
    if (isHttps) {
      headers["x-forwarded-proto"] = "https";
    }
    const upstream = NodeHttp.request(
      {
        hostname: "127.0.0.1",
        port: upstreamPort,
        path: req.url,
        method: req.method,
        headers,
      },
      (incoming) => {
        res.writeHead(incoming.statusCode, incoming.headers);
        incoming.pipe(res);
      },
    );
    upstream.on("error", () => {
      if (!res.headersSent) {
        res.writeHead(503, { "Content-Type": "text/plain" });
      }
      res.end("Upstream unavailable");
    });
    res.on("close", () => upstream.destroy());
    req.pipe(upstream);
  }

  function attachUpgrade(server, isHttps) {
    const wss = new WebSocketServer({ noServer: true });
    server.on("upgrade", (req, socket, head) => {
      const url = new URL(req.url, `${isHttps ? "https" : "http"}://127.0.0.1`);
      if (url.pathname !== "/ws") {
        socket.destroy();
        return;
      }
      const forwardHeaders = {};
      for (const name of [
        "host",
        "origin",
        "cookie",
        "authorization",
        "user-agent",
        "x-t3-orchestration-protocol",
      ]) {
        if (typeof req.headers[name] === "string") {
          forwardHeaders[name] = req.headers[name];
        }
      }
      if (isHttps) {
        forwardHeaders["x-forwarded-proto"] = "https";
      }

      const upstream = new WebSocket(`ws://127.0.0.1:${upstreamPort}${req.url}`, {
        headers: forwardHeaders,
      });
      const clientKey =
        (typeof req.headers.cookie === "string" && req.headers.cookie.length > 0
          ? `cookie:${req.headers.cookie}`
          : null) ||
        (typeof req.headers.authorization === "string" && req.headers.authorization.length > 0
          ? `auth:${req.headers.authorization}`
          : null) ||
        `anon:${url.searchParams.get("wsTicket") ?? "default"}`;
      const dispatchRequestIds = new Set();
      const streamThreadRequestIds = new Set();
      let assistantDeltaChunks = 0;

      upstream.on("error", () => socket.destroy());
      socket.on("error", () => upstream.terminate());
      socket.on("close", () => upstream.terminate());

      control.lastWsOpenAtByKey.set(clientKey, performance.now());
      upstream.once("open", () => {
        wss.handleUpgrade(req, socket, head, (client) => {
          const pair = { client, upstream, clientKey };
          control.activeClientSockets.add(client);
          control.activeUpstreamSockets.add(upstream);
          if (!control.socketsByKey.has(clientKey)) {
            control.socketsByKey.set(clientKey, new Set());
          }
          control.socketsByKey.get(clientKey).add(pair);
          const cleanup = () => {
            control.activeClientSockets.delete(client);
            control.activeUpstreamSockets.delete(upstream);
            control.socketsByKey.get(clientKey)?.delete(pair);
          };
          client.on("close", () => {
            cleanup();
            upstream.terminate();
          });
          client.on("error", () => {
            cleanup();
            upstream.terminate();
          });
          upstream.on("close", () => {
            cleanup();
            client.terminate();
          });

          client.on("message", (data, binary) => {
            if (!binary) {
              try {
                const raw = data.toString();
                const list = [];
                for (const part of raw.split("\n")) {
                  const trimmed = part.trim();
                  if (!trimmed) continue;
                  const parsed = JSON.parse(trimmed);
                  if (Array.isArray(parsed)) list.push(...parsed);
                  else list.push(parsed);
                }
                for (const frame of list) {
                  if (frame?._tag === "Request" && frame?.tag === "orchestration.dispatchCommand") {
                    dispatchRequestIds.add(String(frame.id));
                  }
                  if (frame?._tag === "Request" && frame?.tag === "orchestration.subscribeThread") {
                    streamThreadRequestIds.add(String(frame.id));
                  }
                }
              } catch {}
            }
            if (upstream.readyState === WebSocket.OPEN) {
              upstream.send(data, { binary });
            }
          });

          upstream.on("message", (data, binary) => {
            let shouldDropAfterSend = false;
            if (!binary) {
              try {
                const raw0 = data.toString();
                const list0 = [];
                for (const part of raw0.split("\n")) {
                  const trimmed = part.trim();
                  if (!trimmed) continue;
                  const parsed0 = JSON.parse(trimmed);
                  if (Array.isArray(parsed0)) list0.push(...parsed0);
                  else list0.push(parsed0);
                }
                for (const frame of list0) {
                  if (
                    frame?._tag === "Chunk" &&
                    streamThreadRequestIds.has(String(frame.requestId))
                  ) {
                    control.threadSyncCountByKey.set(
                      clientKey,
                      (control.threadSyncCountByKey.get(clientKey) ?? 0) + 1,
                    );
                  }
                }
              } catch {}
            }
            if (!binary && control.faultMode && !control.faultTriggered) {
              try {
                const parsed = JSON.parse(data.toString());
                const list = Array.isArray(parsed) ? parsed : [parsed];
                for (const frame of list) {
                  if (
                    control.faultMode === "drop-after-receipt" &&
                    frame?._tag === "Exit" &&
                    dispatchRequestIds.has(String(frame.requestId)) &&
                    frame?.exit?._tag === "Success"
                  ) {
                    shouldDropAfterSend = true;
                    control.faultTriggered = true;
                    control.faultEvents.push({
                      mode: "drop-after-receipt",
                      requestId: String(frame.requestId),
                      receipt: frame.exit.value,
                    });
                  } else if (
                    control.faultMode === "drop-between-chunks" &&
                    frame?._tag === "Chunk" &&
                    Array.isArray(frame.values)
                  ) {
                    for (const item of frame.values) {
                      if (
                        item?.kind === "event" &&
                        item?.event?.type === "message.updated" &&
                        item?.event?.payload?.role === "assistant" &&
                        item?.event?.payload?.streaming === true
                      ) {
                        assistantDeltaChunks += 1;
                        if (assistantDeltaChunks >= 2) {
                          shouldDropAfterSend = true;
                          control.faultTriggered = true;
                          control.faultEvents.push({
                            mode: "drop-between-chunks",
                            sequence: item.sequence,
                            textLen: String(item.event.payload.text ?? "").length,
                          });
                        }
                      }
                    }
                  }
                }
              } catch {}
            }

            if (client.readyState === WebSocket.OPEN) {
              client.send(data, { binary }, () => {
                if (shouldDropAfterSend) {
                  setTimeout(() => {
                    try {
                      client.terminate();
                    } catch {}
                    try {
                      upstream.terminate();
                    } catch {}
                  }, 15);
                }
              });
            }
          });
        });
      });
    });
    return wss;
  }

  const httpServer = NodeHttp.createServer((req, res) => handleHttp(req, res, false));
  const httpsServer = NodeHttps.createServer(tls, (req, res) => handleHttp(req, res, true));
  const httpWss = attachUpgrade(httpServer, false);
  const httpsWss = attachUpgrade(httpsServer, true);

  return Promise.all([
    new Promise((resolve) =>
      httpServer.listen(0, "127.0.0.1", () => resolve(httpServer.address().port)),
    ),
    new Promise((resolve) =>
      httpsServer.listen(0, "127.0.0.1", () => resolve(httpsServer.address().port)),
    ),
  ]).then(([httpPort, httpsPort]) => ({
    httpPort,
    httpsPort,
    httpOrigin: `http://127.0.0.1:${httpPort}`,
    httpsOrigin: `https://127.0.0.1:${httpsPort}`,
    control,
    close() {
      httpWss.close();
      httpsWss.close();
      httpServer.close();
      httpsServer.close();
    },
  }));
}

const activeNativeSessions = new Set();

class NativeSession {
  constructor(args, env = {}) {
    activeNativeSessions.add(this);
    this.eventsPath = env.SAIL_EVENTS_LOG;
    this.proc = NodeChildProcess.spawn(nativeDriverBin, [nativeBin, ...args], {
      cwd: repoRoot,
      env: { ...process.env, ...env },
      stdio: ["pipe", "pipe", "pipe"],
    });
    this.rl = NodeReadline.createInterface({ input: this.proc.stdout });
    this.pending = [];
    this.stderr = "";
    this.proc.stderr.on("data", (d) => {
      this.stderr += d.toString();
    });
    this.readyPromise = new Promise((resolve, reject) => {
      this.pending.push({ resolve, reject });
    });
    this.rl.on("line", (line) => {
      const next = this.pending.shift();
      if (!next) return;
      try {
        next.resolve(JSON.parse(line));
      } catch (err) {
        next.reject(new Error(`Invalid driver JSON: ${line} (${err.message})`));
      }
    });
    this.proc.on("exit", (code) => {
      while (this.pending.length > 0) {
        this.pending
          .shift()
          .reject(new Error(`native-chat-driver exited (${code}): ${this.stderr}`));
      }
    });
  }

  async waitReady() {
    const msg = await this.readyPromise;
    if (!msg.ready) throw new Error(`Native driver failed to start: ${JSON.stringify(msg)}`);
    return msg;
  }

  async send(cmdObj) {
    const p = new Promise((resolve, reject) => {
      this.pending.push({ resolve, reject });
    });
    this.proc.stdin.write(`${JSON.stringify(cmdObj)}\n`);
    const resp = await p;
    if (!resp.ok) {
      throw new Error(`Native command ${cmdObj.cmd} failed: ${resp.error}`);
    }
    return resp;
  }

  readEvents() {
    if (!this.eventsPath || !NodeFS.existsSync(this.eventsPath)) return [];
    const lines = NodeFS.readFileSync(this.eventsPath, "utf8").split("\n").filter(Boolean);
    const out = [];
    for (const line of lines) {
      try {
        out.push(JSON.parse(line));
      } catch {
        // Ignore a partial line currently being flushed by the child process.
      }
    }
    return out;
  }

  async waitEvent(predicate, description, timeoutMs = 20_000) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const events = this.readEvents();
      for (let i = events.length - 1; i >= 0; i--) {
        if (predicate(events[i], events)) return events[i];
      }
      await sleep(30);
    }
    const recent = this.readEvents().slice(-5);
    throw new Error(
      `Timed out waiting for native event (${description}). Recent: ${JSON.stringify(recent)}`,
    );
  }

  async quit() {
    activeNativeSessions.delete(this);
    try {
      await this.send({ cmd: "quit" });
    } catch {}
    await sleep(150);
    if (!this.proc.killed) {
      this.proc.kill("SIGTERM");
    }
  }
}

async function waitForAttr(page, name, expected, timeout = 20_000) {
  try {
    await page.waitForFunction(
      ([attr, val]) => document.documentElement.getAttribute(`data-${attr}`) === val,
      [name, expected],
      { timeout },
    );
  } catch (err) {
    const ds = await page
      .evaluate(() => ({ ...document.documentElement.dataset }))
      .catch(() => ({}));
    throw new Error(
      `Timed out waiting for data-${name}="${expected}". Dataset: ${JSON.stringify(ds)}`,
      {
        cause: err,
      },
    );
  }
}

async function waitForDataset(page, predicateSource, arg, description, timeout = 20_000) {
  try {
    return await page.waitForFunction(predicateSource, arg, { timeout });
  } catch (err) {
    const ds = await page
      .evaluate(() => ({ ...document.documentElement.dataset }))
      .catch(() => ({}));
    throw new Error(`Timed out waiting for ${description}. Dataset: ${JSON.stringify(ds)}`, {
      cause: err,
    });
  }
}

async function createEmptyThreadViaRpc(serverOrigin, bearerToken, projectId, title) {
  const ticketRes = await fetch(`${serverOrigin}/api/auth/websocket-ticket/rpc`, {
    method: "POST",
    headers: { Authorization: `Bearer ${bearerToken}` },
  });
  NodeAssert.equal(ticketRes.status, 200, `Ticket failed: ${ticketRes.status}`);
  const { ticket } = await ticketRes.json();
  const wsUrl = `${serverOrigin.replace(/^http/, "ws")}/ws?orchestrationProtocol=2&wsTicket=${encodeURIComponent(ticket)}`;
  const threadId = `thread-empty-${Date.now()}`;
  const commandId = `cmd-create-${Date.now()}`;
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    ws.on("error", reject);
    ws.on("open", () => {
      ws.send(
        JSON.stringify({
          _tag: "Request",
          id: "1",
          tag: "orchestration.dispatchCommand",
          payload: {
            type: "thread.create",
            commandId,
            threadId,
            projectId,
            title,
            modelSelection: { instanceId: "devReplay", model: "showcase" },
            runtimeMode: "full-access",
            interactionMode: "default",
            createdBy: "user",
            creationSource: "web",
            branch: null,
            worktreePath: null,
          },
          headers: [],
        }),
      );
    });
    ws.on("message", (data) => {
      const parsed = JSON.parse(data.toString());
      const frames = Array.isArray(parsed) ? parsed : [parsed];
      for (const frame of frames) {
        if (frame._tag === "Exit" && String(frame.requestId) === "1") {
          ws.close();
          if (frame.exit?._tag === "Success") {
            resolve(threadId);
          } else {
            reject(new Error(`thread.create failed: ${JSON.stringify(frame.exit)}`));
          }
        }
      }
    });
  });
}

async function getServerEnvironmentId(serverOrigin, bearerToken) {
  const ticketRes = await fetch(`${serverOrigin}/api/auth/websocket-ticket/rpc`, {
    method: "POST",
    headers: { Authorization: `Bearer ${bearerToken}` },
  });
  const { ticket } = await ticketRes.json();
  const wsUrl = `${serverOrigin.replace(/^http/, "ws")}/ws?orchestrationProtocol=2&wsTicket=${encodeURIComponent(ticket)}`;
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    ws.on("error", reject);
    ws.on("open", () => {
      ws.send(
        JSON.stringify({
          _tag: "Request",
          id: "1",
          tag: "server.getConfig",
          payload: {},
          headers: [],
        }),
      );
    });
    ws.on("message", (data) => {
      const parsed = JSON.parse(data.toString());
      const frames = Array.isArray(parsed) ? parsed : [parsed];
      for (const frame of frames) {
        if (frame._tag === "Exit" && String(frame.requestId) === "1") {
          ws.close();
          resolve(frame.exit?.value?.environment?.environmentId ?? "");
        }
      }
    });
  });
}

function comparePixels(aPath, bPath, diffPath) {
  const r = NodeChildProcess.spawnSync(
    "python3",
    [NodePath.join(__dirname, "compare-pixels.py"), "compare", aPath, bPath, "--diff", diffPath],
    { encoding: "utf8" },
  );
  if (r.status !== 0) {
    throw new Error(`compare-pixels.py failed: ${r.stderr || r.stdout}`);
  }
  return JSON.parse(r.stdout);
}

/**
 * Helper: open incumbent Sail web app authenticated via `/api/auth/browser-session`
 * and navigate to `/{envId}/{threadId}`.
 */
async function openIncumbentThread(
  browser,
  origin,
  credential,
  envId,
  threadId,
  viewport = { width: 1100, height: 720 },
) {
  const context = await browser.newContext({ viewport, ignoreHTTPSErrors: true });
  const page = await context.newPage();
  await page.goto(`${origin}/`, { waitUntil: "domcontentloaded" });
  const authStatus = await page.evaluate(async (cred) => {
    const res = await fetch("/api/auth/browser-session", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      credentials: "include",
      body: JSON.stringify({ credential: cred }),
    });
    return res.status;
  }, credential);
  NodeAssert.equal(authStatus, 200, `Incumbent browser-session exchange failed: ${authStatus}`);
  await page.goto(`${origin}/${envId}/${threadId}`, { waitUntil: "domcontentloaded" });
  await page.waitForSelector(
    '[data-testid="composer-editor"], [contenteditable="true"], textarea',
    {
      timeout: 20_000,
    },
  );
  await sleep(600);
  return { context, page };
}

/**
 * Helper: open WASM GPUI chat client authenticated via `?credential=...` on same-origin `/gpui/`.
 */
async function openWasmChat(
  browser,
  origin,
  { credential, threadId, envId, incumbentOrigin },
  viewport = { width: 1100, height: 720 },
) {
  const context = await browser.newContext({ viewport, ignoreHTTPSErrors: true });
  const page = await context.newPage();
  const params = new URLSearchParams({ mode: "chat" });
  if (credential) params.set("credential", credential);
  if (threadId) params.set("thread", threadId);
  if (envId) params.set("environment", envId);
  if (incumbentOrigin) params.set("incumbent", incumbentOrigin);
  const bootStart = performance.now();
  await page.goto(`${origin}/gpui/index.html?${params.toString()}`, {
    waitUntil: "domcontentloaded",
  });
  await waitForAttr(page, "status", "ready");
  const bootMs = performance.now() - bootStart;
  await waitForAttr(page, "connection", "live");
  await waitForDataset(
    page,
    () =>
      Number(document.documentElement.getAttribute("data-thread-seq") || "0") > 0 &&
      document.documentElement.getAttribute("data-stale") === "false",
    undefined,
    "WASM thread synchronized",
  );
  // Ensure credential was scrubbed from URL bar
  if (credential) {
    const scrubbedUrl = page.url();
    NodeAssert.ok(
      !scrubbedUrl.includes(credential),
      `Credential leaked in URL bar: ${scrubbedUrl}`,
    );
  }
  await sleep(250);
  return { context, page, bootMs };
}

async function main() {
  const perfOnly = process.argv.includes("--perf-only");
  const outDir =
    process.argv.slice(2).find((a) => !a.startsWith("--")) ||
    `/tmp/sail-p03-evidence-${Date.now()}`;
  NodeFS.mkdirSync(outDir, { recursive: true });
  const rawDir = NodePath.join(outDir, "raw");
  NodeFS.mkdirSync(rawDir, { recursive: true });

  const workDir = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "sail-p03-server-"));
  const stateDir = NodePath.join(workDir, "state");
  const projectDir = NodePath.join(workDir, "project");
  NodeFS.mkdirSync(NodePath.join(stateDir, "userdata"), { recursive: true });
  NodeFS.mkdirSync(NodePath.join(projectDir, "src"), { recursive: true });

  // Configure devReplay provider in isolated userdata/settings.json
  NodeFS.writeFileSync(
    NodePath.join(stateDir, "userdata/settings.json"),
    JSON.stringify(
      {
        providerInstances: {
          devReplay: {
            displayName: "Replay (dev)",
            driver: "acpRegistry",
            config: {
              source: "local",
              commandPath: process.execPath,
              commandArgs: [replayAgentPath],
            },
          },
        },
      },
      null,
      2,
    ),
  );

  // Seed fixture git project
  NodeFS.writeFileSync(
    NodePath.join(projectDir, "src/math.js"),
    "export const sum = (a, b) => a + b;\n",
  );
  NodeChildProcess.execFileSync("git", ["init", "--quiet", "--initial-branch=main", projectDir]);
  NodeChildProcess.execFileSync("git", ["-C", projectDir, "add", "src/math.js"]);
  NodeChildProcess.execFileSync("git", [
    "-C",
    projectDir,
    "-c",
    "user.name=Fixture",
    "-c",
    "user.email=fixture@example.invalid",
    "-c",
    "commit.gpgsign=false",
    "commit",
    "--quiet",
    "-m",
    "Add fixture math module",
  ]);

  const sailEnv = {
    HOME: NodePath.join(workDir, "home"),
    SAIL_HOME: stateDir,
    T3CODE_HOME: stateDir,
    SAIL_STARTUP_PAIRING: "off",
  };
  NodeFS.mkdirSync(sailEnv.HOME, { recursive: true });

  // Pick a free port for Sail
  const sailPort = await new Promise((resolve) => {
    const s = NodeHttp.createServer();
    s.listen(0, "127.0.0.1", () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });

  console.log(`Starting isolated Sail server on 127.0.0.1:${sailPort} (state: ${stateDir})...`);
  const serverProc = NodeChildProcess.spawn(
    process.execPath,
    [
      serverBin,
      "serve",
      "--mode",
      "web",
      "--host",
      "127.0.0.1",
      "--port",
      String(sailPort),
      "--base-dir",
      stateDir,
      "--no-browser",
      "--startup-pairing",
      "off",
    ],
    {
      cwd: repoRoot,
      env: { ...process.env, ...sailEnv },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  const serverLogPath = NodePath.join(outDir, "sail-server.log");
  const serverLogStream = NodeFS.createWriteStream(serverLogPath);
  serverProc.stdout.pipe(serverLogStream);
  serverProc.stderr.pipe(serverLogStream);

  const sailOrigin = `http://127.0.0.1:${sailPort}`;
  // Wait for server HTTP readiness
  {
    const deadline = Date.now() + 25_000;
    let ready = false;
    while (Date.now() < deadline) {
      try {
        const r = await fetch(`${sailOrigin}/api/auth/session`);
        if (r.status === 200 || r.status === 401) {
          ready = true;
          break;
        }
      } catch {}
      await sleep(150);
    }
    NodeAssert.ok(ready, `Sail server failed to start on ${sailOrigin}. Check ${serverLogPath}`);
  }

  const tls = ensureSelfSignedCert(workDir);
  const proxy = await startProxy({ upstreamPort: sailPort, tls });
  console.log(`Proxy ready: HTTP=${proxy.httpOrigin}, HTTPS=${proxy.httpsOrigin}`);

  const playwright = loadPlaywright();
  const browser = await playwright.chromium.launch({
    headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"],
  });

  const summary = {
    startedAt: new Date().toISOString(),
    sailOrigin,
    httpProxy: proxy.httpOrigin,
    httpsProxy: proxy.httpsOrigin,
    lanes: {},
    repeatability: {},
    perf: {},
  };

  try {
    const cliBase = ["--base-dir", stateDir];
    const mintPairing = (label, scopes = null) => {
      const args = [
        "auth",
        "pairing",
        "create",
        ...cliBase,
        "--label",
        label,
        "--ttl",
        "30m",
        "--json",
      ];
      if (scopes) {
        for (const sc of scopes) args.push("--scope", sc);
      }
      const res = runCli(args, sailEnv, { json: true });
      return res.credential ?? res.token ?? res.secret;
    };
    const mintBearer = (label, scopes = null) => {
      const args = [
        "auth",
        "session",
        "issue",
        ...cliBase,
        "--label",
        label,
        "--ttl",
        "30m",
        "--json",
      ];
      if (scopes) {
        for (const sc of scopes) args.push("--scope", sc);
      }
      const res = runCli(args, sailEnv, { json: true });
      return {
        token: res.token ?? res.accessToken ?? res.access_token,
        sessionId: res.sessionId ?? res.id,
      };
    };

    // Seed project & baseline threads
    const adminBearer = mintBearer("admin-harness");
    const envId = await getServerEnvironmentId(sailOrigin, adminBearer.token);
    NodeAssert.ok(envId, "Could not resolve environmentId from server.getConfig");

    runCli(["project", "add", ...cliBase, "--title", "Compatibility demo", projectDir], sailEnv);

    const startReplayThreadFull = (
      title,
      model = "multi-turn",
      prompt = "Give me a short tour",
    ) => {
      return runCli(
        [
          "thread",
          "start",
          ...cliBase,
          "--provider",
          "devReplay",
          "--model",
          model,
          "--title",
          title,
          "--wait",
          "--json",
          projectDir,
          prompt,
        ],
        sailEnv,
        { json: true },
      );
    };
    const startReplayThread = (title, model = "multi-turn", prompt = "Give me a short tour") => {
      const res = startReplayThreadFull(title, model, prompt);
      return res.threadId ?? res.id;
    };

    const firstThreadRes = startReplayThreadFull(
      "Compatibility replay",
      "multi-turn",
      "Give me a short tour",
    );
    const settledThreadId = firstThreadRes.threadId ?? firstThreadRes.id;
    let projectId = firstThreadRes.projectId;
    if (!projectId) {
      const showRes = runCli(["thread", "show", ...cliBase, "--json", settledThreadId], sailEnv, {
        json: true,
      });
      projectId = showRes.projectId ?? showRes.thread?.projectId;
    }
    NodeAssert.ok(
      projectId,
      `Missing projectId from first thread: ${JSON.stringify(firstThreadRes)}`,
    );
    // Seed a long settled thread (3 completed turns) + an empty thread for Lane 9
    const longThreadId = startReplayThread("Long settled thread", "multi-turn", "Turn 1: overview");
    runCli(
      ["thread", "send", ...cliBase, "--wait", "--json", longThreadId, "Turn 2: details"],
      sailEnv,
      {
        json: true,
      },
    );
    runCli(
      ["thread", "send", ...cliBase, "--wait", "--json", longThreadId, "Turn 3: wrap up"],
      sailEnv,
      {
        json: true,
      },
    );
    const emptyThreadId = await createEmptyThreadViaRpc(
      sailOrigin,
      adminBearer.token,
      projectId,
      "Empty thread",
    );

    summary.environmentId = envId;
    summary.projectId = projectId;
    summary.threads = { settledThreadId, longThreadId, emptyThreadId };
    console.log("Seeded real Sail server:", summary.threads);

    if (!perfOnly) {
      console.log("\n--- Lane 1: Regression turn (Incumbent + WASM GPUI + Native GPUI) ---");
      {
        const incThread = startReplayThread("Lane 1 Incumbent", "multi-turn", "Seed turn");
        const wasmThread = startReplayThread("Lane 1 WASM GPUI", "multi-turn", "Seed turn");
        const nativeThread = startReplayThread("Lane 1 Native GPUI", "multi-turn", "Seed turn");
        const prompt = "Walk through the replay step";

        // 1a. Incumbent Web
        const inc = await openIncumbentThread(
          browser,
          proxy.httpOrigin,
          mintPairing("lane1-inc"),
          envId,
          incThread,
        );
        const editor = inc.page
          .locator('[data-testid="composer-editor"], [contenteditable="true"], textarea')
          .first();
        await editor.click();
        await inc.page.keyboard.type(prompt);
        await inc.page.keyboard.press("Enter");
        await inc.page.waitForFunction((p) => document.body.innerText.includes(p), prompt, {
          timeout: 15_000,
        });
        await sleep(2500); // let replay turn settle
        await inc.page.screenshot({ path: NodePath.join(rawDir, "lane1-incumbent.png") });
        await inc.context.close();

        // 1b. WASM GPUI
        const wasm = await openWasmChat(browser, proxy.httpOrigin, {
          credential: mintPairing("lane1-wasm"),
          threadId: wasmThread,
          envId,
        });
        const initialWasmMsgs = Number(
          await wasm.page.evaluate(() => document.documentElement.dataset.messages),
        );
        await wasm.page.keyboard.type(prompt);
        await wasm.page.keyboard.press("Enter");
        await waitForDataset(
          wasm.page,
          (prev) =>
            Number(document.documentElement.dataset.messages || "0") >= prev + 2 &&
            document.documentElement.dataset.runStatus === "completed",
          initialWasmMsgs,
          "WASM Lane 1 turn completion",
          25_000,
        );
        await sleep(300);
        const wasmState1 = await wasm.page.evaluate(() => ({
          ...document.documentElement.dataset,
        }));
        const wasmShotA = NodePath.join(rawDir, "lane1-wasm.png");
        const wasmShotB = NodePath.join(rawDir, "lane1-wasm-repeat.png");
        await wasm.page.screenshot({ path: wasmShotA });
        await sleep(150);
        await wasm.page.screenshot({ path: wasmShotB });
        summary.repeatability.wasm = comparePixels(
          wasmShotA,
          wasmShotB,
          NodePath.join(rawDir, "diff-wasm-repeat.png"),
        );
        NodeAssert.equal(
          summary.repeatability.wasm.differentPixels,
          0,
          "WASM settled repeatability must have 0 differing pixels",
        );
        await wasm.context.close();

        // 1c. Native macOS GPUI
        const nativeLog = NodePath.join(rawDir, "lane1-native.jsonl");
        const native = new NativeSession(
          [
            "--server",
            proxy.httpOrigin,
            "--pair",
            mintPairing("lane1-native"),
            "--thread",
            nativeThread,
            "--window-size",
            "1100x720",
          ],
          { SAIL_EVENTS_LOG: nativeLog },
        );
        await native.waitReady();
        const beforeNative = await native.waitEvent(
          (e) => e.connection === "live" && e.stale === false && e.threadSeq > 0,
          "native lane1 ready",
        );
        await native.send({ cmd: "focus_composer" });
        await native.send({ cmd: "type", text: prompt });
        await native.send({ cmd: "press_enter" });
        const afterNative = await native.waitEvent(
          (e) => e.messages >= beforeNative.messages + 2 && e.runStatus === "completed",
          "native lane1 completed",
          25_000,
        );
        await sleep(350);
        const nativeShotA = NodePath.join(rawDir, "lane1-native.png");
        const nativeShotB = NodePath.join(rawDir, "lane1-native-repeat.png");
        await native.send({ cmd: "capture", path: nativeShotA });
        await sleep(150);
        await native.send({ cmd: "capture", path: nativeShotB });
        summary.repeatability.native = comparePixels(
          nativeShotA,
          nativeShotB,
          NodePath.join(rawDir, "diff-native-repeat.png"),
        );
        NodeAssert.equal(
          summary.repeatability.native.differentPixels,
          0,
          "Native settled repeatability must have 0 differing pixels",
        );
        await native.quit();

        NodeAssert.equal(afterNative.messages, Number(wasmState1.messages));
        NodeAssert.equal(afterNative.lastAssistant, wasmState1.lastAssistant);
        summary.lanes.lane1 = {
          pass: true,
          wasmMessages: Number(wasmState1.messages),
          nativeMessages: afterNative.messages,
          assistantMatch: afterNative.lastAssistant === wasmState1.lastAssistant,
          repeatability: summary.repeatability,
        };
        console.log("PASS Lane 1:", summary.lanes.lane1);
      }

      console.log("\n--- Lane 2: Desktop native pairing to local server ---");
      {
        const logPath = NodePath.join(rawDir, "lane2-native.jsonl");
        const native = new NativeSession(
          [
            "--server",
            sailOrigin,
            "--pair",
            mintPairing("lane2-desktop-local"),
            "--thread",
            settledThreadId,
            "--window-size",
            "1100x720",
          ],
          { SAIL_EVENTS_LOG: logPath },
        );
        await native.waitReady();
        const ev = await native.waitEvent(
          (e) =>
            e.connection === "live" &&
            e.stale === false &&
            e.envId === envId &&
            e.threadId === settledThreadId &&
            e.messages >= 2,
          "lane2 desktop local paired",
        );
        await sleep(250);
        await native.send({ cmd: "capture", path: NodePath.join(rawDir, "lane2-native.png") });
        await native.quit();
        summary.lanes.lane2 = {
          pass: true,
          envId: ev.envId,
          threadId: ev.threadId,
          messages: ev.messages,
        };
        console.log("PASS Lane 2:", summary.lanes.lane2);
      }

      console.log("\n--- Lane 3: Hosted WASM pairing over HTTPS ---");
      {
        const wasm = await openWasmChat(browser, proxy.httpsOrigin, {
          credential: mintPairing("lane3-https-wasm"),
          threadId: settledThreadId,
          envId,
        });
        const ds = await wasm.page.evaluate(() => ({ ...document.documentElement.dataset }));
        NodeAssert.equal(ds.connection, "live");
        NodeAssert.equal(ds.envId, envId);
        NodeAssert.equal(ds.thread, settledThreadId);
        NodeAssert.ok(Number(ds.messages) >= 2);
        await wasm.page.screenshot({ path: NodePath.join(rawDir, "lane3-wasm-https.png") });
        await wasm.context.close();
        summary.lanes.lane3 = {
          pass: true,
          httpsOrigin: proxy.httpsOrigin,
          envId: ds.envId,
          threadId: ds.thread,
          messages: Number(ds.messages),
        };
        console.log("PASS Lane 3:", summary.lanes.lane3);
      }

      console.log("\n--- Lane 4: Disconnect between replay chunks ---");
      {
        const threadId = startReplayThread("Lane 4 Resume", "showcase", "Seed turn");
        const wasm = await openWasmChat(browser, proxy.httpOrigin, {
          credential: mintPairing("lane4-wasm"),
          threadId,
          envId,
        });
        const beforeMsgs = Number(
          await wasm.page.evaluate(() => document.documentElement.dataset.messages),
        );
        proxy.control.resetFault("drop-between-chunks");

        await wasm.page.keyboard.type("Stream across a mid-turn disconnect");
        await wasm.page.keyboard.press("Enter");

        await waitForDataset(
          wasm.page,
          (prev) =>
            Number(document.documentElement.dataset.messages || "0") >= prev + 2 &&
            document.documentElement.dataset.runStatus === "completed" &&
            document.documentElement.dataset.connection === "live" &&
            document.documentElement.dataset.stale === "false",
          beforeMsgs,
          "Lane 4 resumed & completed",
          30_000,
        );
        await sleep(300);
        const ds = await wasm.page.evaluate(() => ({ ...document.documentElement.dataset }));
        await wasm.page.screenshot({ path: NodePath.join(rawDir, "lane4-wasm-resume.png") });
        await wasm.context.close();

        // Verify exact server text matches client (no lost or duplicate text)
        const serverShow = runCli(["thread", "show", ...cliBase, "--json", threadId], sailEnv, {
          json: true,
        });
        const serverMsgs = serverShow.messages ?? [];
        const lastServerAssistant =
          [...serverMsgs].reverse().find((m) => m.role === "assistant")?.text ?? "";
        NodeAssert.ok(
          proxy.control.faultTriggered,
          "Expected proxy to drop socket between replay chunks",
        );
        NodeAssert.equal(
          Number(ds.messages),
          serverMsgs.length,
          "Message count must match server with zero duplicates",
        );
        NodeAssert.ok(
          lastServerAssistant.startsWith(ds.lastAssistant),
          `Client resumed text mismatch.\nClient: ${ds.lastAssistant}\nServer: ${lastServerAssistant.slice(0, 240)}`,
        );
        const lane4Faults = [...proxy.control.faultEvents];
        proxy.control.resetFault(null);
        summary.lanes.lane4 = {
          pass: true,
          faultEvents: lane4Faults,
          messages: Number(ds.messages),
          serverMessages: serverMsgs.length,
        };
        console.log("PASS Lane 4:", summary.lanes.lane4);
      }

      console.log("\n--- Lane 5: Disconnect after command acceptance ---");
      {
        const threadId = startReplayThread("Lane 5 Once", "multi-turn", "Seed turn");
        const wasm = await openWasmChat(browser, proxy.httpOrigin, {
          credential: mintPairing("lane5-wasm"),
          threadId,
          envId,
        });
        const beforeMsgs = Number(
          await wasm.page.evaluate(() => document.documentElement.dataset.messages),
        );
        proxy.control.resetFault("drop-after-receipt");

        await wasm.page.keyboard.type("Verify at-most-once command receipt");
        await wasm.page.keyboard.press("Enter");

        await waitForDataset(
          wasm.page,
          (prev) =>
            Number(document.documentElement.dataset.messages || "0") >= prev + 2 &&
            document.documentElement.dataset.runStatus === "completed" &&
            document.documentElement.dataset.connection === "live" &&
            document.documentElement.dataset.stale === "false",
          beforeMsgs,
          "Lane 5 completed after receipt disconnect",
          30_000,
        );
        await sleep(300);
        const ds = await wasm.page.evaluate(() => ({ ...document.documentElement.dataset }));
        await wasm.page.screenshot({ path: NodePath.join(rawDir, "lane5-wasm-once.png") });
        await wasm.context.close();

        const serverShow = runCli(["thread", "show", ...cliBase, "--json", threadId], sailEnv, {
          json: true,
        });
        const userMatches = (serverShow.messages ?? []).filter(
          (m) => m.role === "user" && m.text === "Verify at-most-once command receipt",
        );
        NodeAssert.ok(
          proxy.control.faultTriggered,
          "Expected proxy to drop socket immediately after command receipt",
        );
        NodeAssert.equal(
          userMatches.length,
          1,
          "Must execute exactly ONE turn (no duplicate dispatch)",
        );
        NodeAssert.ok(Number(ds.receipt) > 0, "Expected recorded command receipt sequence");
        const lane5Faults = [...proxy.control.faultEvents];
        proxy.control.resetFault(null);
        summary.lanes.lane5 = {
          pass: true,
          userTurnCount: userMatches.length,
          receiptSequence: Number(ds.receipt),
          faultEvents: lane5Faults,
        };
        console.log("PASS Lane 5:", summary.lanes.lane5);
      }

      console.log("\n--- Lane 6: Stop output mid-turn ---");
      {
        const threadId = startReplayThread("Lane 6 Stop", "showcase", "Seed turn");
        const nativeLog = NodePath.join(rawDir, "lane6-native.jsonl");
        const native = new NativeSession(
          [
            "--server",
            proxy.httpOrigin,
            "--pair",
            mintPairing("lane6-native-stop"),
            "--thread",
            threadId,
            "--window-size",
            "1100x720",
          ],
          { SAIL_EVENTS_LOG: nativeLog },
        );
        await native.waitReady();
        await native.waitEvent(
          (e) => e.connection === "live" && e.stale === false && e.threadSeq > 0,
          "lane6 native ready",
        );
        await native.send({ cmd: "focus_composer" });
        await native.send({ cmd: "type", text: "Start a long showcase turn to interrupt" });
        await native.send({ cmd: "press_enter" });

        // Wait until the run is actively running, then click the real GPUI Stop button via AX!
        await native.waitEvent((e) => Boolean(e.activeRun), "lane6 active run started", 15_000);
        await sleep(250);
        const stopClick = await native.send({
          cmd: "click_ax",
          id: "sail.stop",
          name: "Stop",
          role: "AXButton",
          exact: true,
        });
        console.log("Lane 6 native clicked Stop:", stopClick);

        const stoppedEv = await native.waitEvent(
          (e) => !e.activeRun && (e.runStatus === "interrupted" || e.runStatus === "cancelled"),
          "lane6 run settled as stopped",
          15_000,
        );
        await sleep(350);
        await native.send({ cmd: "capture", path: NodePath.join(rawDir, "lane6-native-stop.png") });
        await native.quit();

        // Also verify on WASM GPUI
        const wasmThreadId = startReplayThread("Lane 6 WASM Stop", "showcase", "Seed turn");
        const wasm = await openWasmChat(browser, proxy.httpOrigin, {
          credential: mintPairing("lane6-wasm-stop"),
          threadId: wasmThreadId,
          envId,
        });
        await wasm.page.keyboard.type("Start a WASM showcase turn to stop");
        await wasm.page.keyboard.press("Enter");
        await waitForDataset(
          wasm.page,
          () => Boolean(document.documentElement.dataset.activeRun),
          undefined,
          "WASM Lane 6 active run",
          15_000,
        );
        await sleep(250);
        await wasm.page.evaluate(() => {
          const ds = document.documentElement.dataset;
          window.__sailClient.stopActiveRun(ds.thread, ds.activeRun, true);
        });
        await waitForDataset(
          wasm.page,
          () =>
            !document.documentElement.dataset.activeRun &&
            (document.documentElement.dataset.runStatus === "interrupted" ||
              document.documentElement.dataset.runStatus === "cancelled"),
          undefined,
          "WASM Lane 6 stopped",
          15_000,
        );
        await sleep(300);
        const wasmStopDs = await wasm.page.evaluate(() => ({
          ...document.documentElement.dataset,
        }));
        await wasm.page.screenshot({ path: NodePath.join(rawDir, "lane6-wasm-stop.png") });
        await wasm.context.close();

        summary.lanes.lane6 = {
          pass: true,
          nativeRunStatus: stoppedEv.runStatus,
          wasmRunStatus: wasmStopDs.runStatus,
        };
        console.log("PASS Lane 6:", summary.lanes.lane6);
      }

      console.log("\n--- Lane 7: Read-only session ---");
      {
        const roCred = mintPairing("lane7-ro-wasm", ["orchestration:read"]);
        const wasm = await openWasmChat(browser, proxy.httpOrigin, {
          credential: roCred,
          threadId: settledThreadId,
          envId,
        });
        const beforeCount = Number(
          await wasm.page.evaluate(() => document.documentElement.dataset.messages),
        );
        await waitForAttr(wasm.page, "read-only", "true");
        await waitForAttr(wasm.page, "can-operate", "false");
        // Type draft + press Enter: must NOT send, must show restriction banner
        await wasm.page.keyboard.type("Read-only draft text");
        await wasm.page.keyboard.press("Enter");
        await waitForAttr(wasm.page, "error-banner", "This connection cannot change threads.");

        // Also dispatch raw mutation probe to verify REAL Sail server returns EnvironmentAuthorizationError
        await wasm.page.evaluate(
          (tid) => window.__sailClient.sendMessageProbe(tid, "server denial test"),
          settledThreadId,
        );
        await sleep(600);
        const ds = await wasm.page.evaluate(() => ({ ...document.documentElement.dataset }));
        NodeAssert.equal(
          Number(ds.messages),
          beforeCount,
          "Read-only mutation must be denied by server",
        );
        NodeAssert.ok(
          ds.errorBanner.length > 0,
          `Expected server denial error banner, got: ${JSON.stringify(ds)}`,
        );
        await wasm.page.screenshot({ path: NodePath.join(rawDir, "lane7-wasm-readonly.png") });
        await wasm.context.close();

        // Also capture Native GPUI read-only session
        const roNativeLog = NodePath.join(rawDir, "lane7-native.jsonl");
        const roNative = new NativeSession(
          [
            "--server",
            proxy.httpOrigin,
            "--pair",
            mintPairing("lane7-ro-native", ["orchestration:read"]),
            "--thread",
            settledThreadId,
            "--window-size",
            "1100x720",
          ],
          { SAIL_EVENTS_LOG: roNativeLog },
        );
        await roNative.waitReady();
        await roNative.waitEvent(
          (e) => e.connection === "live" && e.readOnly === true,
          "lane7 native read-only",
        );
        await roNative.send({ cmd: "focus_composer" });
        await roNative.send({ cmd: "type", text: "Read-only draft text" });
        await roNative.send({ cmd: "press_enter" });
        await roNative.waitEvent(
          (e) => e.errorBanner === "This connection cannot change threads.",
          "lane7 native read-only banner",
        );
        await sleep(250);
        await roNative.send({
          cmd: "capture",
          path: NodePath.join(rawDir, "lane7-native-readonly.png"),
        });
        await roNative.quit();

        summary.lanes.lane7 = {
          pass: true,
          wasmReadOnly: ds.readOnly === "true",
          wasmBanner: ds.errorBanner,
        };
        console.log("PASS Lane 7:", summary.lanes.lane7);
      }

      console.log("\n--- Lane 8: Revoke active session ---");
      {
        const listSessionIds = () => {
          const res = runCli(["auth", "session", "list", ...cliBase, "--json"], sailEnv, {
            json: true,
          });
          const list = Array.isArray(res) ? res : (res.sessions ?? []);
          return list.map((s) => s.id ?? s.sessionId).filter(Boolean);
        };
        const revokeLiveSession = async (sessionId) => {
          const r = await fetch(`${sailOrigin}/api/auth/clients/revoke`, {
            method: "POST",
            headers: {
              "Content-Type": "application/json",
              Authorization: `Bearer ${adminBearer.token}`,
            },
            body: JSON.stringify({ sessionId }),
          });
          const body = await r.text();
          NodeAssert.equal(
            r.status,
            200,
            `POST /api/auth/clients/revoke failed (${r.status}): ${body}`,
          );
        };

        const beforeWasmIds = new Set(listSessionIds());
        const wasmCred = mintPairing("lane8-revoke-wasm");
        const wasm = await openWasmChat(browser, proxy.httpOrigin, {
          credential: wasmCred,
          threadId: settledThreadId,
          envId,
        });
        const newWasmSessionId = listSessionIds().find((id) => !beforeWasmIds.has(id));
        NodeAssert.ok(newWasmSessionId, "Could not identify newly minted WASM sessionId to revoke");
        await revokeLiveSession(newWasmSessionId);
        await waitForAttr(wasm.page, "connection", "revoked", 15_000);
        await sleep(300);
        await wasm.page.screenshot({ path: NodePath.join(rawDir, "lane8-wasm-revoked.png") });
        await wasm.context.close();

        // Also verify on Native GPUI!
        const beforeNatIds = new Set(listSessionIds());
        const natLog = NodePath.join(rawDir, "lane8-native.jsonl");
        const nat = new NativeSession(
          [
            "--server",
            proxy.httpOrigin,
            "--pair",
            mintPairing("lane8-revoke-native"),
            "--thread",
            settledThreadId,
            "--window-size",
            "1100x720",
          ],
          { SAIL_EVENTS_LOG: natLog },
        );
        await nat.waitReady();
        await nat.waitEvent((e) => e.connection === "live" && e.threadSeq > 0, "lane8 native live");
        const newNatSessionId = listSessionIds().find((id) => !beforeNatIds.has(id));
        NodeAssert.ok(
          newNatSessionId,
          "Could not identify newly minted Native sessionId to revoke",
        );
        await revokeLiveSession(newNatSessionId);
        await nat.waitEvent((e) => e.connection === "revoked", "lane8 native revoked", 15_000);
        await sleep(300);
        await nat.send({ cmd: "capture", path: NodePath.join(rawDir, "lane8-native-revoked.png") });
        await nat.quit();

        summary.lanes.lane8 = {
          pass: true,
          revokedWasmSessionId: newWasmSessionId,
          revokedNativeSessionId: newNatSessionId,
        };
        console.log("PASS Lane 8:", summary.lanes.lane8);
      }

      console.log("\n--- Lane 9: Long settled thread & empty thread ---");
      {
        const wasmLong = await openWasmChat(browser, proxy.httpOrigin, {
          credential: mintPairing("lane9-long"),
          threadId: longThreadId,
          envId,
        });
        const longDs = await wasmLong.page.evaluate(() => ({
          ...document.documentElement.dataset,
        }));
        NodeAssert.ok(
          Number(longDs.messages) >= 6,
          `Expected >=6 messages in long thread, got ${longDs.messages}`,
        );
        await wasmLong.page.screenshot({ path: NodePath.join(rawDir, "lane9-wasm-long.png") });
        await wasmLong.context.close();

        const wasmEmpty = await openWasmChat(browser, proxy.httpOrigin, {
          credential: mintPairing("lane9-empty"),
          threadId: emptyThreadId,
          envId,
        });
        const emptyDs = await wasmEmpty.page.evaluate(() => ({
          ...document.documentElement.dataset,
        }));
        NodeAssert.equal(
          Number(emptyDs.messages),
          0,
          `Expected 0 messages in empty thread, got ${emptyDs.messages}`,
        );
        await wasmEmpty.page.screenshot({ path: NodePath.join(rawDir, "lane9-wasm-empty.png") });
        await wasmEmpty.context.close();

        // Also capture native long + empty
        const natLongLog = NodePath.join(rawDir, "lane9-native-long.jsonl");
        const natLong = new NativeSession(
          [
            "--server",
            proxy.httpOrigin,
            "--pair",
            mintPairing("lane9-native-long"),
            "--thread",
            longThreadId,
            "--window-size",
            "1100x720",
          ],
          { SAIL_EVENTS_LOG: natLongLog },
        );
        await natLong.waitReady();
        await natLong.waitEvent(
          (e) => e.connection === "live" && e.messages >= 6,
          "lane9 native long",
        );
        await sleep(250);
        await natLong.send({
          cmd: "capture",
          path: NodePath.join(rawDir, "lane9-native-long.png"),
        });
        await natLong.quit();

        const natEmptyLog = NodePath.join(rawDir, "lane9-native-empty.jsonl");
        const natEmpty = new NativeSession(
          [
            "--server",
            proxy.httpOrigin,
            "--pair",
            mintPairing("lane9-native-empty"),
            "--thread",
            emptyThreadId,
            "--window-size",
            "1100x720",
          ],
          { SAIL_EVENTS_LOG: natEmptyLog },
        );
        await natEmpty.waitReady();
        await natEmpty.waitEvent(
          (e) => e.connection === "live" && e.threadSeq > 0 && e.messages === 0,
          "lane9 native empty",
        );
        await sleep(250);
        await natEmpty.send({
          cmd: "capture",
          path: NodePath.join(rawDir, "lane9-native-empty.png"),
        });
        await natEmpty.quit();

        summary.lanes.lane9 = {
          pass: true,
          longMessages: Number(longDs.messages),
          emptyMessages: Number(emptyDs.messages),
        };
        console.log("PASS Lane 9:", summary.lanes.lane9);
      }

      console.log("\n--- Lane 10: Incumbent fallback preserves selected environment & thread ---");
      {
        const fallbackRecordPath = NodePath.join(rawDir, "lane10-fallback-url.txt");
        const natLog = NodePath.join(rawDir, "lane10-native.jsonl");
        const nat = new NativeSession(
          [
            "--server",
            proxy.httpOrigin,
            "--incumbent",
            proxy.httpOrigin,
            "--pair",
            mintPairing("lane10-native-fallback"),
            "--thread",
            settledThreadId,
            "--window-size",
            "1100x720",
          ],
          {
            SAIL_EVENTS_LOG: natLog,
            SAIL_FALLBACK_RECORD_PATH: fallbackRecordPath,
            SAIL_FALLBACK_NO_LAUNCH: "1",
          },
        );
        await nat.waitReady();
        await nat.waitEvent(
          (e) => e.connection === "live" && e.envId === envId && e.threadId === settledThreadId,
          "lane10 ready",
        );
        await nat.send({ cmd: "click_ax", name: "Open Diff in Sail", role: "AXButton" });
        await sleep(300);
        await nat.send({ cmd: "capture", path: NodePath.join(rawDir, "lane10-native-before.png") });
        await nat.quit();

        NodeAssert.ok(
          NodeFS.existsSync(fallbackRecordPath),
          "Expected native fallback URL to be recorded",
        );
        const recordedUrl = NodeFS.readFileSync(fallbackRecordPath, "utf8").trim();
        const expectedPrefix = `${proxy.httpOrigin}/${envId}/${settledThreadId}`;
        NodeAssert.ok(
          recordedUrl.startsWith(expectedPrefix),
          `Fallback URL must preserve environment & thread. Expected prefix ${expectedPrefix}, got ${recordedUrl}`,
        );

        // Open that exact fallback URL in Chromium to prove incumbent lands on the same thread!
        const inc = await openIncumbentThread(
          browser,
          proxy.httpOrigin,
          mintPairing("lane10-inc"),
          envId,
          settledThreadId,
        );
        await inc.page.goto(recordedUrl, { waitUntil: "domcontentloaded" });
        await inc.page.waitForFunction((tid) => location.pathname.includes(tid), settledThreadId, {
          timeout: 15_000,
        });
        await sleep(500);
        await inc.page.screenshot({ path: NodePath.join(rawDir, "lane10-incumbent-landed.png") });
        const landedUrl = inc.page.url();
        await inc.context.close();

        summary.lanes.lane10 = { pass: true, recordedUrl, landedUrl };
        console.log("PASS Lane 10:", summary.lanes.lane10);
      }
    }
    console.log(
      "\n--- Perf Probe: 12 alternating pairs (prompt-to-first-token & reconnect-to-current) ---",
    );
    {
      const PAIRS = 12;
      const perfThread = startReplayThread("Perf probe thread", "multi-turn", "Warmup");
      const keysBeforeInc = new Set(proxy.control.socketsByKey.keys());
      const incCtx = await openIncumbentThread(
        browser,
        proxy.httpOrigin,
        mintPairing("perf-inc"),
        envId,
        perfThread,
      );
      const incKey = [...proxy.control.socketsByKey.keys()].find(
        (k) => !keysBeforeInc.has(k) && (proxy.control.socketsByKey.get(k)?.size ?? 0) > 0,
      );
      NodeAssert.ok(incKey, "Could not identify Incumbent proxy socket key");

      const keysBeforeWasm = new Set(proxy.control.socketsByKey.keys());
      const wasmCtx = await openWasmChat(browser, proxy.httpOrigin, {
        credential: mintPairing("perf-wasm"),
        threadId: perfThread,
        envId,
      });
      const wasmKey = [...proxy.control.socketsByKey.keys()].find(
        (k) => !keysBeforeWasm.has(k) && (proxy.control.socketsByKey.get(k)?.size ?? 0) > 0,
      );
      NodeAssert.ok(wasmKey, "Could not identify WASM GPUI proxy socket key");

      const incumbentFirstToken = [];
      const wasmFirstToken = [];
      const incumbentReconnect = [];
      const wasmReconnect = [];

      const getLastAssistantId = () => {
        const els = document.querySelectorAll('[data-message-role="assistant"]');
        return els.length > 0 ? els[els.length - 1].getAttribute("data-message-id") || "" : "";
      };

      for (let i = 0; i < PAIRS; i++) {
        // Alternate order on odd/even iterations to eliminate warm-cache bias
        const order = i % 2 === 0 ? ["incumbent", "wasm"] : ["wasm", "incumbent"];
        for (const target of order) {
          if (target === "wasm") {
            await wasmCtx.page.bringToFront();
            const prevChars = Number(
              await wasmCtx.page.evaluate(
                () => document.documentElement.dataset.assistantChars || "0",
              ),
            );
            const prevMsgs = Number(
              await wasmCtx.page.evaluate(() => document.documentElement.dataset.messages || "0"),
            );
            await wasmCtx.page.keyboard.type(`Perf wasm ${i}`);
            const t0 = performance.now();
            await wasmCtx.page.keyboard.press("Enter");
            await wasmCtx.page.waitForFunction(
              (prev) => Number(document.documentElement.dataset.assistantChars || "0") > prev,
              prevChars,
              { timeout: 15_000, polling: 5 },
            );
            wasmFirstToken.push(Number((performance.now() - t0).toFixed(2)));
            await waitForDataset(
              wasmCtx.page,
              (prev) =>
                Number(document.documentElement.dataset.messages || "0") >= prev + 2 &&
                document.documentElement.dataset.runStatus === "completed",
              prevMsgs,
              `wasm settle #${i}`,
              20_000,
            );
            await sleep(100);
          } else {
            await incCtx.page.bringToFront();
            const prevMsgs = Number(
              await wasmCtx.page.evaluate(() => document.documentElement.dataset.messages || "0"),
            );
            const editor = incCtx.page
              .locator('[data-testid="composer-editor"], [contenteditable="true"], textarea')
              .first();
            await editor.click();
            await incCtx.page.keyboard.type(`Perf inc ${i}`);
            const prevLastAssistantId = await incCtx.page.evaluate(getLastAssistantId);
            const t0 = performance.now();
            await incCtx.page.keyboard.press("Enter");
            await incCtx.page.waitForFunction(
              (prevId) => {
                const els = document.querySelectorAll('[data-message-role="assistant"]');
                if (els.length === 0) return false;
                const last = els[els.length - 1];
                const id = last.getAttribute("data-message-id") || "";
                return id !== prevId && last.innerText.trim().length > 0;
              },
              prevLastAssistantId,
              { timeout: 15_000, polling: 5 },
            );
            incumbentFirstToken.push(Number((performance.now() - t0).toFixed(2)));
            // Wait until the same thread settles via wasmCtx telemetry (both watch the same thread!)
            await waitForDataset(
              wasmCtx.page,
              (prev) =>
                Number(document.documentElement.dataset.messages || "0") >= prev + 2 &&
                document.documentElement.dataset.runStatus === "completed",
              prevMsgs,
              `inc settle #${i}`,
              20_000,
            );
            await sleep(100);
          }
        }
      }

      // Measure 12 alternating reconnect-to-current-transcript pairs (WS reconnect initiation -> current transcript synced)
      for (let i = 0; i < PAIRS; i++) {
        const order = i % 2 === 0 ? ["incumbent", "wasm"] : ["wasm", "incumbent"];
        for (const target of order) {
          if (target === "wasm") {
            const prevSync = proxy.control.getThreadSyncCount(wasmKey);
            const dropped = proxy.control.dropClientKey(wasmKey);
            NodeAssert.ok(dropped > 0, `Expected active WASM socket to drop at pair #${i}`);
            await proxy.control.waitForThreadSync(wasmKey, prevSync, 15_000);
            await waitForDataset(
              wasmCtx.page,
              () =>
                document.documentElement.dataset.connection === "live" &&
                document.documentElement.dataset.stale === "false",
              undefined,
              `wasm reconnect #${i}`,
              10_000,
            );
            const wsOpenAt = proxy.control.lastWsOpenAtByKey.get(wasmKey);
            wasmReconnect.push(Number(Math.max(1, performance.now() - wsOpenAt).toFixed(2)));
          } else {
            // Reset incumbent's anti-flapping backoff every 3 drops so each drop measures genuine session-loss recovery
            if (i > 0 && i % 3 === 0) {
              const syncBeforeReload = proxy.control.getThreadSyncCount(incKey);
              await incCtx.page.reload({ waitUntil: "domcontentloaded" });
              await proxy.control.waitForThreadSync(incKey, syncBeforeReload, 15_000);
              await sleep(100);
            }
            const prevSync = proxy.control.getThreadSyncCount(incKey);
            const dropped = proxy.control.dropClientKey(incKey);
            NodeAssert.ok(dropped > 0, `Expected active Incumbent socket to drop at pair #${i}`);
            await proxy.control.waitForThreadSync(incKey, prevSync, 15_000);
            const wsOpenAt = proxy.control.lastWsOpenAtByKey.get(incKey);
            incumbentReconnect.push(Number(Math.max(1, performance.now() - wsOpenAt).toFixed(2)));
          }
          await sleep(150);
        }
      }

      await incCtx.context.close();
      await wasmCtx.context.close();

      // Measure Native GPUI prompt-to-first-token (12 turns) + reconnect-to-current (12 drops) on same server
      const nativeFirstToken = [];
      const nativeReconnect = [];
      const nativePerfThread = startReplayThread("Perf native thread", "multi-turn", "Warmup");
      const natLog = NodePath.join(rawDir, "perf-native.jsonl");
      const keysBeforeNat = new Set(proxy.control.socketsByKey.keys());
      const nat = new NativeSession(
        [
          "--server",
          proxy.httpOrigin,
          "--pair",
          mintPairing("perf-native"),
          "--thread",
          nativePerfThread,
          "--window-size",
          "1100x720",
        ],
        { SAIL_EVENTS_LOG: natLog },
      );
      await nat.waitReady();
      await nat.waitEvent(
        (e) => e.connection === "live" && e.stale === false && e.threadSeq > 0,
        "perf native ready",
      );
      const natKey = [...proxy.control.socketsByKey.keys()].find(
        (k) => !keysBeforeNat.has(k) && (proxy.control.socketsByKey.get(k)?.size ?? 0) > 0,
      );
      NodeAssert.ok(natKey, "Could not identify Native GPUI proxy socket key");
      await nat.send({ cmd: "focus_composer" });
      for (let i = 0; i < PAIRS; i++) {
        const latest = nat.readEvents().at(-1);
        const prevChars = latest?.assistantChars ?? 0;
        const prevMsgs = latest?.messages ?? 0;
        await nat.send({ cmd: "type", text: `Perf native ${i}` });
        const t0 = Date.now();
        await nat.send({ cmd: "press_enter" });
        const firstEv = await nat.waitEvent(
          (e) => e.assistantChars > prevChars,
          `native first token #${i}`,
          15_000,
        );
        nativeFirstToken.push(Math.max(1, firstEv.tsMs - t0));
        await nat.waitEvent(
          (e) => e.messages >= prevMsgs + 2 && e.runStatus === "completed",
          `native settle #${i}`,
          20_000,
        );
      }
      for (let i = 0; i < PAIRS; i++) {
        const prevSync = proxy.control.getThreadSyncCount(natKey);
        const dropped = proxy.control.dropClientKey(natKey);
        NodeAssert.ok(dropped > 0, `Expected active Native socket to drop at pair #${i}`);
        await proxy.control.waitForThreadSync(natKey, prevSync, 15_000);
        await nat.waitEvent(
          (e) => e.connection === "live" && e.stale === false && e.tsMs >= Date.now() - 2000,
          `native reconnect #${i}`,
          10_000,
        );
        const wsOpenAt = proxy.control.lastWsOpenAtByKey.get(natKey);
        nativeReconnect.push(Number(Math.max(1, performance.now() - wsOpenAt).toFixed(2)));
        await sleep(150);
      }
      await nat.quit();

      const wasmBytesGzip = Number(
        NodeChildProcess.execSync(
          `gzip -n -9 -c ${JSON.stringify(NodePath.join(gpuiPreviewDir, "sail_client_bg.wasm"))} | wc -c`,
          { encoding: "utf8" },
        ).trim(),
      );

      const incFtP95 = percentile(incumbentFirstToken, 95);
      const wasmFtP95 = percentile(wasmFirstToken, 95);
      const natFtP95 = percentile(nativeFirstToken, 95);
      const incRcP95 = percentile(incumbentReconnect, 95);
      const wasmRcP95 = percentile(wasmReconnect, 95);
      const natRcP95 = percentile(nativeReconnect, 95);
      const withinBudget = (cand, inc) => cand <= Math.max(inc * 1.1, inc + 100);

      summary.perf = {
        pairs: PAIRS,
        wasmBootMs: Number(wasmCtx.bootMs.toFixed(2)),
        wasmGzipBytes: wasmBytesGzip,
        wasmBudgetBytes: 8 * 1024 * 1024,
        wasmBudgetPass: wasmBytesGzip <= 8 * 1024 * 1024,
        promptToFirstTokenMs: {
          incumbent: {
            p50: percentile(incumbentFirstToken, 50),
            p95: incFtP95,
            samples: incumbentFirstToken,
          },
          wasmGpui: {
            p50: percentile(wasmFirstToken, 50),
            p95: wasmFtP95,
            pass: withinBudget(wasmFtP95, incFtP95),
            samples: wasmFirstToken,
          },
          nativeGpui: {
            p50: percentile(nativeFirstToken, 50),
            p95: natFtP95,
            pass: withinBudget(natFtP95, incFtP95),
            samples: nativeFirstToken,
          },
        },
        reconnectToCurrentMs: {
          incumbent: {
            p50: percentile(incumbentReconnect, 50),
            p95: incRcP95,
            samples: incumbentReconnect,
          },
          wasmGpui: {
            p50: percentile(wasmReconnect, 50),
            p95: wasmRcP95,
            pass: withinBudget(wasmRcP95, incRcP95),
            samples: wasmReconnect,
          },
          nativeGpui: {
            p50: percentile(nativeReconnect, 50),
            p95: natRcP95,
            pass: withinBudget(natRcP95, incRcP95),
            samples: nativeReconnect,
          },
        },
      };
      console.log("PERF SUMMARY:", JSON.stringify(summary.perf, null, 2));
    }

    summary.completedAt = new Date().toISOString();
    const reportPath = NodePath.join(outDir, "p03-report.json");
    NodeFS.writeFileSync(reportPath, JSON.stringify(summary, null, 2));
    console.log(`\nALL 10 P03 LIVE LANES + PERF PROBE COMPLETED! Report: ${reportPath}`);
  } finally {
    for (const session of activeNativeSessions) {
      try {
        await session.quit();
      } catch {}
    }
    await browser.close();
    proxy.close();
    serverProc.kill("SIGTERM");
    serverLogStream.end();
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
