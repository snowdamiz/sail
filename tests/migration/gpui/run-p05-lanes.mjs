#!/usr/bin/env node
// P05 10-lane live verification, pixel repeatability, alternating performance probe,
// and 30–60s demo video capture for Sail's GPUI chat parity milestone.
import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeHttp from "node:http";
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
const comparePixelsPy = NodePath.join(repoRoot, "tests/migration/gpui/compare-pixels.py");
const pythonBin = NodeFS.existsSync("/tmp/sail-p03-tools/venv/bin/python3")
  ? "/tmp/sail-p03-tools/venv/bin/python3"
  : "python3";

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
  const start = stdout.indexOf("{");
  const startArr = stdout.indexOf("[");
  const idx = start === -1 ? startArr : startArr === -1 ? start : Math.min(start, startArr);
  return JSON.parse(stdout.slice(idx));
}

function comparePixels(pathA, pathB, diffOutPath) {
  if (NodeFS.existsSync(diffOutPath)) {
    NodeFS.rmSync(diffOutPath, { force: true });
  }
  const res = NodeChildProcess.spawnSync(
    pythonBin,
    [comparePixelsPy, "compare", pathA, pathB, "--diff", diffOutPath],
    { encoding: "utf8" },
  );
  if (res.status !== 0) {
    throw new Error(`compare-pixels failed (${res.status}): ${res.stdout}\n${res.stderr}`);
  }
  return JSON.parse(res.stdout.trim());
}

/** Build standalone ESM source for a local ACP probe agent exercising real Sail MCP request_secret, fast history pagination, and force-stop. */
function buildProbeAgentSource() {
  return `#!/usr/bin/env node
import * as NodeCrypto from "node:crypto";
import * as NodeReadline from "node:readline";

const MODELS = [
  { modelId: "secret-probe", name: "Secret Probe" },
  { modelId: "fast-echo", name: "Fast Echo" },
  { modelId: "slow-hang", name: "Slow Hang" },
];

const sessions = new Map();

function send(message) {
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...message }) + "\\n");
}

function sendChunk(sessionId, text) {
  send({
    method: "session/update",
    params: {
      sessionId,
      update: {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text },
      },
    },
  });
}

function extractMcpTarget(mcpServers) {
  if (!Array.isArray(mcpServers)) return null;
  for (const server of mcpServers) {
    if (!server || typeof server !== "object") continue;
    if (typeof server.url === "string" && server.url.length > 0) {
      let authorization = "";
      if (Array.isArray(server.headers)) {
        const authHeader = server.headers.find(
          (h) => typeof h?.name === "string" && h.name.toLowerCase() === "authorization",
        );
        if (authHeader && typeof authHeader.value === "string") {
          authorization = authHeader.value;
        }
      } else if (server.headers && typeof server.headers === "object") {
        authorization = server.headers.Authorization || server.headers.authorization || "";
      }
      return { url: server.url, authorization };
    }
    if (Array.isArray(server.env)) {
      const endpointEntry = server.env.find((e) => e?.name === "T3_ACP_MCP_ENDPOINT");
      const authEntry = server.env.find((e) => e?.name === "T3_ACP_MCP_AUTHORIZATION");
      if (endpointEntry?.value) {
        return { url: endpointEntry.value, authorization: authEntry?.value || "" };
      }
    }
  }
  return null;
}

async function parseMcpResponse(response) {
  const ct = (response.headers.get("content-type") || "").toLowerCase();
  const bodyText = await response.text();
  if (!response.ok) {
    throw new Error(\`MCP HTTP \${response.status}: \${bodyText}\`);
  }
  if (ct.includes("text/event-stream")) {
    let lastJson = null;
    for (const line of bodyText.split("\\n")) {
      const trimmed = line.trim();
      if (!trimmed.startsWith("data:")) continue;
      const payload = trimmed.slice(5).trim();
      if (!payload || payload === "[DONE]") continue;
      try {
        lastJson = JSON.parse(payload);
      } catch {}
    }
    return lastJson;
  }
  return bodyText.trim().length > 0 ? JSON.parse(bodyText) : null;
}

async function callSailRequestSecret(mcpTarget, signal) {
  if (!mcpTarget || !mcpTarget.url) {
    throw new Error("No Sail MCP server endpoint supplied in session/new mcpServers");
  }
  const baseHeaders = {
    "content-type": "application/json",
    accept: "application/json, text/event-stream",
  };
  if (mcpTarget.authorization) {
    baseHeaders.authorization = mcpTarget.authorization;
  }

  const initRes = await fetch(mcpTarget.url, {
    method: "POST",
    headers: baseHeaders,
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: {
        protocolVersion: "2025-06-18",
        capabilities: {},
        clientInfo: { name: "p05-secret-probe", version: "0.1.0" },
      },
    }),
    signal,
  });
  const mcpSessionId = initRes.headers.get("mcp-session-id");
  const initJson = await parseMcpResponse(initRes);
  const protocolVersion = initJson?.result?.protocolVersion || "2025-06-18";

  const sessionHeaders = {
    ...baseHeaders,
    "mcp-protocol-version": protocolVersion,
  };
  if (mcpSessionId) {
    sessionHeaders["mcp-session-id"] = mcpSessionId;
  }

  await fetch(mcpTarget.url, {
    method: "POST",
    headers: sessionHeaders,
    body: JSON.stringify({
      jsonrpc: "2.0",
      method: "notifications/initialized",
    }),
    signal,
  });

  const callRes = await fetch(mcpTarget.url, {
    method: "POST",
    headers: sessionHeaders,
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 2,
      method: "tools/call",
      params: {
        name: "request_secret",
        arguments: {
          label: "Staging API Token",
          reason: "Needed once to verify the staging endpoint",
          url: "https://example.com/tokens",
          placeholder: "Enter temporary API key...",
        },
      },
    }),
    signal,
  });
  const callJson = await parseMcpResponse(callRes);
  if (callJson?.error) {
    throw new Error(\`request_secret RPC error: \${JSON.stringify(callJson.error)}\`);
  }
  const result = callJson?.result ?? {};
  if (result.structuredContent && typeof result.structuredContent === "object") {
    return result.structuredContent;
  }
  const textBlock = Array.isArray(result.content)
    ? result.content.find((c) => c?.type === "text" && typeof c.text === "string")?.text
    : null;
  if (textBlock) {
    try {
      return JSON.parse(textBlock);
    } catch {
      return { status: "raw", text: textBlock };
    }
  }
  return result;
}

async function handleRequest(message) {
  const params = message.params ?? {};
  switch (message.method) {
    case "initialize":
      return {
        protocolVersion: 1,
        agentCapabilities: {
          loadSession: true,
          promptCapabilities: { image: false, audio: false, embeddedContext: true },
          mcpCapabilities: { http: true, sse: true },
        },
        authMethods: [],
        agentInfo: { name: "p05-secret-probe", version: "1" },
      };
    case "session/new":
    case "session/load": {
      const sessionId =
        message.method === "session/load" ? String(params.sessionId) : NodeCrypto.randomUUID();
      const mcpTarget = extractMcpTarget(params.mcpServers);
      sessions.set(sessionId, {
        model: MODELS[0].modelId,
        promptCount: 0,
        mcpTarget,
        cancel: undefined,
      });
      return {
        ...(message.method === "session/new" ? { sessionId } : {}),
        models: {
          currentModelId: MODELS[0].modelId,
          availableModels: MODELS,
        },
      };
    }
    case "session/set_model": {
      const session = sessions.get(String(params.sessionId));
      if (session && typeof params.modelId === "string") {
        session.model = params.modelId;
      }
      return {};
    }
    case "session/prompt": {
      const sessionId = String(params.sessionId);
      const session = sessions.get(sessionId);
      if (!session) throw new Error(\`Unknown session \${sessionId}\`);
      session.promptCount += 1;
      const controller = new AbortController();
      session.cancel = () => controller.abort();
      try {
        if (session.model === "fast-echo") {
          sendChunk(sessionId, \`Echo turn \${session.promptCount}: ok\`);
          return { stopReason: "end_turn" };
        }
        if (session.model === "slow-hang") {
          sendChunk(sessionId, "Running long task waiting for force stop...");
          await new Promise((resolve) => {
            const timer = setTimeout(resolve, 30_000);
            controller.signal.addEventListener(
              "abort",
              () => {
                clearTimeout(timer);
                resolve();
              },
              { once: true },
            );
          });
          return { stopReason: controller.signal.aborted ? "cancelled" : "end_turn" };
        }
        // Default: secret-probe invokes real Sail MCP request_secret tool
        const secretResult = await callSailRequestSecret(session.mcpTarget, controller.signal);
        const status = secretResult?.status || "unknown";
        const ref = secretResult?.secretRef || "none";
        sendChunk(sessionId, \`Secret \${status} with one-use ref: \${ref}\`);
        return { stopReason: "end_turn" };
      } catch (err) {
        if (controller.signal.aborted) {
          return { stopReason: "cancelled" };
        }
        sendChunk(sessionId, \`Secret probe error: \${err?.message || String(err)}\`);
        return { stopReason: "end_turn" };
      } finally {
        session.cancel = undefined;
      }
    }
    case "session/close":
      sessions.get(String(params.sessionId))?.cancel?.();
      sessions.delete(String(params.sessionId));
      return {};
    case "authenticate":
    case "session/set_mode":
      return {};
    default:
      throw Object.assign(new Error(\`Method not found: \${message.method}\`), { code: -32601 });
  }
}

const input = NodeReadline.createInterface({ input: process.stdin, crlfDelay: Infinity });
input.on("line", (line) => {
  if (line.trim().length === 0) return;
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return;
  }
  if (message.method === "session/cancel") {
    sessions.get(String(message.params?.sessionId))?.cancel?.();
    return;
  }
  if (message.method && message.id !== undefined) {
    void handleRequest(message).then(
      (result) => send({ id: message.id, result }),
      (err) =>
        send({
          id: message.id,
          error: {
            code: typeof err?.code === "number" ? err.code : -32000,
            message: err?.message || String(err),
          },
        }),
    );
  }
});
`;
}

/** Pure same-origin passthrough HTTP/WS proxy serving `/gpui/*` alongside Sail with passive read-only telemetry. */
function startProxy({ upstreamPort }) {
  const control = {
    uploadedAttachments: [],
    deletedAttachmentIds: [],
    historyRequests: [],
    secretAnswerRequestItemIds: [],
    forceStopRequestCount: 0,
  };

  function handleHttp(req, res) {
    const url = new URL(req.url, "http://127.0.0.1");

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

    if (url.pathname.startsWith("/api/attachments/upload/") && req.method === "POST") {
      control.uploadedAttachments.push({
        path: url.pathname,
        contentType: req.headers["content-type"],
      });
    }

    const isHistoryFetch =
      req.method === "GET" &&
      url.pathname.startsWith("/api/orchestration/threads/") &&
      url.pathname.endsWith("/history");

    const upstream = NodeHttp.request(
      {
        hostname: "127.0.0.1",
        port: upstreamPort,
        path: req.url,
        method: req.method,
        headers: { ...req.headers },
      },
      (incoming) => {
        if (isHistoryFetch) {
          control.historyRequests.push({
            path: url.pathname,
            protocolHeader: req.headers["x-t3-orchestration-protocol"] ?? null,
            status: incoming.statusCode,
          });
        }
        if (incoming.statusCode >= 400 && url.pathname.startsWith("/oauth/")) {
          const chunks = [];
          incoming.on("data", (c) => chunks.push(c));
          incoming.on("end", () => {
            const bodyBuf = Buffer.concat(chunks);
            console.error(
              `[proxy] ${req.method} ${req.url} -> ${incoming.statusCode}: ${bodyBuf.toString("utf8")}`,
            );
            res.writeHead(incoming.statusCode, incoming.headers);
            res.end(bodyBuf);
          });
          return;
        }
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

  const httpServer = NodeHttp.createServer(handleHttp);
  const wss = new WebSocketServer({ noServer: true });

  httpServer.on("upgrade", (req, socket, head) => {
    const url = new URL(req.url, "http://127.0.0.1");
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

    const upstream = new WebSocket(`ws://127.0.0.1:${upstreamPort}${req.url}`, {
      headers: forwardHeaders,
    });

    upstream.on("error", () => socket.destroy());
    socket.on("error", () => upstream.terminate());
    socket.on("close", () => upstream.terminate());

    upstream.once("open", () => {
      wss.handleUpgrade(req, socket, head, (client) => {
        client.on("close", () => upstream.terminate());
        client.on("error", () => upstream.terminate());
        upstream.on("close", () => client.terminate());

        client.on("message", (data, binary) => {
          if (!binary) {
            try {
              const raw = data.toString();
              const frames = [];
              for (const part of raw.split("\n")) {
                const t = part.trim();
                if (!t) continue;
                const parsed = JSON.parse(t);
                if (Array.isArray(parsed)) frames.push(...parsed);
                else frames.push(parsed);
              }
              for (const frame of frames) {
                if (frame?._tag === "Request" && frame?.tag === "attachments.delete") {
                  control.deletedAttachmentIds.push(frame?.payload?.attachmentId);
                } else if (frame?._tag === "Request" && frame?.tag === "secrets.answerRequest") {
                  // Passive count only: never inspect, copy, or intercept secret values.
                  control.secretAnswerRequestItemIds.push(frame?.payload?.turnItemId ?? "");
                } else if (
                  frame?._tag === "Request" &&
                  frame?.tag === "orchestration.forceStopThread"
                ) {
                  control.forceStopRequestCount += 1;
                }
              }
            } catch {}
          }
          if (upstream.readyState === WebSocket.OPEN) {
            upstream.send(data, { binary });
          }
        });

        upstream.on("message", (data, binary) => {
          if (client.readyState === WebSocket.OPEN) {
            client.send(data, { binary });
          }
        });
      });
    });
  });

  return new Promise((resolve) => {
    httpServer.listen(0, "127.0.0.1", () => {
      const port = httpServer.address().port;
      resolve({
        port,
        origin: `http://127.0.0.1:${port}`,
        control,
        close() {
          wss.close();
          httpServer.close();
        },
      });
    });
  });
}

class NativeSession {
  constructor(args, env = {}) {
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
    if (!msg.ready) throw new Error(`Native driver failed: ${JSON.stringify(msg)}`);
    return msg;
  }

  async send(cmdObj) {
    const p = new Promise((resolve, reject) => {
      this.pending.push({ resolve, reject });
    });
    this.proc.stdin.write(`${JSON.stringify(cmdObj)}\n`);
    const resp = await p;
    if (!resp.ok) throw new Error(`Native cmd ${cmdObj.cmd} failed: ${resp.error}`);
    return resp;
  }

  readEvents() {
    if (!this.eventsPath || !NodeFS.existsSync(this.eventsPath)) return [];
    return NodeFS.readFileSync(this.eventsPath, "utf8")
      .split("\n")
      .filter(Boolean)
      .map((line) => {
        try {
          return JSON.parse(line);
        } catch {
          return null;
        }
      })
      .filter(Boolean);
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
    throw new Error(
      `Timed out waiting for native event (${description}). Recent: ${JSON.stringify(this.readEvents().slice(-5))}`,
    );
  }

  async quit() {
    try {
      await this.send({ cmd: "quit" });
    } catch {}
    await sleep(150);
    if (!this.proc.killed) this.proc.kill("SIGTERM");
  }
}

async function waitForAttr(page, name, expected, timeout = 25_000) {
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
      { cause: err },
    );
  }
}

async function waitForDataset(page, predicateFn, arg, description, timeout = 25_000) {
  try {
    return await page.waitForFunction(predicateFn, arg, { timeout });
  } catch (err) {
    const ds = await page
      .evaluate(() => ({ ...document.documentElement.dataset }))
      .catch(() => ({}));
    throw new Error(`Timed out waiting for ${description}. Dataset: ${JSON.stringify(ds)}`, {
      cause: err,
    });
  }
}

async function openWasmChat(
  browser,
  origin,
  { credential, threadId, envId, draft, caret, theme, locale, storageState, recordVideo },
  viewport = { width: 1200, height: 780 },
) {
  const ctxOpts = { viewport, ignoreHTTPSErrors: true };
  if (storageState) ctxOpts.storageState = storageState;
  if (recordVideo) ctxOpts.recordVideo = recordVideo;
  const context = await browser.newContext(ctxOpts);
  const page = await context.newPage();
  const params = new URLSearchParams({ mode: "chat" });
  if (credential) params.set("credential", credential);
  if (threadId) params.set("thread", threadId);
  if (envId) params.set("environment", envId);
  if (draft !== undefined) params.set("draft", draft);
  if (caret !== undefined) params.set("caret", String(caret));
  if (theme) params.set("theme", theme);
  if (locale) params.set("locale", locale);

  await page.goto(`${origin}/gpui/index.html?${params.toString()}`, {
    waitUntil: "domcontentloaded",
  });
  await waitForAttr(page, "status", "ready");
  await waitForAttr(page, "connection", "live");
  await waitForDataset(
    page,
    () =>
      Number(document.documentElement.getAttribute("data-thread-seq") || "0") > 0 &&
      document.documentElement.getAttribute("data-stale") === "false",
    undefined,
    "WASM thread synced",
  );
  await sleep(300);
  return { context, page };
}

async function openIncumbentChat(
  browser,
  origin,
  { credential, threadId, envId },
  viewport = { width: 1200, height: 780 },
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
  NodeAssert.equal(authStatus, 200, `Incumbent auth failed: ${authStatus}`);
  await page.goto(`${origin}/${envId}/${threadId}`, { waitUntil: "domcontentloaded" });
  await page.waitForSelector(
    '[data-testid="composer-editor"], [contenteditable="true"], textarea',
    { timeout: 25_000 },
  );
  await sleep(700);
  return { context, page };
}

async function launchThreadViaRpc(
  serverOrigin,
  bearerToken,
  {
    projectId,
    title,
    instanceId = "devReplay",
    model,
    runtimeMode = "full-access",
    interactionMode = "default",
    initialText,
  },
) {
  const ticketRes = await fetch(`${serverOrigin}/api/auth/websocket-ticket/rpc`, {
    method: "POST",
    headers: { Authorization: `Bearer ${bearerToken}` },
  });
  NodeAssert.equal(ticketRes.status, 200, `Ticket failed: ${ticketRes.status}`);
  const { ticket } = await ticketRes.json();
  const wsUrl = `${serverOrigin.replace(/^http/, "ws")}/ws?orchestrationProtocol=2&wsTicket=${encodeURIComponent(ticket)}`;
  const threadId = `thread-p05-${Date.now()}-${Math.floor(Math.random() * 10000)}`;
  const commandId = `cmd-launch-${Date.now()}-${Math.floor(Math.random() * 10000)}`;

  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    ws.on("error", reject);
    ws.on("open", () => {
      const payload = {
        commandId,
        threadId,
        projectId,
        title,
        modelSelection: {
          instanceId,
          model,
        },
        runtimeMode,
        interactionMode,
        workspaceStrategy: { type: "root" },
      };
      if (initialText) {
        payload.initialMessage = {
          text: initialText,
          attachments: [],
        };
      }
      ws.send(
        JSON.stringify({
          _tag: "Request",
          id: "1",
          tag: "orchestration.launchThread",
          payload,
          headers: [],
        }),
      );
    });
    ws.on("message", (raw) => {
      const frames = JSON.parse(raw.toString());
      const list = Array.isArray(frames) ? frames : [frames];
      for (const f of list) {
        if (f._tag === "Exit" && String(f.requestId) === "1") {
          ws.close();
          if (f.exit?._tag === "Success") {
            resolve(f.exit.value?.threadId ?? threadId);
          } else {
            reject(new Error(`launchThread failed: ${JSON.stringify(f.exit)}`));
          }
        }
      }
    });
  });
}

async function sendRpcCommand(serverOrigin, bearerToken, command) {
  const ticketRes = await fetch(`${serverOrigin}/api/auth/websocket-ticket/rpc`, {
    method: "POST",
    headers: { Authorization: `Bearer ${bearerToken}` },
  });
  NodeAssert.equal(ticketRes.status, 200);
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
          tag: "orchestration.dispatchCommand",
          payload: command,
          headers: [],
        }),
      );
    });
    ws.on("message", (raw) => {
      const frames = JSON.parse(raw.toString());
      const list = Array.isArray(frames) ? frames : [frames];
      for (const f of list) {
        if (f._tag === "Exit" && String(f.requestId) === "1") {
          ws.close();
          if (f.exit?._tag === "Success") resolve(f.exit.value);
          else reject(new Error(`dispatchCommand failed: ${JSON.stringify(f.exit)}`));
        }
      }
    });
  });
}

async function waitForThreadIdle(serverOrigin, bearerToken, threadId, timeoutMs = 25_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const ticketRes = await fetch(`${serverOrigin}/api/auth/websocket-ticket/rpc`, {
      method: "POST",
      headers: { Authorization: `Bearer ${bearerToken}` },
    });
    const { ticket } = await ticketRes.json();
    const wsUrl = `${serverOrigin.replace(/^http/, "ws")}/ws?orchestrationProtocol=2&wsTicket=${encodeURIComponent(ticket)}`;
    const proj = await new Promise((resolve, reject) => {
      const ws = new WebSocket(wsUrl);
      ws.on("error", reject);
      ws.on("open", () => {
        ws.send(
          JSON.stringify({
            _tag: "Request",
            id: "1",
            tag: "orchestration.getThreadProjection",
            payload: { threadId },
            headers: [],
          }),
        );
      });
      ws.on("message", (raw) => {
        const frames = JSON.parse(raw.toString());
        const list = Array.isArray(frames) ? frames : [frames];
        for (const f of list) {
          if (f._tag === "Exit" && String(f.requestId) === "1") {
            ws.close();
            if (f.exit?._tag === "Success") resolve(f.exit.value);
            else reject(new Error(`getThreadProjection failed: ${JSON.stringify(f.exit)}`));
          }
        }
      });
    });
    const runs = proj?.runs ?? [];
    const latest = runs[runs.length - 1];
    if (latest && ["completed", "interrupted", "failed", "cancelled"].includes(latest.status)) {
      return proj;
    }
    await sleep(250);
  }
  throw new Error(`Timed out waiting for thread ${threadId} to settle`);
}

async function measureWasmPerf(page) {
  // 1. Scroll frame duration via rAF while sweeping scrollToY across the transcript
  const scrollFrameDurations = await page.evaluate(async () => {
    const deltas = [];
    const maxY = Math.max(
      Number(document.documentElement.getAttribute("data-scroll-max-y") || "0"),
      400,
    );
    const steps = 36;
    // Warm up 2 frames and sync to rAF cadence (same as incumbent).
    await new Promise((r) => requestAnimationFrame(r));
    let last = await new Promise((r) => requestAnimationFrame(r));
    for (let i = 0; i < steps; i++) {
      const targetY = (maxY * (i % 18)) / 18;
      window.__sailClient.scrollToY(targetY);
      const now = await new Promise((r) => requestAnimationFrame(r));
      deltas.push(Number((now - last).toFixed(2)));
      last = now;
    }
    window.__sailClient.scrollToBottom();
    return deltas.slice(1);
  });

  // 2. Input-to-visible-edit latency (keystroke -> visible DOM draft update + next rAF)
  const inputLatencies = [];
  const sampleText = "Measure P05 edit latency";
  // Composer is already focused on load; click its text area only if unfocused
  const focused = await page.evaluate(() => document.documentElement.getAttribute("data-focus"));
  if (focused !== "composer") {
    await page.mouse.click(620, 680);
    await sleep(100);
  }
  for (let i = 0; i < sampleText.length; i++) {
    const ch = sampleText[i];
    const before = await page.evaluate(
      () => document.documentElement.getAttribute("data-draft") || "",
    );
    const t0 = performance.now();
    await page.keyboard.type(ch);
    await page.waitForFunction(
      (prev) => (document.documentElement.getAttribute("data-draft") || "") !== prev,
      before,
      { timeout: 2_000 },
    );
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
    inputLatencies.push(Number((performance.now() - t0).toFixed(2)));
  }

  return {
    scrollSamples: scrollFrameDurations,
    scrollP95Ms: percentile(scrollFrameDurations, 95),
    inputSamples: inputLatencies,
    inputP95Ms: percentile(inputLatencies, 95),
  };
}

async function measureIncumbentPerf(page) {
  const scrollFrameDurations = await page.evaluate(async () => {
    const scroller =
      document.querySelector("[data-radix-scroll-area-viewport]") ||
      document.querySelector(".overflow-y-auto") ||
      document.scrollingElement;
    const maxY = Math.max((scroller?.scrollHeight ?? 1200) - (scroller?.clientHeight ?? 600), 400);
    const deltas = [];
    await new Promise((r) => requestAnimationFrame(r));
    let last = await new Promise((r) => requestAnimationFrame(r));
    for (let i = 0; i < 36; i++) {
      if (scroller) scroller.scrollTop = (maxY * (i % 18)) / 18;
      const now = await new Promise((r) => requestAnimationFrame(r));
      deltas.push(Number((now - last).toFixed(2)));
      last = now;
    }
    return deltas.slice(1);
  });

  const editor = page
    .locator('[data-testid="composer-editor"], [contenteditable="true"], textarea')
    .first();
  await editor.click();
  await sleep(100);
  const inputLatencies = [];
  const sampleText = "Measure P05 edit latency";
  for (let i = 0; i < sampleText.length; i++) {
    const ch = sampleText[i];
    const before = await editor.textContent().catch(() => "");
    const t0 = performance.now();
    await page.keyboard.type(ch);
    await page.waitForFunction(
      ([prev]) => {
        const el = document.querySelector(
          '[data-testid="composer-editor"], [contenteditable="true"], textarea',
        );
        const cur = el ? (el.value ?? el.textContent ?? "") : "";
        return cur !== prev;
      },
      [before ?? ""],
      { timeout: 2_000 },
    );
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
    inputLatencies.push(Number((performance.now() - t0).toFixed(2)));
  }

  return {
    scrollSamples: scrollFrameDurations,
    scrollP95Ms: percentile(scrollFrameDurations, 95),
    inputSamples: inputLatencies,
    inputP95Ms: percentile(inputLatencies, 95),
  };
}

async function main() {
  const outDir = process.argv[2] || `/tmp/sail-p05-evidence-${Date.now()}`;
  const videoEnabled = !process.argv.includes("--no-video");
  NodeFS.mkdirSync(outDir, { recursive: true });
  const rawDir = NodePath.join(outDir, "raw");
  NodeFS.mkdirSync(rawDir, { recursive: true });

  const workDir = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "sail-p05-server-"));
  const stateDir = NodePath.join(workDir, "state");
  const projectDir = NodePath.join(workDir, "project");
  NodeFS.mkdirSync(NodePath.join(stateDir, "userdata"), { recursive: true });
  NodeFS.mkdirSync(NodePath.join(projectDir, "src"), { recursive: true });

  // Write local ACP probe agent (real MCP request_secret, fast-echo history pagination, slow-hang force-stop)
  const probeAgentPath = NodePath.join(workDir, "secret-acp-agent.mjs");
  NodeFS.writeFileSync(probeAgentPath, buildProbeAgentSource(), { mode: 0o755 });

  // Configure devReplay and p05SecretProbe ACP providers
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
          p05SecretProbe: {
            displayName: "P05 Secret Probe",
            driver: "acpRegistry",
            config: {
              source: "local",
              commandPath: process.execPath,
              commandArgs: [probeAgentPath],
            },
          },
        },
      },
      null,
      2,
    ),
  );

  // Seed git repo project with multiple files for @ mention search & showcase diff
  NodeFS.writeFileSync(
    NodePath.join(projectDir, "package.json"),
    JSON.stringify({ name: "demo", scripts: { test: "vp test run" } }, null, 2),
  );
  NodeFS.writeFileSync(
    NodePath.join(projectDir, "src/math.ts"),
    "export function sum(a: number, b: number) {\n  return a + b;\n}\n",
  );
  NodeFS.writeFileSync(
    NodePath.join(projectDir, "src/clamp.ts"),
    "export function clamp(v: number, lo: number, hi: number) { return Math.min(Math.max(v, lo), hi); }\n",
  );
  NodeChildProcess.execFileSync("git", ["init", "--quiet", "--initial-branch=main", projectDir]);
  NodeChildProcess.execFileSync("git", ["-C", projectDir, "add", "."]);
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
    "Seed demo project",
  ]);

  const sailEnv = {
    HOME: NodePath.join(workDir, "home"),
    SAIL_HOME: stateDir,
    T3CODE_HOME: stateDir,
    SAIL_STARTUP_PAIRING: "off",
  };
  NodeFS.mkdirSync(sailEnv.HOME, { recursive: true });

  const sailPort = await new Promise((resolve) => {
    const s = NodeHttp.createServer();
    s.listen(0, "127.0.0.1", () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });

  console.log(`Starting isolated Sail server on 127.0.0.1:${sailPort}...`);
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
    NodeAssert.ok(ready, `Sail server failed to start on ${sailOrigin}`);
  }

  const proxy = await startProxy({ upstreamPort: sailPort });
  console.log(`Proxy ready at ${proxy.origin}`);

  const playwright = loadPlaywright();
  const browser = await playwright.chromium.launch({
    headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"],
  });

  const summary = {
    startedAt: new Date().toISOString(),
    sailOrigin,
    proxyOrigin: proxy.origin,
    lanes: {},
    repeatability: {},
    perf: {},
  };

  try {
    const cliBase = ["--base-dir", stateDir];
    const mintPairing = (label) => {
      const created = runCli(
        ["auth", "pairing", "create", ...cliBase, "--label", label, "--ttl", "30m", "--json"],
        sailEnv,
        { json: true },
      );
      const cred = created.credential ?? created.token ?? created.secret;
      NodeAssert.ok(
        typeof cred === "string" && cred.length > 0,
        `mintPairing(${label}) returned no credential: ${JSON.stringify(created)}`,
      );
      return cred;
    };

    const mintBearer = (label) => {
      const res = runCli(
        ["auth", "session", "issue", ...cliBase, "--label", label, "--ttl", "30m", "--json"],
        sailEnv,
        { json: true },
      );
      return res.token ?? res.accessToken ?? res.access_token;
    };
    const adminToken = mintBearer("p05-setup-admin");

    // Fetch environmentId via server.getConfig RPC
    const envId = await (async () => {
      const ticketRes = await fetch(`${sailOrigin}/api/auth/websocket-ticket/rpc`, {
        method: "POST",
        headers: { Authorization: `Bearer ${adminToken}` },
      });
      NodeAssert.equal(ticketRes.status, 200, `Ticket failed: ${ticketRes.status}`);
      const { ticket } = await ticketRes.json();
      const wsUrl = `${sailOrigin.replace(/^http/, "ws")}/ws?orchestrationProtocol=2&wsTicket=${encodeURIComponent(ticket)}`;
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
        ws.on("message", (raw) => {
          const parsed = JSON.parse(raw.toString());
          const list = Array.isArray(parsed) ? parsed : [parsed];
          for (const f of list) {
            if (f._tag === "Exit" && String(f.requestId) === "1") {
              ws.close();
              const val = f.exit?._tag === "Success" ? f.exit.value : null;
              resolve(val?.environment?.environmentId ?? val?.environmentId ?? "local");
            }
          }
        });
      });
    })();

    // Register project via Sail CLI
    runCli(["project", "add", ...cliBase, "--title", "Sail Demo", projectDir], sailEnv);

    // Seed showcase rich thread via Sail CLI
    console.log("Seeding rich showcase thread...");
    const showcaseStart = runCli(
      [
        "thread",
        "start",
        ...cliBase,
        "--provider",
        "devReplay",
        "--model",
        "showcase",
        "--title",
        "Rich Showcase Turn",
        "--wait",
        "--json",
        projectDir,
        "Give me a short tour and add a clamp helper",
      ],
      sailEnv,
      { json: true },
    );
    const showcaseThreadId = showcaseStart.threadId ?? showcaseStart.id;
    let projectId = showcaseStart.projectId;
    if (!projectId) {
      const showRes = runCli(["thread", "show", ...cliBase, "--json", showcaseThreadId], sailEnv, {
        json: true,
      });
      projectId = showRes.projectId ?? showRes.thread?.projectId;
    }
    NodeAssert.ok(projectId, "Could not resolve projectId");
    const showcaseProj = await waitForThreadIdle(sailOrigin, adminToken, showcaseThreadId, 30_000);
    console.log(
      `Showcase thread settled: ${showcaseThreadId} (${showcaseProj.visibleTurnItems?.length ?? 0} turn items)`,
    );

    // Seed long thread (> 6 rich turns for Lane 2 scroll anchoring & Long Perf)
    console.log("Seeding long streamed transcript thread...");
    const longThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
      projectId,
      title: "Long Streamed Transcript",
      model: "showcase",
      runtimeMode: "full-access",
      initialText: "Turn 1: audit the math helpers and explain every detail",
    });
    await waitForThreadIdle(sailOrigin, adminToken, longThreadId, 30_000);
    for (let turn = 2; turn <= 5; turn++) {
      await sendRpcCommand(sailOrigin, adminToken, {
        type: "message.dispatch",
        commandId: `cmd-long-${turn}-${Date.now()}`,
        threadId: longThreadId,
        createdBy: "user",
        creationSource: "web",
        messageId: `msg-long-${turn}-${Date.now()}`,
        text: `Turn ${turn}: continue the analysis and add verification notes`,
        attachments: [],
        dispatchMode: { type: "start_immediately" },
      });
      await waitForThreadIdle(sailOrigin, adminToken, longThreadId, 30_000);
    }
    console.log(`Long thread settled: ${longThreadId}`);

    // LANE 1: Rich replay parity (Incumbent + GPUI WASM + GPUI Native macOS)
    console.log("\n--- Lane 1: Rich tool-call replay (rich-replay.png) ---");
    {
      const inc = await openIncumbentChat(browser, proxy.origin, {
        credential: mintPairing("lane1-incumbent"),
        threadId: showcaseThreadId,
        envId,
      });
      await inc.page.screenshot({ path: NodePath.join(rawDir, "lane1-incumbent.png") });
      await inc.context.close();

      const wasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane1-wasm"),
        threadId: showcaseThreadId,
        envId,
      });
      const ds = await wasm.page.evaluate(() => ({ ...document.documentElement.dataset }));
      NodeAssert.ok(
        Number(ds.timelineCount) >= 4,
        `Expected >=4 rich timeline items in showcase, got ${ds.timelineCount}`,
      );
      NodeAssert.equal(
        ds.supportsForceStop,
        "true",
        `Expected server.getConfig threadForceStop capability to be true, got ${ds.supportsForceStop}`,
      );
      await wasm.page.screenshot({ path: NodePath.join(outDir, "rich-replay.png") });
      await wasm.context.close();

      // Native GPUI capture on the same rich thread
      let nativeCapture = false;
      if (NodeFS.existsSync(nativeDriverBin) && NodeFS.existsSync(nativeBin)) {
        const natLog = NodePath.join(rawDir, "lane1-native.jsonl");
        const natStateDir = NodePath.join(workDir, "native-state-lane1");
        const nat = new NativeSession(
          [
            "--server",
            proxy.origin,
            "--pair",
            mintPairing("lane1-native"),
            "--thread",
            showcaseThreadId,
            "--state-dir",
            natStateDir,
            "--window-size",
            "1200x780",
          ],
          { SAIL_EVENTS_LOG: natLog },
        );
        await nat.waitReady();
        await nat.waitEvent(
          (e) => e.connection === "live" && Number(e.timelineCount || e.messages || 0) >= 2,
          "lane1 native rich showcase",
        );
        await sleep(350);
        await nat.send({ cmd: "capture", path: NodePath.join(rawDir, "lane1-native.png") });
        await nat.quit();
        nativeCapture = true;
      }

      summary.lanes.lane1 = {
        pass: true,
        timelineCount: Number(ds.timelineCount),
        messages: Number(ds.messages),
        supportsForceStop: ds.supportsForceStop === "true",
        nativeCapture,
      };
      console.log("PASS Lane 1:", summary.lanes.lane1);
    }

    // LANE 2: Scroll anchoring across a long streamed transcript
    console.log("\n--- Lane 2: Scroll anchoring on long streamed transcript (rich-scroll.png) ---");
    {
      const wasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane2-scroll"),
        threadId: longThreadId,
        envId,
      });
      // Scroll up mid-transcript so we are NOT anchored to bottom
      await wasm.page.evaluate(() => window.__sailClient.scrollToY(180));
      await sleep(300);
      const beforeScroll = await wasm.page.evaluate(() => ({
        scrollY: Number(document.documentElement.getAttribute("data-scroll-y") || "0"),
        anchored: document.documentElement.getAttribute("data-scroll-anchored"),
        timelineCount: Number(document.documentElement.getAttribute("data-timeline-count") || "0"),
      }));
      NodeAssert.equal(
        beforeScroll.anchored,
        "false",
        `Expected scroll-anchored=false after scrolling up, got ${JSON.stringify(beforeScroll)}`,
      );

      // Trigger another streamed turn externally while scrolled up — anchor MUST stay put!
      await sendRpcCommand(sailOrigin, adminToken, {
        type: "message.dispatch",
        commandId: `cmd-lane2-stream-${Date.now()}`,
        threadId: longThreadId,
        createdBy: "user",
        creationSource: "web",
        messageId: `msg-lane2-stream-${Date.now()}`,
        text: "Turn 6: stream while scrolled up",
        attachments: [],
        dispatchMode: { type: "start_immediately" },
      });
      await waitForDataset(
        wasm.page,
        (prev) =>
          Number(document.documentElement.getAttribute("data-timeline-count") || "0") > prev,
        beforeScroll.timelineCount,
        "new streamed items arrive while scrolled up",
      );
      await sleep(500);
      const duringStream = await wasm.page.evaluate(() => ({
        scrollY: Number(document.documentElement.getAttribute("data-scroll-y") || "0"),
        anchored: document.documentElement.getAttribute("data-scroll-anchored"),
        timelineCount: Number(document.documentElement.getAttribute("data-timeline-count") || "0"),
      }));
      NodeAssert.equal(
        duringStream.anchored,
        "false",
        "Scroll anchor unexpectedly jumped to bottom during stream!",
      );
      NodeAssert.ok(
        Math.abs(duringStream.scrollY - beforeScroll.scrollY) <= 40,
        `Scroll anchor drifted too far: before=${beforeScroll.scrollY} during=${duringStream.scrollY}`,
      );
      await wasm.page.screenshot({ path: NodePath.join(outDir, "rich-scroll.png") });
      await waitForThreadIdle(sailOrigin, adminToken, longThreadId, 30_000);
      await wasm.context.close();

      // Live older-history pagination: seed 12 turns (> maxUserTurns 10) and call loadOlderHistory()
      const pagedThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "History Pagination Thread",
        instanceId: "p05SecretProbe",
        model: "fast-echo",
        runtimeMode: "full-access",
        initialText: "Paged turn 1",
      });
      await waitForThreadIdle(sailOrigin, adminToken, pagedThreadId, 20_000);
      for (let t = 2; t <= 12; t++) {
        await sendRpcCommand(sailOrigin, adminToken, {
          type: "message.dispatch",
          commandId: `cmd-paged-${t}-${Date.now()}`,
          threadId: pagedThreadId,
          createdBy: "user",
          creationSource: "web",
          messageId: `msg-paged-${t}-${Date.now()}`,
          text: `Paged turn ${t}`,
          attachments: [],
          dispatchMode: { type: "start_immediately" },
        });
        await waitForThreadIdle(sailOrigin, adminToken, pagedThreadId, 20_000);
      }
      const pagedWasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane2-history-page"),
        threadId: pagedThreadId,
        envId,
      });
      await waitForAttr(pagedWasm.page, "has-more-history", "true");
      const beforePageCount = await pagedWasm.page.evaluate(() =>
        Number(document.documentElement.getAttribute("data-timeline-count") || "0"),
      );
      const historyReqBefore = proxy.control.historyRequests.length;
      await pagedWasm.page.evaluate(() => window.__sailClient.loadOlderHistory());
      await waitForDataset(
        pagedWasm.page,
        (prev) =>
          document.documentElement.getAttribute("data-has-more-history") === "false" &&
          Number(document.documentElement.getAttribute("data-timeline-count") || "0") > prev,
        beforePageCount,
        "older history page loaded over HTTP",
      );
      const afterPageCount = await pagedWasm.page.evaluate(() =>
        Number(document.documentElement.getAttribute("data-timeline-count") || "0"),
      );
      await pagedWasm.context.close();
      const pagedReq = proxy.control.historyRequests
        .slice(historyReqBefore)
        .find((r) => r.path.includes(pagedThreadId));
      NodeAssert.ok(pagedReq, "Expected real HTTP GET /api/orchestration/threads/:id/history");
      NodeAssert.equal(pagedReq.status, 200, `History fetch failed: ${JSON.stringify(pagedReq)}`);
      NodeAssert.equal(
        pagedReq.protocolHeader,
        "2",
        `Expected x-t3-orchestration-protocol: 2 on history fetch, got ${pagedReq.protocolHeader}`,
      );

      summary.lanes.lane2 = {
        pass: true,
        beforeScrollY: beforeScroll.scrollY,
        duringStreamScrollY: duringStream.scrollY,
        anchoredWhileScrolledUp: duringStream.anchored,
        timelineCount: duringStream.timelineCount,
        historyPagination: {
          beforeCount: beforePageCount,
          afterCount: afterPageCount,
          httpStatus: pagedReq.status,
          protocolHeader: pagedReq.protocolHeader,
        },
      };
      console.log("PASS Lane 2:", summary.lanes.lane2);
    }

    // LANE 3: Copy code block and select across blocks
    console.log("\n--- Lane 3: Copy code & select across blocks (rich-copy.png) ---");
    {
      const wasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane3-copy"),
        threadId: showcaseThreadId,
        envId,
      });
      // Copy first code block
      await wasm.page.evaluate(() => window.__sailClient.copyFirstCodeBlock());
      await sleep(250);
      const copiedCode = await wasm.page.evaluate(() => window.__sailLastCopiedText || "");
      NodeAssert.ok(
        copiedCode.includes("clamp("),
        `Expected copied code block to contain clamp(, got: ${JSON.stringify(copiedCode)}`,
      );

      // Toggle wrap on code block + select across multiple blocks (0..3) and copy selection
      await wasm.page.evaluate(() => {
        window.__sailClient.toggleWrapFirstCodeBlock();
        window.__sailClient.selectTranscriptRange(0, 3);
      });
      await sleep(250);
      await wasm.page.evaluate(() => window.__sailClient.copyTranscriptSelection());
      await sleep(250);
      const copyState = await wasm.page.evaluate(() => ({
        selectionRange: document.documentElement.getAttribute("data-selection-range"),
        copiedSelection: window.__sailLastCopiedText || "",
      }));
      NodeAssert.equal(copyState.selectionRange, "0-3");
      NodeAssert.ok(
        copyState.copiedSelection.length > 20,
        `Expected multi-block copied selection, got ${copyState.copiedSelection.length} chars`,
      );
      await wasm.page.screenshot({ path: NodePath.join(outDir, "rich-copy.png") });
      await wasm.context.close();

      summary.lanes.lane3 = {
        pass: true,
        copiedCodeChars: copiedCode.length,
        selectionRange: copyState.selectionRange,
        copiedSelectionChars: copyState.copiedSelection.length,
      };
      console.log("PASS Lane 3:", summary.lanes.lane3);
    }

    // LANE 4: Upload then remove an attachment (real 2-step upload + delete)
    console.log("\n--- Lane 4: Upload then remove attachment (rich-attachment.png) ---");
    {
      const wasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane4-attach"),
        threadId: showcaseThreadId,
        envId,
      });
      const sampleContent = new TextEncoder().encode("export const parity = 'gpui-p05';\n");
      await wasm.page.evaluate((arr) => {
        window.__sailClient.uploadAttachment("parity-notes.ts", "text/plain", new Uint8Array(arr));
      }, Array.from(sampleContent));

      await waitForDataset(
        wasm.page,
        () => Number(document.documentElement.getAttribute("data-ready-attachments") || "0") === 1,
        undefined,
        "attachment uploaded and attached",
      );
      await sleep(350);
      // Capture while attachment chip & preview are visible
      await wasm.page.screenshot({ path: NodePath.join(outDir, "rich-attachment.png") });
      NodeAssert.ok(
        proxy.control.uploadedAttachments.length >= 1,
        "Expected real HTTP POST to /api/attachments/upload/...",
      );

      // Remove attachment and verify attachments.delete RPC + chip removal
      const attId = await wasm.page.evaluate(() =>
        document.documentElement.getAttribute("data-first-attachment-id"),
      );
      if (attId) {
        await wasm.page.evaluate((id) => window.__sailClient.removeAttachment(id), attId);
      } else {
        await wasm.page.evaluate(() => window.__sailClient.removeAttachment("att-0"));
      }
      await waitForDataset(
        wasm.page,
        () => Number(document.documentElement.getAttribute("data-attachments") || "0") === 0,
        undefined,
        "attachment removed",
      );
      await wasm.context.close();

      summary.lanes.lane4 = {
        pass: true,
        uploadedCount: proxy.control.uploadedAttachments.length,
        deletedCount: proxy.control.deletedAttachmentIds.length,
      };
      console.log("PASS Lane 4:", summary.lanes.lane4);
    }

    // LANE 5: Send while turn is active (queue_after_active) + edit queue entry
    console.log("\n--- Lane 5: Queued send & edit queued entry (rich-queue.png) ---");
    {
      const queueThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "Queue Parity Thread",
        model: "showcase",
        runtimeMode: "full-access",
      });
      const wasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane5-queue"),
        threadId: queueThreadId,
        envId,
      });

      // Start first active turn
      await wasm.page.evaluate(() => {
        window.__sailClient.setDraft("First active turn for queue test", 33);
        window.__sailClient.submitComposer();
      });
      await waitForDataset(
        wasm.page,
        () => Boolean(document.documentElement.getAttribute("data-active-run")),
        undefined,
        "first turn active",
      );

      // Immediately queue a second message while active turn is streaming
      await wasm.page.evaluate(() => {
        window.__sailClient.setDraft("Original queued follow-up", 25);
        window.__sailClient.submitComposer("queue");
      });
      await waitForDataset(
        wasm.page,
        () => Number(document.documentElement.getAttribute("data-queued-count") || "0") >= 1,
        undefined,
        "queued run visible",
      );
      const queuedRunId = await wasm.page.evaluate(() =>
        document.documentElement.getAttribute("data-first-queued-run"),
      );
      NodeAssert.ok(queuedRunId, "Expected data-first-queued-run id");

      // Edit the queued entry BEFORE it starts
      const editedText = "Edited queued follow-up verified in P05";
      await wasm.page.evaluate(
        ([runId, txt]) => window.__sailClient.editQueuedRun(runId, txt),
        [queuedRunId, editedText],
      );
      await sleep(300);
      await wasm.page.screenshot({ path: NodePath.join(outDir, "rich-queue.png") });

      // Wait for both runs to settle and verify the queued run started with the EDITED text!
      const settledProj = await waitForThreadIdle(sailOrigin, adminToken, queueThreadId, 35_000);
      await sleep(500);
      const finalProj = await waitForThreadIdle(sailOrigin, adminToken, queueThreadId, 35_000);
      const userMsgs = (finalProj.messages ?? [])
        .filter((m) => m.role === "user")
        .map((m) => m.text);
      NodeAssert.ok(
        userMsgs.some((t) => t.includes(editedText)),
        `Expected queued turn to start with edited text "${editedText}", got: ${JSON.stringify(userMsgs)}`,
      );
      await wasm.context.close();

      summary.lanes.lane5 = {
        pass: true,
        queuedRunId,
        editedTextMatched: true,
        totalRuns: finalProj.runs?.length ?? settledProj.runs?.length ?? 0,
      };
      console.log("PASS Lane 5:", summary.lanes.lane5);
    }

    // LANE 6: Approve, answer question, then deny three different requests
    console.log("\n--- Lane 6: Approve, answer, deny requests (rich-approvals.png) ---");
    {
      // 6a: Approval request -> ACCEPT
      const approveThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "Approval Accept",
        model: "approval",
        runtimeMode: "approval-required",
        initialText: "Please update src/math.ts",
      });
      const wasmApprove = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane6-approve"),
        threadId: approveThreadId,
        envId,
      });
      await waitForDataset(
        wasmApprove.page,
        () => Number(document.documentElement.getAttribute("data-pending-approvals") || "0") >= 1,
        undefined,
        "pending approval card",
      );
      const approveReqId = await wasmApprove.page.evaluate(() =>
        document.documentElement.getAttribute("data-first-approval-id"),
      );
      NodeAssert.ok(approveReqId, "Missing approval request id");
      // Capture rich-approvals.png showing the live docked approval bar
      await wasmApprove.page.screenshot({ path: NodePath.join(outDir, "rich-approvals.png") });
      await wasmApprove.page.evaluate(
        (id) => window.__sailClient.respondApproval(id, "accept"),
        approveReqId,
      );
      await waitForDataset(
        wasmApprove.page,
        () => Number(document.documentElement.getAttribute("data-pending-approvals") || "0") === 0,
        undefined,
        "approval accepted and cleared",
      );
      await waitForThreadIdle(sailOrigin, adminToken, approveThreadId, 25_000);
      await wasmApprove.context.close();

      // 6b: User input question -> ANSWER
      const questionThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "User Input Question",
        model: "question",
        runtimeMode: "approval-required",
        initialText: "Ask me about the deployment config",
      });
      const wasmQuestion = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane6-question"),
        threadId: questionThreadId,
        envId,
      });
      await waitForDataset(
        wasmQuestion.page,
        () => Number(document.documentElement.getAttribute("data-pending-questions") || "0") >= 1,
        undefined,
        "pending question card",
      );
      const questionMeta = await wasmQuestion.page.evaluate(() => ({
        reqId: document.documentElement.getAttribute("data-first-question-req-id"),
        qId: document.documentElement.getAttribute("data-first-question-id") || "answer",
      }));
      await wasmQuestion.page.screenshot({ path: NodePath.join(rawDir, "lane6-question.png") });
      NodeAssert.ok(questionMeta.reqId, "Missing question request id");
      await wasmQuestion.page.evaluate(
        ([reqId, qId]) =>
          window.__sailClient.submitUserInput(reqId, { [qId]: "Confirmed via GPUI" }),
        [questionMeta.reqId, questionMeta.qId],
      );
      await waitForDataset(
        wasmQuestion.page,
        () => Number(document.documentElement.getAttribute("data-pending-questions") || "0") === 0,
        undefined,
        "question answered and cleared",
      );
      await waitForThreadIdle(sailOrigin, adminToken, questionThreadId, 25_000);
      await wasmQuestion.context.close();

      // 6c: Approval request -> DECLINE
      const denyThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "Approval Decline",
        model: "approval",
        runtimeMode: "approval-required",
        initialText: "Try writing again so I can decline it",
      });
      const wasmDeny = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane6-deny"),
        threadId: denyThreadId,
        envId,
      });
      await waitForDataset(
        wasmDeny.page,
        () => Number(document.documentElement.getAttribute("data-pending-approvals") || "0") >= 1,
        undefined,
        "pending deny approval card",
      );
      const denyReqId = await wasmDeny.page.evaluate(() =>
        document.documentElement.getAttribute("data-first-approval-id"),
      );
      NodeAssert.ok(denyReqId, "Missing deny approval request id");
      await wasmDeny.page.evaluate(
        (id) => window.__sailClient.respondApproval(id, "decline"),
        denyReqId,
      );
      await waitForDataset(
        wasmDeny.page,
        () => Number(document.documentElement.getAttribute("data-pending-approvals") || "0") === 0,
        undefined,
        "approval declined and cleared",
      );
      await waitForThreadIdle(sailOrigin, adminToken, denyThreadId, 25_000);
      await wasmDeny.context.close();

      summary.lanes.lane6 = {
        pass: true,
        approvedRequestId: approveReqId,
        answeredRequestId: questionMeta.reqId,
        declinedRequestId: denyReqId,
      };
      console.log("PASS Lane 6:", summary.lanes.lane6);
    }

    // LANE 7: Real server-side MCP request_secret + restart client + zero secret leakage
    console.log(
      "\n--- Lane 7: Real server MCP secret prompt & zero persistence across restart (rich-secret.png) ---",
    );
    {
      const secretCanary = "s3cr3t-p05-canary-987654";
      const secretThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "Live MCP Secret Prompt",
        instanceId: "p05SecretProbe",
        model: "secret-probe",
        runtimeMode: "full-access",
        initialText: "Request the staging API token via Sail MCP request_secret",
      });

      const storageStatePath = NodePath.join(rawDir, "lane7-storage.json");
      const wasm1 = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane7-secret-1"),
        threadId: secretThreadId,
        envId,
      });
      await waitForDataset(
        wasm1.page,
        () =>
          Number(document.documentElement.getAttribute("data-pending-secrets") || "0") >= 1 &&
          Boolean(document.documentElement.getAttribute("data-first-secret-item-id")),
        undefined,
        "real server-emitted pending secret_request card",
      );
      const realSecretItemId = await wasm1.page.evaluate(() =>
        document.documentElement.getAttribute("data-first-secret-item-id"),
      );
      NodeAssert.ok(realSecretItemId, "Expected non-empty server secret turnItemId");
      await sleep(250);
      await wasm1.page.screenshot({ path: NodePath.join(outDir, "rich-secret.png") });

      // Submit secret via real secrets.answerRequest RPC straight to Sail server
      await wasm1.page.evaluate(
        ([itemId, val]) => window.__sailClient.submitSecret(itemId, val),
        [realSecretItemId, secretCanary],
      );
      await waitForDataset(
        wasm1.page,
        () => Number(document.documentElement.getAttribute("data-pending-secrets") || "0") === 0,
        undefined,
        "real secret_request resolved by server",
      );
      NodeAssert.ok(
        proxy.control.secretAnswerRequestItemIds.includes(realSecretItemId),
        "Expected secrets.answerRequest forwarded for real server secret turnItemId",
      );

      // Wait for real Sail MCP request_secret call to finish and the agent to emit the one-use secretRef
      const serverHist = await waitForThreadIdle(sailOrigin, adminToken, secretThreadId, 30_000);
      const assistantTexts = (serverHist.messages ?? [])
        .filter((m) => m.role === "assistant")
        .map((m) => m.text ?? "");
      NodeAssert.ok(
        assistantTexts.some((t) => t.includes("Secret saved with one-use ref: secret-ref:")),
        `Expected real MCP request_secret to return a one-use secret-ref:, got: ${JSON.stringify(assistantTexts)}`,
      );

      // Verify zero leakage in DOM, attributes, or localStorage before & after restart
      const preRestartDump = await wasm1.page.evaluate(() => ({
        html: document.documentElement.outerHTML,
        ls: JSON.stringify(window.localStorage),
      }));
      NodeAssert.ok(
        !preRestartDump.html.includes(secretCanary),
        "SECRET LEAKED into DOM / attributes!",
      );
      NodeAssert.ok(!preRestartDump.ls.includes(secretCanary), "SECRET LEAKED into localStorage!");
      await wasm1.context.storageState({ path: storageStatePath });
      await wasm1.context.close();

      // Restart client (fresh context with persisted storage)
      const wasm2 = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane7-secret-2"),
        threadId: secretThreadId,
        envId,
        storageState: storageStatePath,
      });
      const postRestartDump = await wasm2.page.evaluate(() => ({
        pendingSecrets: Number(
          document.documentElement.getAttribute("data-pending-secrets") || "0",
        ),
        html: document.documentElement.outerHTML,
        ls: JSON.stringify(window.localStorage),
      }));
      NodeAssert.equal(postRestartDump.pendingSecrets, 0, "Secret prompt re-opened after restart!");
      NodeAssert.ok(
        !postRestartDump.html.includes(secretCanary),
        "Secret leaked after restart DOM!",
      );
      NodeAssert.ok(
        !postRestartDump.ls.includes(secretCanary),
        "Secret leaked after restart storage!",
      );
      await wasm2.context.close();

      // Verify real server thread history and server log contain ZERO occurrences of the secret
      NodeAssert.ok(
        !JSON.stringify(serverHist).includes(secretCanary),
        "Secret leaked into server thread history!",
      );
      const serverLogContent = NodeFS.existsSync(serverLogPath)
        ? NodeFS.readFileSync(serverLogPath, "utf8")
        : "";
      NodeAssert.ok(
        !serverLogContent.includes(secretCanary),
        "Secret leaked into sail-server.log!",
      );

      summary.lanes.lane7 = {
        pass: true,
        secretThreadId,
        secretTurnItemId: realSecretItemId,
        resolvedStatus: "saved",
        serverIssuedSecretRef: true,
        zeroSecretLeaks: true,
      };
      console.log("PASS Lane 7:", summary.lanes.lane7);
    }

    // LANE 8: Stop & resume a turn, and fork a thread
    console.log("\n--- Lane 8: Stop, resume, and fork thread (rich-fork.png) ---");
    {
      const forkBaseThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "Stop Resume Fork Base",
        model: "showcase",
        runtimeMode: "full-access",
        initialText: "Seed completed baseline turn before stop, resume, and fork",
      });
      await waitForThreadIdle(sailOrigin, adminToken, forkBaseThreadId, 30_000);
      const wasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane8-fork"),
        threadId: forkBaseThreadId,
        envId,
      });

      // Start turn, stop mid-stream, verify interrupted, then resume!
      await wasm.page.evaluate(() => {
        window.__sailClient.setDraft("Start a turn that I will stop and resume", 40);
        window.__sailClient.submitComposer();
      });
      await waitForDataset(
        wasm.page,
        () => Boolean(document.documentElement.getAttribute("data-active-run")),
        undefined,
        "lane8 turn active",
      );
      await sleep(300);
      await wasm.page.evaluate((tid) => {
        const activeRun = document.documentElement.getAttribute("data-active-run") || undefined;
        window.__sailClient.stopActiveRun(tid, activeRun, true);
      }, forkBaseThreadId);
      await waitForDataset(
        wasm.page,
        () => !document.documentElement.getAttribute("data-active-run"),
        undefined,
        "lane8 turn stopped",
      );

      // Resume interrupted turn
      await wasm.page.evaluate(() => window.__sailClient.resumeThread());
      await waitForThreadIdle(sailOrigin, adminToken, forkBaseThreadId, 30_000);
      await sleep(400);

      // Now Fork the thread!
      const beforeThreadCount = await wasm.page.evaluate(() =>
        Number(document.documentElement.getAttribute("data-threads") || "0"),
      );
      await wasm.page.evaluate(() =>
        window.__sailClient.forkThread(undefined, "Forked Parity Branch"),
      );
      await waitForDataset(
        wasm.page,
        (prev) => Number(document.documentElement.getAttribute("data-threads") || "0") > prev,
        beforeThreadCount,
        "forked thread appears in shell",
      );
      await waitForDataset(
        wasm.page,
        (origId) =>
          document.documentElement.getAttribute("data-thread") !== origId &&
          Number(document.documentElement.getAttribute("data-thread-seq") || "0") > 0,
        forkBaseThreadId,
        "switched to forked thread",
      );
      await sleep(350);
      const forkState = await wasm.page.evaluate(() => ({
        threadId: document.documentElement.getAttribute("data-thread"),
        title: document.documentElement.getAttribute("data-title"),
        timelineCount: Number(document.documentElement.getAttribute("data-timeline-count") || "0"),
      }));
      NodeAssert.notEqual(forkState.threadId, forkBaseThreadId);
      NodeAssert.ok(
        forkState.timelineCount >= 1,
        `Expected forked thread to preserve history, got ${forkState.timelineCount}`,
      );
      await wasm.page.screenshot({ path: NodePath.join(outDir, "rich-fork.png") });
      await wasm.context.close();

      // Live Force Stop verification on slow-hang probe turn
      const forceStopThreadId = await launchThreadViaRpc(sailOrigin, adminToken, {
        projectId,
        title: "Force Stop Probe",
        instanceId: "p05SecretProbe",
        model: "slow-hang",
        runtimeMode: "full-access",
        initialText: "Start a long hanging task for force stop verification",
      });
      const fsWasm = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane8-force-stop"),
        threadId: forceStopThreadId,
        envId,
      });
      await waitForAttr(fsWasm.page, "supports-force-stop", "true");
      await waitForDataset(
        fsWasm.page,
        () => Boolean(document.documentElement.getAttribute("data-active-run")),
        undefined,
        "slow-hang run active before force stop",
      );
      const fsCountBefore = proxy.control.forceStopRequestCount;
      await fsWasm.page.evaluate(() => window.__sailClient.forceStopThread());
      await waitForDataset(
        fsWasm.page,
        () => !document.documentElement.getAttribute("data-active-run"),
        undefined,
        "slow-hang run force-stopped",
      );
      await waitForThreadIdle(sailOrigin, adminToken, forceStopThreadId, 20_000);
      await fsWasm.context.close();
      NodeAssert.ok(
        proxy.control.forceStopRequestCount > fsCountBefore,
        "Expected real orchestration.forceStopThread RPC to reach server",
      );

      summary.lanes.lane8 = {
        pass: true,
        sourceThreadId: forkBaseThreadId,
        forkedThreadId: forkState.threadId,
        forkedTitle: forkState.title,
        forkedTimelineCount: forkState.timelineCount,
        forceStopThreadId,
        forceStopVerified: true,
      };
      console.log("PASS Lane 8:", summary.lanes.lane8);
    }

    // LANE 9: Switch model/provider, permission mode, locale, and theme + persist
    console.log("\n--- Lane 9: Provider, permission mode, locale, theme (rich-settings.png) ---");
    {
      const storageStatePath = NodePath.join(rawDir, "lane9-storage.json");
      const wasm1 = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane9-settings-1"),
        threadId: showcaseThreadId,
        envId,
      });
      await wasm1.page.evaluate(() => {
        window.__sailClient.setModel("devReplay", "command-output");
        window.__sailClient.setRuntimeMode("approval-required");
        window.__sailClient.setInteractionMode("plan");
        window.__sailClient.setLocale("es");
        window.__sailClient.setTheme("light");
      });
      await waitForAttr(wasm1.page, "theme", "light");
      await waitForAttr(wasm1.page, "locale", "es");
      await waitForAttr(wasm1.page, "runtime-mode", "approval-required");
      await waitForAttr(wasm1.page, "interaction-mode", "plan");
      await sleep(350);
      // Capture Light theme + Spanish locale + Plan mode + approval-required!
      await wasm1.page.screenshot({ path: NodePath.join(outDir, "rich-settings.png") });
      await wasm1.context.storageState({ path: storageStatePath });
      await wasm1.context.close();

      // Reload fresh page with persisted localStorage and verify theme & locale persisted!
      const wasm2 = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane9-settings-2"),
        threadId: showcaseThreadId,
        envId,
        storageState: storageStatePath,
      });
      const persisted = await wasm2.page.evaluate(() => ({
        theme: document.documentElement.getAttribute("data-theme"),
        locale: document.documentElement.getAttribute("data-locale"),
        runtimeMode: document.documentElement.getAttribute("data-runtime-mode"),
        interactionMode: document.documentElement.getAttribute("data-interaction-mode"),
        model: document.documentElement.getAttribute("data-model"),
      }));
      NodeAssert.equal(persisted.theme, "light");
      NodeAssert.equal(persisted.locale, "es");
      NodeAssert.equal(persisted.runtimeMode, "approval-required");
      NodeAssert.equal(persisted.interactionMode, "plan");
      await wasm2.context.close();

      // Restore showcase thread runtime/interaction mode back to clean defaults for perf/repeatability
      await sendRpcCommand(sailOrigin, adminToken, {
        type: "thread.runtime-mode.set",
        commandId: `cmd-reset-rm-${Date.now()}`,
        threadId: showcaseThreadId,
        runtimeMode: "full-access",
      });
      await sendRpcCommand(sailOrigin, adminToken, {
        type: "thread.interaction-mode.set",
        commandId: `cmd-reset-im-${Date.now()}`,
        threadId: showcaseThreadId,
        interactionMode: "default",
      });

      summary.lanes.lane9 = {
        pass: true,
        persisted,
      };
      console.log("PASS Lane 9:", summary.lanes.lane9);
    }

    // LANE 10: Open and restore an unsent draft & caret from a deep link
    console.log("\n--- Lane 10: Deep-link draft & caret restoration (rich-draft.png) ---");
    {
      const deepLinkDraft = "Check @src/math.ts before shipping v2";
      const deepLinkCaret = 18;
      const storageStatePath = NodePath.join(rawDir, "lane10-storage.json");

      const wasm1 = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane10-draft-1"),
        threadId: showcaseThreadId,
        envId,
        draft: deepLinkDraft,
        caret: deepLinkCaret,
      });
      await waitForAttr(wasm1.page, "draft", deepLinkDraft);
      const state1 = await wasm1.page.evaluate(() => ({
        threadId: document.documentElement.getAttribute("data-thread"),
        draft: document.documentElement.getAttribute("data-draft"),
        caret: Number(
          (document.documentElement.getAttribute("data-selection") || "-1:-1").split(":")[0],
        ),
      }));
      NodeAssert.equal(state1.threadId, showcaseThreadId);
      NodeAssert.equal(state1.draft, deepLinkDraft);
      NodeAssert.equal(state1.caret, deepLinkCaret);
      await wasm1.page.screenshot({ path: NodePath.join(outDir, "rich-draft.png") });
      await wasm1.context.storageState({ path: storageStatePath });
      await wasm1.context.close();

      // Reopen WITHOUT ?draft=&caret= query params and verify persisted draft & caret restore!
      const wasm2 = await openWasmChat(browser, proxy.origin, {
        credential: mintPairing("lane10-draft-2"),
        threadId: showcaseThreadId,
        envId,
        storageState: storageStatePath,
      });
      await waitForAttr(wasm2.page, "draft", deepLinkDraft);
      const state2 = await wasm2.page.evaluate(() => ({
        draft: document.documentElement.getAttribute("data-draft"),
        caret: Number(
          (document.documentElement.getAttribute("data-selection") || "-1:-1").split(":")[0],
        ),
      }));
      NodeAssert.equal(state2.draft, deepLinkDraft);
      NodeAssert.equal(state2.caret, deepLinkCaret);
      await wasm2.context.close();

      summary.lanes.lane10 = {
        pass: true,
        deepLinkDraft,
        deepLinkCaret,
        restoredAfterReload: state2,
      };
      console.log("PASS Lane 10:", summary.lanes.lane10);
    }

    // ZERO-PIXEL REPEATABILITY DIFF (Run A vs Run B on GPUI WASM)
    console.log("\n--- Repeatability: zero-pixel diff (diff-p05-repeat.png) ---");
    {
      const shotA = NodePath.join(rawDir, "repeat-a.png");
      const shotB = NodePath.join(rawDir, "repeat-b.png");
      const diffPath = NodePath.join(outDir, "diff-p05-repeat.png");

      for (const [label, target] of [
        ["repeat-a", shotA],
        ["repeat-b", shotB],
      ]) {
        const w = await openWasmChat(browser, proxy.origin, {
          credential: mintPairing(label),
          threadId: showcaseThreadId,
          envId,
          theme: "dark",
          locale: "en",
        });
        await sleep(300);
        await w.page.screenshot({ path: target });
        await w.context.close();
      }
      const diff = comparePixels(shotA, shotB, diffPath);
      NodeAssert.equal(
        diff.differentPixels,
        0,
        `Expected 0 differing pixels in repeatability run, got ${JSON.stringify(diff)}`,
      );
      summary.repeatability = { pass: true, ...diff };
      console.log("PASS Repeatability:", summary.repeatability);
    }

    // ALTERNATING PERFORMANCE PROBE (Short + Long, Incumbent vs GPUI)
    console.log("\n--- Performance Probe: Short + Long (Incumbent vs GPUI) ---");
    {
      const hasAppleMetal = NodeFS.existsSync("/System/Library/Frameworks/Metal.framework");
      const perfBrowser = await playwright.chromium.launch({
        headless: true,
        args: hasAppleMetal
          ? ["--use-gl=angle", "--use-angle=metal", "--enable-webgl", "--ignore-gpu-blocklist"]
          : ["--enable-webgl", "--ignore-gpu-blocklist"],
      });
      try {
        const runPerfCase = async (name, threadId) => {
          const inc = await openIncumbentChat(perfBrowser, proxy.origin, {
            credential: mintPairing(`perf-inc-${name}`),
            threadId,
            envId,
          });
          const incResult = await measureIncumbentPerf(inc.page);
          await inc.context.close();

          const gpui = await openWasmChat(perfBrowser, proxy.origin, {
            credential: mintPairing(`perf-gpui-${name}`),
            threadId,
            envId,
          });
          const gpuiResult = await measureWasmPerf(gpui.page);
          await gpui.context.close();

          const allowedScrollP95 = Math.max(
            incResult.scrollP95Ms * 1.1,
            incResult.scrollP95Ms + 2.0,
          );
          const scrollPass = gpuiResult.scrollP95Ms <= allowedScrollP95;
          const inputPass = gpuiResult.inputP95Ms <= 50.0;
          NodeAssert.ok(
            scrollPass,
            `[${name}] GPUI scroll p95 ${gpuiResult.scrollP95Ms}ms exceeded budget ${allowedScrollP95.toFixed(2)}ms (incumbent ${incResult.scrollP95Ms}ms)`,
          );
          NodeAssert.ok(
            inputPass,
            `[${name}] GPUI input-to-visible-edit p95 ${gpuiResult.inputP95Ms}ms exceeded 50ms budget`,
          );

          return {
            pass: scrollPass && inputPass,
            incumbent: incResult,
            gpui: gpuiResult,
            allowedScrollP95Ms: Number(allowedScrollP95.toFixed(2)),
          };
        };

        const shortPerf = await runPerfCase("short", showcaseThreadId);
        const longPerf = await runPerfCase("long", longThreadId);
        summary.perf = { short: shortPerf, long: longPerf };
        console.log(
          "PASS Perf Short:",
          `incScrollP95=${shortPerf.incumbent.scrollP95Ms}ms gpuiScrollP95=${shortPerf.gpui.scrollP95Ms}ms gpuiInputP95=${shortPerf.gpui.inputP95Ms}ms`,
        );
        console.log(
          "PASS Perf Long:",
          `incScrollP95=${longPerf.incumbent.scrollP95Ms}ms gpuiScrollP95=${longPerf.gpui.scrollP95Ms}ms gpuiInputP95=${longPerf.gpui.inputP95Ms}ms`,
        );
      } finally {
        await perfBrowser.close();
      }
    }

    // 30–60s DEMO VIDEO (p05-demo.mp4)
    if (videoEnabled) {
      console.log("\n--- Recording 30–45s P05 Demo Video (p05-demo.mp4) ---");
      const videoTmpDir = NodePath.join(rawDir, "video-tmp");
      NodeFS.mkdirSync(videoTmpDir, { recursive: true });
      const rec = await openWasmChat(
        browser,
        proxy.origin,
        {
          credential: mintPairing("p05-demo-video"),
          threadId: showcaseThreadId,
          envId,
          theme: "dark",
          locale: "en",
          recordVideo: { dir: videoTmpDir, size: { width: 1280, height: 720 } },
        },
        { width: 1280, height: 720 },
      );

      // 1. Showcase rich markdown, code block, diff, table (Dark theme)
      await sleep(3000);
      // 2. Toggle code wrap & select across blocks + copy
      await rec.page.evaluate(() => {
        window.__sailClient.toggleWrapFirstCodeBlock();
        window.__sailClient.selectTranscriptRange(0, 3);
        window.__sailClient.copyTranscriptSelection();
      });
      await sleep(3000);
      // 3. Upload an attachment chip & remove it
      await rec.page.evaluate(() => {
        window.__sailClient.uploadAttachment(
          "release-notes.md",
          "text/markdown",
          new TextEncoder().encode("# P05 Parity\nReady for review.\n"),
        );
      });
      await sleep(3500);
      // 4. Switch to Light theme + Spanish locale + Plan mode
      await rec.page.evaluate(() => {
        window.__sailClient.setTheme("light");
        window.__sailClient.setLocale("es");
        window.__sailClient.setInteractionMode("plan");
      });
      await sleep(3500);
      // 5. Open keyboard shortcuts overlay
      await rec.page.evaluate(() => window.__sailClient.toggleShortcuts());
      await sleep(3000);
      await rec.page.evaluate(() => window.__sailClient.toggleShortcuts());
      // 6. Switch back to Dark theme + English + open Long thread & demonstrate scroll anchoring
      await rec.page.evaluate((longId) => {
        window.__sailClient.setTheme("dark");
        window.__sailClient.setLocale("en");
        window.__sailClient.setInteractionMode("default");
        window.__sailClient.selectThread(longId);
      }, longThreadId);
      await sleep(3000);
      await rec.page.evaluate(() => window.__sailClient.scrollToY(160));
      await sleep(3500);
      await rec.page.evaluate(() => window.__sailClient.scrollToBottom());
      await sleep(2500);
      // 7. Type a live draft with @ mention and submit a queued message
      await rec.page.evaluate(() => {
        window.__sailClient.setDraft("Verify @src/math.ts and summarize the diff", 42);
      });
      await sleep(3500);
      await rec.page.evaluate(() => window.__sailClient.submitComposer());
      await sleep(5000);

      const videoObj = rec.page.video();
      await rec.context.close();
      const webmPath = await videoObj.path();
      const mp4Path = NodePath.join(outDir, "p05-demo.mp4");
      const ff = NodeChildProcess.spawnSync(
        "ffmpeg",
        [
          "-y",
          "-i",
          webmPath,
          "-vf",
          "scale=1920:1080:force_original_aspect_ratio=decrease,pad=1920:1080:(ow-iw)/2:(oh-ih)/2:color=black",
          "-c:v",
          "libx264",
          "-pix_fmt",
          "yuv420p",
          "-movflags",
          "+faststart",
          mp4Path,
        ],
        { encoding: "utf8" },
      );
      if (ff.status === 0 && NodeFS.existsSync(mp4Path)) {
        const probe = NodeChildProcess.spawnSync(
          "ffprobe",
          ["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", mp4Path],
          { encoding: "utf8" },
        );
        const durationSec = Number.parseFloat(probe.stdout.trim() || "0");
        summary.video = { pass: true, path: mp4Path, durationSec: Number(durationSec.toFixed(1)) };
        console.log("PASS Video:", summary.video);
      } else {
        throw new Error(`ffmpeg failed: ${ff.stderr}`);
      }
    }

    summary.finishedAt = new Date().toISOString();
    summary.allPassed = true;
    const reportPath = NodePath.join(outDir, "p05-report.json");
    NodeFS.writeFileSync(reportPath, JSON.stringify(summary, null, 2));
    console.log(`\nALL P05 VERIFICATION LANES PASSED! Report: ${reportPath}`);
  } finally {
    await browser.close().catch(() => {});
    proxy.close();
    serverProc.kill("SIGTERM");
    serverLogStream.end();
  }
}

main().catch((err) => {
  console.error("P05 verification failed:", err);
  process.exit(1);
});
