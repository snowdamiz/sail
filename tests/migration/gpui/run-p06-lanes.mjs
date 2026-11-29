#!/usr/bin/env node
// P06 10-lane live verification, zero-pixel repeatability, alternating Direct HTTPS &
// Test Relay performance probe (with strict 1-WS-per-environment assertion),
// and 30–60s demo video capture for Sail's GPUI projects/settings/environments milestone.
import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeHttp from "node:http";
import * as NodeHttps from "node:https";
import * as NodeModule from "node:module";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";
import {
  auditRustThemeTokens,
  compareSurfaceStyleParity,
  extractElectronStyleSpec,
  formatStyleParityReport,
} from "./style-parity.mjs";

const __dirname = NodePath.dirname(NodeURL.fileURLToPath(import.meta.url));
const repoRoot = NodePath.resolve(__dirname, "../../..");
const serverBin = NodePath.join(repoRoot, "apps/server/dist/bin.mjs");
const gpuiPreviewDir = NodePath.join(repoRoot, "native/sail-client/target/preview");
const replayAgentPath = NodePath.join(repoRoot, "apps/server/scripts/dev-replay-agent.ts");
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

function generateSelfSignedCert(dir) {
  const keyPath = NodePath.join(dir, "localhost.key");
  const certPath = NodePath.join(dir, "localhost.crt");
  NodeChildProcess.execFileSync(
    "openssl",
    [
      "req",
      "-x509",
      "-newkey",
      "rsa:2048",
      "-keyout",
      keyPath,
      "-out",
      certPath,
      "-days",
      "1",
      "-nodes",
      "-subj",
      "/CN=127.0.0.1",
      "-addext",
      "subjectAltName=IP:127.0.0.1,DNS:localhost",
    ],
    { stdio: "pipe" },
  );
  return {
    key: NodeFS.readFileSync(keyPath),
    cert: NodeFS.readFileSync(certPath),
  };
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

function makeSideBySide(leftPath, rightPath, outPath, title) {
  const pyCode = `
import sys
from PIL import Image, ImageDraw
left_path, right_path, out_path, title = sys.argv[1:5]
a = Image.open(left_path).convert("RGB")
b = Image.open(right_path).convert("RGB")
header_h = 40
gap = 12
w = a.width + gap + b.width
h = header_h + max(a.height, b.height)
canvas = Image.new("RGB", (w, h), (18, 18, 22))
draw = ImageDraw.Draw(canvas)
draw.rectangle([0, 0, w, header_h], fill=(24, 24, 28))
draw.text((16, 12), f"Electron / React Incumbent  —  {title}", fill=(225, 225, 232))
draw.text((a.width + gap + 16, 12), f"Rust / GPUI Candidate  —  {title}", fill=(120, 210, 255))
canvas.paste(a, (0, header_h))
canvas.paste(b, (a.width + gap, header_h))
canvas.save(out_path)
`;
  const res = NodeChildProcess.spawnSync(
    pythonBin,
    ["-c", pyCode, leftPath, rightPath, outPath, title],
    { encoding: "utf8" },
  );
  if (res.status !== 0) {
    throw new Error(`makeSideBySide failed (${res.status}): ${res.stderr}`);
  }
}

/**
 * Starts an HTTPS (or HTTP) passthrough proxy serving `/gpui/*` alongside Sail,
 * tracking WebSocket connections per environment, discovery/revocation HTTP requests,
 * and optionally handling the Boat fixture RPC stream on the SAME single WebSocket.
 */
function startProxy({
  upstreamPort,
  tls = null,
  relayDelayMs = 0,
  allowCors = true,
  boatFixture = null,
}) {
  const control = {
    wsUpgradeCount: 0,
    activeWsCount: 0,
    maxConcurrentWs: 0,
    wellKnownHits: 0,
    revokeHits: 0,
    updateSettingsCount: 0,
    upsertKeybindingCount: 0,
    vcsCreateWorktreeCount: 0,
    vcsRemoveWorktreeCount: 0,
    boatsSubscribeCount: 0,
    boatsInvokeCommands: [],
    resetCounters() {
      this.wsUpgradeCount = 0;
      this.maxConcurrentWs = this.activeWsCount;
    },
  };

  function applyCorsHeaders(req, headers) {
    if (!allowCors) return headers;
    const origin = req.headers.origin;
    if (origin) {
      return {
        ...headers,
        "access-control-allow-origin": origin,
        "access-control-allow-credentials": "true",
        "access-control-allow-methods": "GET,POST,PUT,DELETE,OPTIONS",
        "access-control-allow-headers":
          "authorization,content-type,x-t3-orchestration-protocol,x-sail-relay",
        vary: "Origin",
      };
    }
    return headers;
  }

  function handleHttp(req, res) {
    const scheme = tls ? "https" : "http";
    const url = new URL(req.url, `${scheme}://127.0.0.1`);

    if (req.method === "OPTIONS" && allowCors) {
      res.writeHead(204, applyCorsHeaders(req, {}));
      res.end();
      return;
    }

    if (url.pathname === "/gpui" || url.pathname === "/gpui/") {
      const filePath = NodePath.join(gpuiPreviewDir, "index.html");
      res.writeHead(
        200,
        applyCorsHeaders(req, {
          "Content-Type": MIME_TYPES[".html"],
          "Cache-Control": "no-store",
        }),
      );
      NodeFS.createReadStream(filePath).pipe(res);
      return;
    }

    if (url.pathname.startsWith("/gpui/")) {
      const rel = url.pathname.slice("/gpui/".length);
      const filePath = NodePath.join(gpuiPreviewDir, rel);
      if (NodeFS.existsSync(filePath) && NodeFS.statSync(filePath).isFile()) {
        const ext = NodePath.extname(filePath);
        res.writeHead(
          200,
          applyCorsHeaders(req, {
            "Content-Type": MIME_TYPES[ext] ?? "application/octet-stream",
            "Cache-Control": "no-store",
          }),
        );
        NodeFS.createReadStream(filePath).pipe(res);
        return;
      }
      // SPA subroutes like /gpui/settings/appearance or /gpui/boats serve index.html
      if (!rel.includes(".")) {
        const indexPath = NodePath.join(gpuiPreviewDir, "index.html");
        res.writeHead(
          200,
          applyCorsHeaders(req, {
            "Content-Type": MIME_TYPES[".html"],
            "Cache-Control": "no-store",
          }),
        );
        NodeFS.createReadStream(indexPath).pipe(res);
        return;
      }
      res.writeHead(404);
      res.end("Not found");
      return;
    }

    if (url.pathname === "/.well-known/t3/environment") {
      control.wellKnownHits += 1;
    }
    if (url.pathname === "/api/auth/clients/revoke" && req.method === "POST") {
      control.revokeHits += 1;
    }

    const forward = (bufferedBody) => {
      const upstreamHeaders = { ...req.headers };
      // Ensure upstream Sail server sees loopback Host/Origin for browser sessions over HTTPS proxy
      upstreamHeaders.host = `127.0.0.1:${upstreamPort}`;
      if (upstreamHeaders.origin) {
        upstreamHeaders.origin = `http://127.0.0.1:${upstreamPort}`;
      }
      const upstream = NodeHttp.request(
        {
          hostname: "127.0.0.1",
          port: upstreamPort,
          path: req.url,
          method: req.method,
          headers: upstreamHeaders,
        },
        (incoming) => {
          const respHeaders = applyCorsHeaders(req, { ...incoming.headers });
          // Strip Secure attribute only if non-TLS; over HTTPS keep cookies valid
          if (respHeaders["set-cookie"] && Array.isArray(respHeaders["set-cookie"])) {
            respHeaders["set-cookie"] = respHeaders["set-cookie"].map((c) =>
              tls ? c : c.replace(/;\s*Secure/gi, ""),
            );
          }
          res.writeHead(incoming.statusCode, respHeaders);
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
      if (bufferedBody !== null) {
        if (bufferedBody.length > 0) upstream.write(bufferedBody);
        upstream.end();
      } else {
        req.pipe(upstream);
      }
    };

    if (
      relayDelayMs > 0 &&
      (url.pathname.startsWith("/api/") || url.pathname.startsWith("/.well-known/"))
    ) {
      const reqChunks = [];
      let ended = false;
      const done = () => {
        if (ended) return;
        ended = true;
        const body = Buffer.concat(reqChunks);
        setTimeout(() => forward(body), relayDelayMs);
      };
      req.on("data", (c) => reqChunks.push(c));
      req.on("end", done);
      if (req.readableEnded) done();
    } else {
      forward(null);
    }
  }

  const server = tls
    ? NodeHttps.createServer({ key: tls.key, cert: tls.cert }, handleHttp)
    : NodeHttp.createServer(handleHttp);
  const wss = new WebSocketServer({ noServer: true });

  server.on("upgrade", (req, socket, head) => {
    const scheme = tls ? "https" : "http";
    const url = new URL(req.url, `${scheme}://127.0.0.1`);
    if (url.pathname !== "/ws") {
      socket.destroy();
      return;
    }

    control.wsUpgradeCount += 1;
    control.activeWsCount += 1;
    if (control.activeWsCount > control.maxConcurrentWs) {
      control.maxConcurrentWs = control.activeWsCount;
    }
    let closedCounted = false;
    const markClosed = () => {
      if (!closedCounted) {
        closedCounted = true;
        control.activeWsCount = Math.max(0, control.activeWsCount - 1);
      }
    };

    const forwardHeaders = {};
    for (const name of ["cookie", "authorization", "user-agent", "x-t3-orchestration-protocol"]) {
      if (typeof req.headers[name] === "string") {
        forwardHeaders[name] = req.headers[name];
      }
    }
    forwardHeaders.host = `127.0.0.1:${upstreamPort}`;
    forwardHeaders.origin = `http://127.0.0.1:${upstreamPort}`;

    const connectUpstream = () => {
      const upstream = new WebSocket(`ws://127.0.0.1:${upstreamPort}${req.url}`, {
        headers: forwardHeaders,
      });

      upstream.on("error", () => {
        markClosed();
        socket.destroy();
      });
      socket.on("error", () => {
        markClosed();
        upstream.terminate();
      });
      socket.on("close", () => {
        markClosed();
        upstream.terminate();
      });

      upstream.once("open", () => {
        wss.handleUpgrade(req, socket, head, (client) => {
          let activeBoatStreamReqId = null;
          const sendBoatChunk = (values) => {
            if (!activeBoatStreamReqId || client.readyState !== WebSocket.OPEN) return;
            client.send(
              JSON.stringify({
                _tag: "Chunk",
                requestId: activeBoatStreamReqId,
                values,
              }),
            );
          };

          client.on("close", () => {
            markClosed();
            upstream.terminate();
          });
          client.on("error", () => {
            markClosed();
            upstream.terminate();
          });
          upstream.on("close", () => {
            markClosed();
            client.terminate();
          });

          client.on("message", (data, binary) => {
            const rawStr = typeof data === "string" ? data : data.toString("utf8");
            const trimmedStart = rawStr.trimStart();
            if (trimmedStart.startsWith("{") || trimmedStart.startsWith("[")) {
              try {
                const raw = rawStr;
                const frames = [];
                for (const part of raw.split("\n")) {
                  const t = part.trim();
                  if (!t) continue;
                  const parsed = JSON.parse(t);
                  if (Array.isArray(parsed)) frames.push(...parsed);
                  else frames.push(parsed);
                }

                const passthroughFrames = [];
                for (const frame of frames) {
                  if (frame?._tag === "Request") {
                    if (frame.tag === "server.updateSettings") {
                      control.updateSettingsCount += 1;
                    } else if (frame.tag === "server.upsertKeybinding") {
                      control.upsertKeybindingCount += 1;
                    } else if (frame.tag === "vcs.createWorktree") {
                      control.vcsCreateWorktreeCount += 1;
                    } else if (frame.tag === "vcs.removeWorktree") {
                      control.vcsRemoveWorktreeCount += 1;
                    } else if (frame.tag === "subscribeBoats") {
                      control.boatsSubscribeCount += 1;
                      if (boatFixture && boatFixture.enabled) {
                        activeBoatStreamReqId = frame.id;
                        sendBoatChunk([
                          { _tag: "status", status: { phase: "ready", error: null } },
                          { _tag: "state", state: boatFixture.uiState() },
                        ]);
                        continue;
                      }
                    } else if (frame.tag === "boats.invoke") {
                      const cmd = frame?.payload?.command ?? "";
                      control.boatsInvokeCommands.push({
                        command: cmd,
                        args: frame?.payload?.args ?? null,
                      });
                      if (boatFixture && boatFixture.enabled) {
                        const machineId =
                          frame?.payload?.args?.machineId ?? frame?.payload?.args?.id;
                        const machine = boatFixture.machines.find((m) => m.id === machineId);
                        if (machine && (cmd === "start" || cmd === "wake_machine")) {
                          machine.status = "waking";
                          machine.state = "waking";
                          machine.detail = "Waking";
                          sendBoatChunk([{ _tag: "state", state: boatFixture.uiState() }]);
                          setTimeout(() => {
                            machine.status = "running";
                            machine.state = "idle";
                            machine.detail = "Idle";
                            sendBoatChunk([{ _tag: "state", state: boatFixture.uiState() }]);
                          }, 180);
                        } else if (machine && (cmd === "stop" || cmd === "sleep_machine")) {
                          machine.status = "sleeping";
                          machine.state = "asleep";
                          machine.detail = "Asleep";
                          sendBoatChunk([{ _tag: "state", state: boatFixture.uiState() }]);
                        }
                        if (client.readyState === WebSocket.OPEN) {
                          client.send(
                            JSON.stringify({
                              _tag: "Exit",
                              requestId: String(frame.id),
                              exit: {
                                _tag: "Success",
                                value: { ok: true, command: cmd, machineId },
                              },
                            }),
                          );
                        }
                        continue;
                      }
                    }
                  } else if (
                    frame?._tag === "Interrupt" &&
                    activeBoatStreamReqId &&
                    String(frame.requestId) === String(activeBoatStreamReqId)
                  ) {
                    activeBoatStreamReqId = null;
                    continue;
                  }
                  passthroughFrames.push(frame);
                }

                if (passthroughFrames.length === 0) {
                  return;
                }
                if (passthroughFrames.length !== frames.length) {
                  if (upstream.readyState === WebSocket.OPEN) {
                    for (const pf of passthroughFrames) {
                      upstream.send(JSON.stringify(pf), { binary });
                    }
                  }
                  return;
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
    };

    if (relayDelayMs > 0) {
      setTimeout(connectUpstream, relayDelayMs);
    } else {
      connectUpstream();
    }
  });

  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const port = server.address().port;
      const scheme = tls ? "https" : "http";
      resolve({
        port,
        origin: `${scheme}://127.0.0.1:${port}`,
        control,
        close() {
          wss.close();
          server.close();
        },
      });
    });
  });
}

async function startIsolatedSailServer({ workDir, name, outDir }) {
  const stateDir = NodePath.join(workDir, `state-${name}`);
  const homeDir = NodePath.join(workDir, `home-${name}`);
  NodeFS.mkdirSync(NodePath.join(stateDir, "userdata"), { recursive: true });
  NodeFS.mkdirSync(homeDir, { recursive: true });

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

  const sailEnv = {
    HOME: homeDir,
    SAIL_HOME: stateDir,
    T3CODE_HOME: stateDir,
    SAIL_STARTUP_PAIRING: "off",
  };

  const port = await new Promise((resolve) => {
    const s = NodeHttp.createServer();
    s.listen(0, "127.0.0.1", () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });

  const proc = NodeChildProcess.spawn(
    process.execPath,
    [
      serverBin,
      "serve",
      "--mode",
      "web",
      "--host",
      "127.0.0.1",
      "--port",
      String(port),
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

  const logPath = NodePath.join(outDir, `sail-server-${name}.log`);
  const logStream = NodeFS.createWriteStream(logPath);
  proc.stdout.pipe(logStream);
  proc.stderr.pipe(logStream);

  const origin = `http://127.0.0.1:${port}`;
  const deadline = Date.now() + 25_000;
  let ready = false;
  while (Date.now() < deadline) {
    try {
      const r = await fetch(`${origin}/api/auth/session`);
      if (r.status === 200 || r.status === 401) {
        ready = true;
        break;
      }
    } catch {}
    await sleep(150);
  }
  NodeAssert.ok(ready, `Sail server (${name}) failed to start on ${origin}`);

  const cliBase = ["--base-dir", stateDir];
  const mintPairing = (label) => {
    const created = runCli(
      ["auth", "pairing", "create", ...cliBase, "--label", label, "--ttl", "30m", "--json"],
      sailEnv,
      { json: true },
    );
    const cred = created.credential ?? created.token ?? created.secret;
    NodeAssert.ok(typeof cred === "string" && cred.length > 0);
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

  // Discover real environmentId from /.well-known/t3/environment
  const descRes = await fetch(`${origin}/.well-known/t3/environment`);
  NodeAssert.equal(descRes.status, 200, `/.well-known/t3/environment failed on ${name}`);
  const descJson = await descRes.json();
  const envId = descJson.environmentId ?? descJson.environment?.environmentId;
  NodeAssert.ok(envId, `Missing environmentId in discovery doc: ${JSON.stringify(descJson)}`);

  return {
    name,
    port,
    origin,
    stateDir,
    sailEnv,
    cliBase,
    envId,
    proc,
    logStream,
    mintPairing,
    mintBearer,
    stop() {
      proc.kill("SIGTERM");
      logStream.end();
    },
  };
}

function seedGitRepo(dir, name) {
  NodeFS.mkdirSync(NodePath.join(dir, "src"), { recursive: true });
  NodeFS.writeFileSync(
    NodePath.join(dir, "package.json"),
    JSON.stringify({ name, scripts: { test: "echo ok" } }, null, 2),
  );
  NodeFS.writeFileSync(
    NodePath.join(dir, "src/index.ts"),
    `export const project = ${JSON.stringify(name)};\nexport function greet(who: string) { return \`Hello \${who}\`; }\n`,
  );
  NodeChildProcess.execFileSync("git", ["init", "--quiet", "--initial-branch=main", dir]);
  NodeChildProcess.execFileSync("git", ["-C", dir, "add", "."]);
  NodeChildProcess.execFileSync("git", [
    "-C",
    dir,
    "-c",
    "user.name=Fixture",
    "-c",
    "user.email=fixture@example.invalid",
    "-c",
    "commit.gpgsign=false",
    "commit",
    "--quiet",
    "-m",
    `Seed ${name}`,
  ]);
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
  {
    credential,
    token,
    threadId,
    envId,
    theme,
    locale,
    deepLink,
    storageState,
    recordVideo,
    waitLive = true,
  },
  viewport = { width: 1200, height: 780 },
) {
  const ctxOpts = { viewport, ignoreHTTPSErrors: true };
  if (storageState) ctxOpts.storageState = storageState;
  if (recordVideo) ctxOpts.recordVideo = recordVideo;
  const context = await browser.newContext(ctxOpts);
  const page = await context.newPage();
  const params = new URLSearchParams({ mode: "chat" });
  if (credential) params.set("credential", credential);
  if (token) params.set("token", token);
  if (threadId) params.set("thread", threadId);
  if (envId) params.set("environment", envId);
  if (theme) params.set("theme", theme);
  if (locale) params.set("locale", locale);
  if (deepLink) params.set("deepLink", deepLink);

  await page.goto(`${origin}/gpui/index.html?${params.toString()}`, {
    waitUntil: "domcontentloaded",
  });
  await waitForAttr(page, "status", "ready");
  if (waitLive) {
    await waitForAttr(page, "connection", "live");
    await waitForDataset(
      page,
      () => Number(document.documentElement.getAttribute("data-projects") || "0") >= 1,
      undefined,
      "WASM shell projects loaded",
    );
    await sleep(250);
  }
  return { context, page };
}

async function openIncumbentChat(
  browser,
  origin,
  { credential, threadId, envId },
  viewport = { width: 1200, height: 780 },
) {
  const context = await browser.newContext({
    viewport,
    colorScheme: "dark",
    ignoreHTTPSErrors: true,
  });
  const page = await context.newPage();
  await page.goto(`${origin}/.well-known/t3/environment`, { waitUntil: "domcontentloaded" });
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
  await sleep(500);
  return { context, page };
}

async function main() {
  const positionalArgs = process.argv.slice(2).filter((arg) => !arg.startsWith("--"));
  const outDir = positionalArgs[0] || `/tmp/sail-p06-evidence-${Date.now()}`;
  const videoEnabled = !process.argv.includes("--no-video");
  const styleOnly = process.argv.includes("--style-only");
  const styleReportOnly = process.argv.includes("--style-report-only");
  NodeFS.mkdirSync(outDir, { recursive: true });
  const rawDir = NodePath.join(outDir, "raw");
  NodeFS.mkdirSync(rawDir, { recursive: true });

  const workDir = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "sail-p06-work-"));
  const tlsDir = NodePath.join(workDir, "tls");
  NodeFS.mkdirSync(tlsDir, { recursive: true });
  const tls = generateSelfSignedCert(tlsDir);

  const projectAlphaDir = NodePath.join(workDir, "sail-alpha");
  const projectBetaDir = NodePath.join(workDir, "sail-beta");
  const projectHost2Dir = NodePath.join(workDir, "sail-host2");
  seedGitRepo(projectAlphaDir, "sail-alpha");
  seedGitRepo(projectBetaDir, "sail-beta");
  seedGitRepo(projectHost2Dir, "sail-host2");

  console.log("Starting isolated Sail servers (Primary + Secondary Direct Host)...");
  const primary = await startIsolatedSailServer({ workDir, name: "primary", outDir });
  const secondary = await startIsolatedSailServer({ workDir, name: "secondary", outDir });
  console.log(`Primary envId=${primary.envId}, Secondary envId=${secondary.envId}`);

  // Seed 2 projects & threads on Primary, plus 1 Boat-forwarded thread
  runCli(
    ["project", "add", ...primary.cliBase, "--title", "Sail Alpha", projectAlphaDir],
    primary.sailEnv,
  );
  runCli(
    ["project", "add", ...primary.cliBase, "--title", "Sail Beta", projectBetaDir],
    primary.sailEnv,
  );
  runCli(
    ["project", "add", ...secondary.cliBase, "--title", "Host Two Repo", projectHost2Dir],
    secondary.sailEnv,
  );

  const alphaStart = runCli(
    [
      "thread",
      "start",
      ...primary.cliBase,
      "--provider",
      "devReplay",
      "--model",
      "showcase",
      "--title",
      "Alpha Architecture Review",
      "--wait",
      "--json",
      projectAlphaDir,
      "Inspect the Alpha project layout and summarize findings",
    ],
    primary.sailEnv,
    { json: true },
  );
  const alphaThreadId = alphaStart.threadId ?? alphaStart.id;

  const betaStart = runCli(
    [
      "thread",
      "start",
      ...primary.cliBase,
      "--provider",
      "devReplay",
      "--model",
      "showcase",
      "--title",
      "Beta Release Checklist",
      "--wait",
      "--json",
      projectBetaDir,
      "Prepare the Beta release checklist",
    ],
    primary.sailEnv,
    { json: true },
  );
  const betaThreadId = betaStart.threadId ?? betaStart.id;

  const boatStart = runCli(
    [
      "thread",
      "start",
      ...primary.cliBase,
      "--provider",
      "devReplay",
      "--model",
      "showcase",
      "--title",
      "Boat Production Sync",
      "--wait",
      "--json",
      projectAlphaDir,
      "Verify Boat machine health and remote workspace status",
    ],
    primary.sailEnv,
    { json: true },
  );
  const boatThreadId = boatStart.threadId ?? boatStart.id;

  const host2Start = runCli(
    [
      "thread",
      "start",
      ...secondary.cliBase,
      "--provider",
      "devReplay",
      "--model",
      "showcase",
      "--title",
      "Tailscale Host Two Session",
      "--wait",
      "--json",
      projectHost2Dir,
      "Confirm Tailscale direct host identity",
    ],
    secondary.sailEnv,
    { json: true },
  );
  const host2ThreadId = host2Start.threadId ?? host2Start.id;

  const boatFixture = {
    enabled: true,
    machines: [
      {
        id: "boat-p06-prod",
        name: "Sail Boat Prod (iad)",
        status: "sleeping",
        state: "asleep",
        size: "small",
        detail: "Asleep",
        countdown: null,
        paired: true,
        signedOut: [],
        projects: [{ id: "proj-alpha", title: "Sail Alpha", repoKey: null, status: null }],
        keepAwakeUntil: null,
        keepAwakeForever: false,
        waiting: false,
        provider: "fly",
        region: "iad",
        environmentId: primary.envId,
        latestThreadId: boatThreadId,
        url: "https://boat-p06-prod.fly.dev",
        keepAwake: false,
      },
    ],
    uiState() {
      return {
        setup: "ready",
        setupBusy: false,
        account: { identifier: "owner@sail.dev", plan: "pro" },
        machines: this.machines,
        costs: { today: 0.12, month: 1.44, startsToday: 1, startsLimit: 50 },
        settings: { startAtLogin: false },
        sizes: [{ id: "small", spec: "2 vCPU · 4 GB", hourly: 0.08 }],
        mcp: { claudeCode: null, codex: null },
      };
    },
  };

  // Start Direct HTTPS proxy (Primary), Test Relay HTTPS proxy (Primary + 18ms relay hop),
  // and Secondary Direct HTTPS proxy (Host 2)
  const directProxy = await startProxy({
    upstreamPort: primary.port,
    tls,
    relayDelayMs: 0,
    boatFixture,
  });
  const relayProxy = await startProxy({
    upstreamPort: primary.port,
    tls,
    relayDelayMs: 18,
    boatFixture,
  });
  const host2Proxy = await startProxy({
    upstreamPort: secondary.port,
    tls,
    relayDelayMs: 0,
  });

  console.log(`Direct HTTPS proxy:    ${directProxy.origin}`);
  console.log(`Test Relay HTTPS proxy: ${relayProxy.origin}`);
  console.log(`Host 2 Direct HTTPS:   ${host2Proxy.origin}`);

  const playwright = loadPlaywright();
  const hasAppleMetal = NodeFS.existsSync("/System/Library/Frameworks/Metal.framework");
  const browser = await playwright.chromium.launch({
    headless: true,
    args: hasAppleMetal
      ? ["--use-gl=angle", "--use-angle=metal", "--enable-webgl", "--ignore-gpu-blocklist"]
      : ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"],
  });

  const summary = {
    startedAt: new Date().toISOString(),
    primaryEnvId: primary.envId,
    secondaryEnvId: secondary.envId,
    directOrigin: directProxy.origin,
    relayOrigin: relayProxy.origin,
    host2Origin: host2Proxy.origin,
    lanes: {},
    repeatability: {},
    perf: {},
  };

  try {
    if (!styleOnly) {
      console.log("\n--- Lane 1: Project & thread open parity (project-open.png) ---");
      {
        const inc = await openIncumbentChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane1-inc"),
          threadId: alphaThreadId,
          envId: primary.envId,
        });
        await inc.page.screenshot({ path: NodePath.join(rawDir, "lane1-incumbent.png") });
        await inc.context.close();

        directProxy.control.resetCounters();
        const wasm = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane1-wasm"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        const ds = await wasm.page.evaluate(() => ({ ...document.documentElement.dataset }));
        NodeAssert.ok(
          Number(ds.projects) >= 2,
          `Expected >= 2 projects in GPUI shell, got ${ds.projects}`,
        );
        NodeAssert.equal(ds.thread, alphaThreadId);
        NodeAssert.equal(
          directProxy.control.wsUpgradeCount,
          1,
          `Expected strictly 1 WebSocket connection, got ${directProxy.control.wsUpgradeCount}`,
        );
        await wasm.page.screenshot({ path: NodePath.join(outDir, "project-open.png") });

        // Exercise thread navigation + back/forward history
        await wasm.page.evaluate((tid) => window.__sailClient.selectThread(tid), betaThreadId);
        await waitForAttr(wasm.page, "thread", betaThreadId);
        await wasm.page.evaluate(() => window.__sailClient.navigateBack());
        await waitForAttr(wasm.page, "thread", alphaThreadId);
        await wasm.page.evaluate(() => window.__sailClient.navigateForward());
        await waitForAttr(wasm.page, "thread", betaThreadId);
        NodeAssert.equal(
          directProxy.control.wsUpgradeCount,
          1,
          "Thread & history navigation must reuse the single WebSocket",
        );
        await wasm.context.close();

        summary.lanes.lane1 = {
          pass: true,
          projects: Number(ds.projects),
          threads: Number(ds.threads),
          wsConnections: 1,
          backForwardVerified: true,
        };
        console.log("PASS Lane 1:", summary.lanes.lane1);
      }

      console.log("\n--- Lane 2: Command Palette search & open project (project-palette.png) ---");
      {
        directProxy.control.resetCounters();
        const wasm = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane2-palette"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        await wasm.page.evaluate(() => {
          window.__sailClient.openCommandPalette();
          window.__sailClient.setPaletteQuery("Sail Beta");
        });
        await waitForAttr(wasm.page, "modal", "command-palette");
        await waitForDataset(
          wasm.page,
          () => Number(document.documentElement.getAttribute("data-palette-count") || "0") >= 1,
          undefined,
          "command palette matches for Sail Beta",
        );
        await sleep(250);
        const paletteBeforeExec = await wasm.page.evaluate(() => ({
          query: document.documentElement.getAttribute("data-palette-query"),
          count: Number(document.documentElement.getAttribute("data-palette-count") || "0"),
          selected: document.documentElement.getAttribute("data-palette-selected"),
        }));
        await wasm.page.screenshot({ path: NodePath.join(outDir, "project-palette.png") });

        // Execute top matching project item -> switches to Sail Beta's thread & closes modal
        await wasm.page.evaluate(() => window.__sailClient.executePaletteSelection());
        await waitForAttr(wasm.page, "modal", "none");
        await waitForAttr(wasm.page, "thread", betaThreadId);
        NodeAssert.equal(directProxy.control.wsUpgradeCount, 1);
        await wasm.context.close();

        summary.lanes.lane2 = {
          pass: true,
          ...paletteBeforeExec,
          landedThreadId: betaThreadId,
          wsConnections: 1,
        };
        console.log("PASS Lane 2:", summary.lanes.lane2);
      }

      console.log("\n--- Lane 3: Create and remove disposable worktree (project-worktree.png) ---");
      {
        directProxy.control.resetCounters();
        const wasm = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane3-worktree"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        await wasm.page.evaluate((cwd) => {
          window.__sailClient.openProjects();
          window.__sailClient.listVcsRefs(cwd);
        }, projectAlphaDir);
        await waitForAttr(wasm.page, "modal", "settings");
        await waitForAttr(wasm.page, "settings-section", "projects");
        await wasm.page.evaluate(() => window.__sailClient.openSettings("worktrees"));
        await waitForAttr(wasm.page, "settings-section", "worktrees");
        await sleep(400);

        const wtBranch = "p06-disposable-wt";
        const beforeCreateCount = directProxy.control.vcsCreateWorktreeCount;
        await wasm.page.evaluate(
          ([cwd, br]) => window.__sailClient.createWorktree(cwd, "main", br),
          [projectAlphaDir, wtBranch],
        );
        await waitForDataset(
          wasm.page,
          () =>
            (document.documentElement.getAttribute("data-worktree-status") || "")
              .toLowerCase()
              .includes("created"),
          undefined,
          "worktree created status",
        );
        await sleep(300);
        await wasm.page.screenshot({ path: NodePath.join(outDir, "project-worktree.png") });

        // Verify real git worktree exists on disk
        const wtListOut = NodeChildProcess.execFileSync(
          "git",
          ["-C", projectAlphaDir, "worktree", "list", "--porcelain"],
          { encoding: "utf8" },
        );
        const wtPathMatch = wtListOut
          .split("\n\n")
          .map((blk) => {
            const pathLine = blk.split("\n").find((l) => l.startsWith("worktree "));
            const branchLine = blk.split("\n").find((l) => l.startsWith("branch "));
            return {
              path: pathLine?.slice("worktree ".length).trim(),
              branch: branchLine?.slice("branch ".length).trim(),
            };
          })
          .find((entry) => entry.branch?.endsWith(`/${wtBranch}`));
        NodeAssert.ok(
          wtPathMatch?.path && NodeFS.existsSync(wtPathMatch.path),
          `Expected real git worktree on disk for ${wtBranch}, got:\n${wtListOut}`,
        );

        // Now remove the disposable worktree via GPUI RPC!
        const beforeRemoveCount = directProxy.control.vcsRemoveWorktreeCount;
        await wasm.page.evaluate(
          ([cwd, wtPath]) => window.__sailClient.removeWorktree(cwd, wtPath, true),
          [projectAlphaDir, wtPathMatch.path],
        );
        await waitForDataset(
          wasm.page,
          () =>
            (document.documentElement.getAttribute("data-worktree-status") || "")
              .toLowerCase()
              .includes("removed"),
          undefined,
          "worktree removed status",
        );
        await sleep(250);
        const wtListAfter = NodeChildProcess.execFileSync(
          "git",
          ["-C", projectAlphaDir, "worktree", "list", "--porcelain"],
          { encoding: "utf8" },
        );
        NodeAssert.ok(
          !wtListAfter.includes(wtPathMatch.path),
          `Expected worktree ${wtPathMatch.path} removed from git`,
        );
        NodeAssert.ok(directProxy.control.vcsCreateWorktreeCount > beforeCreateCount);
        NodeAssert.ok(directProxy.control.vcsRemoveWorktreeCount > beforeRemoveCount);
        NodeAssert.equal(directProxy.control.wsUpgradeCount, 1);
        await wasm.context.close();

        summary.lanes.lane3 = {
          pass: true,
          createdWorktreePath: wtPathMatch.path,
          removedFromDisk: true,
          wsConnections: 1,
        };
        console.log("PASS Lane 3:", summary.lanes.lane3);
      }

      console.log("\n--- Lane 4: Pair direct hosts & verify identity (env-direct.png) ---");
      {
        directProxy.control.resetCounters();
        host2Proxy.control.resetCounters();
        const host2Token = secondary.mintBearer("p06-lane4-host2");

        const wasm = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane4-primary"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });

        // 1. Register LAN + SSH routes in catalog and pair real Host 2 (Tailscale-style HTTPS direct host)
        await wasm.page.evaluate(
          ({ h2EnvId, h2Origin, h2Tok }) => {
            window.__sailClient.pairDirectEnvironment(
              "env-lan-studio",
              "Mac Studio (LAN)",
              "https://192.168.1.42:3773",
              undefined,
              undefined,
            );
            window.__sailClient.pairDirectEnvironment(
              "env-ssh-buildbox",
              "Linux Buildbox (SSH)",
              "",
              undefined,
              "buildbox.internal",
            );
            // Switch live to real Host 2 with its verified environmentId & bearer token!
            window.__sailClient.pairDirectEnvironment(
              h2EnvId,
              "Tailscale Host Two",
              h2Origin,
              h2Tok,
              undefined,
            );
          },
          { h2EnvId: secondary.envId, h2Origin: host2Proxy.origin, h2Tok: host2Token },
        );

        // Verify client verified /.well-known/t3/environment on Host 2 and switched live!
        await waitForAttr(wasm.page, "env-id", secondary.envId);
        await waitForAttr(wasm.page, "connection", "live");
        await waitForDataset(
          wasm.page,
          (expectedTid) => document.documentElement.getAttribute("data-thread") === expectedTid,
          host2ThreadId,
          "Host 2 thread loaded after route switch",
        );
        NodeAssert.ok(
          host2Proxy.control.wellKnownHits >= 1,
          "Expected /.well-known/t3/environment identity verification on Host 2",
        );
        NodeAssert.equal(
          host2Proxy.control.wsUpgradeCount,
          1,
          `Expected strictly 1 WS on Host 2, got ${host2Proxy.control.wsUpgradeCount}`,
        );

        // Open Settings -> Environments to inspect all paired direct hosts (Local, LAN, SSH, Tailscale)
        await wasm.page.evaluate(() => window.__sailClient.openSettings("environments"));
        await waitForAttr(wasm.page, "settings-section", "environments");
        await sleep(300);
        const envStats = await wasm.page.evaluate(() => ({
          activeEnvId: document.documentElement.getAttribute("data-env-id"),
          envCount: Number(document.documentElement.getAttribute("data-env-count") || "0"),
          directEnvCount: Number(
            document.documentElement.getAttribute("data-direct-env-count") || "0",
          ),
          routeVerifyError: document.documentElement.getAttribute("data-route-verify-error"),
        }));
        NodeAssert.ok(
          envStats.directEnvCount >= 4,
          `Expected >=4 direct hosts: ${JSON.stringify(envStats)}`,
        );
        NodeAssert.equal(envStats.routeVerifyError, "");
        await wasm.page.screenshot({ path: NodePath.join(outDir, "env-direct.png") });

        // Negative check: verify identity mismatch is rejected!
        await wasm.page.evaluate(
          ({ h2Origin, h2Tok }) => {
            window.__sailClient.pairDirectEnvironment(
              "env-forged-mismatch",
              "Spoofed Host",
              h2Origin,
              h2Tok,
              undefined,
            );
          },
          { h2Origin: host2Proxy.origin, h2Tok: host2Token },
        );
        await waitForDataset(
          wasm.page,
          () => (document.documentElement.getAttribute("data-route-verify-error") || "").length > 0,
          undefined,
          "identity mismatch rejected",
        );
        const mismatchErr = await wasm.page.evaluate(() =>
          document.documentElement.getAttribute("data-route-verify-error"),
        );
        await wasm.context.close();

        summary.lanes.lane4 = {
          pass: true,
          ...envStats,
          host2WellKnownHits: host2Proxy.control.wellKnownHits,
          host2WsConnections: host2Proxy.control.wsUpgradeCount,
          identityMismatchRejected: mismatchErr,
        };
        console.log("PASS Lane 4:", summary.lanes.lane4);
      }

      console.log(
        "\n--- Lane 5: T3 Connect cloud account switch with direct hosts intact (env-cloud.png) ---",
      );
      {
        const wasm = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane5-cloud"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        // Register an extra direct host before cloud sign-in
        await wasm.page.evaluate(() => {
          window.__sailClient.pairDirectEnvironment(
            "env-direct-lan-keep",
            "Studio Direct (LAN)",
            "https://192.168.1.99:3773",
            undefined,
            undefined,
          );
        });
        await sleep(150);
        const directBefore = await wasm.page.evaluate(() =>
          Number(document.documentElement.getAttribute("data-direct-env-count") || "0"),
        );
        NodeAssert.ok(directBefore >= 2);

        // Sign in Cloud Account A with 2 relay hosts
        await wasm.page.evaluate((relayOrigin) => {
          window.__sailClient.switchCloudAccount("acct-alpha", "alex@sail.dev", "Alex Alpha", [
            {
              environmentId: "env-relay-a1",
              label: "Alpha Relay East",
              relayBaseUrl: relayOrigin,
              hostId: "host-a1",
            },
            {
              environmentId: "env-relay-a2",
              label: "Alpha Relay West",
              relayBaseUrl: relayOrigin,
              hostId: "host-a2",
            },
          ]);
        }, relayProxy.origin);
        await waitForAttr(wasm.page, "cloud-account", "acct-alpha");
        const afterAccountA = await wasm.page.evaluate(() => ({
          cloudAccount: document.documentElement.getAttribute("data-cloud-account"),
          envCount: Number(document.documentElement.getAttribute("data-env-count") || "0"),
          directEnvCount: Number(
            document.documentElement.getAttribute("data-direct-env-count") || "0",
          ),
        }));
        NodeAssert.equal(afterAccountA.directEnvCount, directBefore);
        NodeAssert.equal(afterAccountA.envCount, directBefore + 2);

        // Switch to Cloud Account B with 1 relay host -> Account A relays replaced, direct hosts UNTOUCHED!
        await wasm.page.evaluate((relayOrigin) => {
          window.__sailClient.switchCloudAccount("acct-beta", "blair@sail.dev", "Blair Beta", [
            {
              environmentId: "env-relay-b1",
              label: "Beta Connect EU",
              relayBaseUrl: relayOrigin,
              hostId: "host-b1",
            },
          ]);
          window.__sailClient.openSettings("environments");
        }, relayProxy.origin);
        await waitForAttr(wasm.page, "cloud-account", "acct-beta");
        await waitForAttr(wasm.page, "settings-section", "environments");
        await sleep(300);
        const afterAccountB = await wasm.page.evaluate(() => ({
          cloudAccount: document.documentElement.getAttribute("data-cloud-account"),
          envCount: Number(document.documentElement.getAttribute("data-env-count") || "0"),
          directEnvCount: Number(
            document.documentElement.getAttribute("data-direct-env-count") || "0",
          ),
        }));
        NodeAssert.equal(
          afterAccountB.directEnvCount,
          directBefore,
          "Direct environments must stay intact on cloud account switch!",
        );
        NodeAssert.equal(
          afterAccountB.envCount,
          directBefore + 1,
          "Account A relay hosts must be replaced by Account B relay hosts!",
        );
        await wasm.page.screenshot({ path: NodePath.join(outDir, "env-cloud.png") });
        await wasm.context.close();

        summary.lanes.lane5 = {
          pass: true,
          directBefore,
          afterAccountA,
          afterAccountB,
        };
        console.log("PASS Lane 5:", summary.lanes.lane5);
      }

      console.log("\n--- Lane 6: Boats wake & forwarded thread over single WS (env-boat.png) ---");
      {
        boatFixture.machines[0].status = "sleeping";
        directProxy.control.resetCounters();
        const wasm = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane6-boat"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        await wasm.page.evaluate(() => window.__sailClient.openBoats());
        await waitForAttr(wasm.page, "workspace-view", "boats");
        await waitForAttr(wasm.page, "modal", "none");
        await waitForAttr(wasm.page, "boat-status", "sleeping");
        await waitForDataset(
          wasm.page,
          () => Number(document.documentElement.getAttribute("data-boat-count") || "0") >= 1,
          undefined,
          "sleeping boat machine listed",
        );

        // Wake sleeping Boat over the SAME single WebSocket!
        await wasm.page.evaluate(() => window.__sailClient.wakeBoatMachine("boat-p06-prod"));
        await waitForAttr(wasm.page, "boat-status", "running");
        await sleep(300);
        await wasm.page.screenshot({ path: NodePath.join(outDir, "env-boat.png") });

        // Open forwarded Boat thread and verify history + ready state
        await wasm.page.evaluate(
          ([mid, tid]) => window.__sailClient.openBoatThread(mid, tid),
          ["boat-p06-prod", boatThreadId],
        );
        await waitForAttr(wasm.page, "workspace-view", "chat");
        await waitForAttr(wasm.page, "modal", "none");
        await waitForAttr(wasm.page, "thread", boatThreadId);
        await waitForDataset(
          wasm.page,
          () => Number(document.documentElement.getAttribute("data-timeline-count") || "0") >= 2,
          undefined,
          "forwarded boat thread history visible",
        );
        NodeAssert.equal(
          directProxy.control.wsUpgradeCount,
          1,
          `Boats stream + wake must use 0 extra WebSockets, got ${directProxy.control.wsUpgradeCount}`,
        );
        await wasm.context.close();

        summary.lanes.lane6 = {
          pass: true,
          boatMachineId: "boat-p06-prod",
          transitionedTo: "running",
          forwardedThreadId: boatThreadId,
          wsConnections: directProxy.control.wsUpgradeCount,
        };
        console.log("PASS Lane 6:", summary.lanes.lane6);
      }

      console.log("\n--- Lane 7: Synced vs device-local preferences (project-pref.png) ---");
      {
        const clientA = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane7-clientA"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        const clientB = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane7-clientB"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });

        const updatesBefore = directProxy.control.updateSettingsCount;
        // On Client A: change synced preference (chatWidth="wide") AND local preference (theme="light")
        await clientA.page.evaluate(() => {
          window.__sailClient.setSyncedPreference("chatWidth", "wide");
          window.__sailClient.setTheme("light");
          window.__sailClient.setNotificationMode("off");
          window.__sailClient.openSettings("appearance");
        });
        await waitForAttr(clientA.page, "synced-chat-width", "wide");
        await waitForAttr(clientA.page, "theme", "light");

        // Verify Client B receives synced chatWidth="wide" from server while keeping local theme="dark"!
        await waitForAttr(clientB.page, "synced-chat-width", "wide");
        await clientB.page.evaluate(() => window.__sailClient.openSettings("appearance"));
        await waitForAttr(clientB.page, "settings-section", "appearance");
        await sleep(300);

        const stateA = await clientA.page.evaluate(() => ({
          syncedChatWidth: document.documentElement.getAttribute("data-synced-chat-width"),
          theme: document.documentElement.getAttribute("data-theme"),
        }));
        const stateB = await clientB.page.evaluate(() => ({
          syncedChatWidth: document.documentElement.getAttribute("data-synced-chat-width"),
          theme: document.documentElement.getAttribute("data-theme"),
        }));
        NodeAssert.equal(stateA.syncedChatWidth, "wide");
        NodeAssert.equal(stateA.theme, "light");
        NodeAssert.equal(
          stateB.syncedChatWidth,
          "wide",
          "Client B must receive synced preference!",
        );
        NodeAssert.equal(stateB.theme, "dark", "Client B local theme must remain untouched!");
        NodeAssert.ok(directProxy.control.updateSettingsCount > updatesBefore);

        await clientB.page.screenshot({ path: NodePath.join(outDir, "project-pref.png") });

        // Reset synced chatWidth back to normal so subsequent lanes start clean
        await clientA.page.evaluate(() => {
          window.__sailClient.setSyncedPreference("chatWidth", "comfortable");
        });
        await waitForAttr(clientB.page, "synced-chat-width", "comfortable");
        await clientA.context.close();
        await clientB.context.close();

        summary.lanes.lane7 = {
          pass: true,
          clientA: stateA,
          clientB: stateB,
        };
        console.log("PASS Lane 7:", summary.lanes.lane7);
      }

      console.log(
        "\n--- Lane 8: Revoke paired session & persist across restart (env-revoke.png) ---",
      );
      {
        const storageStatePath = NodePath.join(rawDir, "lane8-revoked-storage.json");
        const revokeBefore = directProxy.control.revokeHits;

        const wasm1 = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane8-revoke"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        await wasm1.page.evaluate(() =>
          window.__sailClient.revokeActiveEnvironment("Session revoked for P06 verification"),
        );
        await waitForAttr(wasm1.page, "connection", "revoked");
        await waitForAttr(wasm1.page, "env-revoked", "true");
        await sleep(300);
        NodeAssert.ok(
          directProxy.control.revokeHits > revokeBefore,
          "Expected POST /api/auth/clients/revoke hit on server",
        );
        await wasm1.context.storageState({ path: storageStatePath });
        await wasm1.context.close();

        // Restart fresh browser context with persisted storageState (NO fresh credential!)
        // Revoked state + re-pair screen MUST appear immediately!
        const wasm2 = await openWasmChat(browser, directProxy.origin, {
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
          storageState: storageStatePath,
          waitLive: false,
        });
        await waitForAttr(wasm2.page, "connection", "revoked");
        await waitForAttr(wasm2.page, "env-revoked", "true");
        await sleep(350);
        await wasm2.page.screenshot({ path: NodePath.join(outDir, "env-revoke.png") });
        await wasm2.context.close();

        summary.lanes.lane8 = {
          pass: true,
          serverRevokeEndpointHit: true,
          persistedRevokedAcrossRestart: true,
        };
        console.log("PASS Lane 8:", summary.lanes.lane8);
      }

      console.log(
        "\n--- Lane 9: Deep link activation & token URL scrubbing (project-deep-link.png) ---",
      );
      {
        // First verify copyThreadDeepLink generates canonical sail:// URL
        const wasmCopy = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane9-copy"),
          threadId: betaThreadId,
          envId: primary.envId,
        });
        await wasmCopy.page.evaluate(() => window.__sailClient.copyThreadDeepLink());
        await sleep(150);
        const copiedLink = await wasmCopy.page.evaluate(() => window.__sailLastCopiedText || "");
        NodeAssert.ok(
          copiedLink.startsWith("sail://threads/") && copiedLink.includes(betaThreadId),
          `Unexpected copied thread deep link: ${copiedLink}`,
        );
        await wasmCopy.context.close();

        // Open via deepLink + sensitive credential in URL -> MUST land on betaThreadId & scrub URL!
        const freshCred = primary.mintPairing("p06-lane9-deeplink");
        const wasm = await openWasmChat(browser, directProxy.origin, {
          credential: freshCred,
          envId: primary.envId,
          deepLink: copiedLink,
          theme: "dark",
          locale: "en",
        });
        await waitForAttr(wasm.page, "thread", betaThreadId);
        await sleep(300);

        const dlState = await wasm.page.evaluate(() => ({
          href: location.href,
          threadId: document.documentElement.getAttribute("data-thread"),
          focus: document.documentElement.getAttribute("data-focus"),
        }));
        NodeAssert.equal(dlState.threadId, betaThreadId);
        NodeAssert.ok(
          !dlState.href.includes(freshCred) && !dlState.href.includes("credential="),
          `Sensitive credential was NOT scrubbed from URL: ${dlState.href}`,
        );
        await wasm.page.screenshot({ path: NodePath.join(outDir, "project-deep-link.png") });
        await wasm.context.close();

        summary.lanes.lane9 = {
          pass: true,
          copiedLink,
          landedThreadId: dlState.threadId,
          urlScrubbed: true,
        };
        console.log("PASS Lane 9:", summary.lanes.lane9);
      }

      console.log("\n--- Lane 10: Locales & keybinding rebinding (project-i18n.png) ---");
      {
        const storageStatePath = NodePath.join(rawDir, "lane10-i18n-storage.json");
        const kbBefore = directProxy.control.upsertKeybindingCount;

        const wasm1 = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane10-i18n-1"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        await wasm1.page.evaluate(() => window.__sailClient.openSettings("keybindings"));
        await waitForAttr(wasm1.page, "settings-section", "keybindings");

        // Cycle across all 7 locales to verify zero crashes/missing strings, settling on French then Russian
        for (const loc of ["es", "de", "pt-BR", "sv", "fr"]) {
          await wasm1.page.evaluate((l) => window.__sailClient.setLocale(l), loc);
          await waitForAttr(wasm1.page, "locale", loc);
        }
        await sleep(200);
        await wasm1.page.screenshot({ path: NodePath.join(rawDir, "lane10-fr.png") });

        // Switch to Russian ("ru") and rebind commandPalette.open -> mod+shift+p
        await wasm1.page.evaluate(() => {
          window.__sailClient.setLocale("ru");
          window.__sailClient.rebindKeybinding("commandPalette.toggle", "mod+shift+k");
        });
        await waitForAttr(wasm1.page, "locale", "ru");
        await waitForAttr(wasm1.page, "keybinding-palette", "mod+shift+k");
        await sleep(300);
        NodeAssert.ok(
          directProxy.control.upsertKeybindingCount > kbBefore,
          "Expected server.upsertKeybinding RPC sent to server",
        );
        await wasm1.page.screenshot({ path: NodePath.join(outDir, "project-i18n.png") });
        await wasm1.context.storageState({ path: storageStatePath });
        await wasm1.context.close();

        // Reload fresh session and verify Russian locale + rebound keybinding persist!
        const wasm2 = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing("p06-lane10-i18n-2"),
          threadId: alphaThreadId,
          envId: primary.envId,
          storageState: storageStatePath,
        });
        await waitForAttr(wasm2.page, "locale", "ru");
        await waitForAttr(wasm2.page, "keybinding-palette", "mod+shift+k");
        // Reset keybinding back to mod+k for clean subsequent runs
        await wasm2.page.evaluate(() => {
          window.__sailClient.resetKeybinding("commandPalette.toggle");
        });
        await sleep(200);
        await wasm2.context.close();

        summary.lanes.lane10 = {
          pass: true,
          localesVerified: ["en", "es", "de", "pt-BR", "sv", "fr", "ru"],
          reboundCommand: "commandPalette.toggle",
          reboundShortcut: "mod+shift+k",
          persistedAcrossReload: true,
        };
        console.log("PASS Lane 10:", summary.lanes.lane10);
      }
    } // end if (!styleOnly)

    console.log("\n--- Side-by-Side Visual Parity Capture: Electron/React vs Rust/GPUI ---");
    {
      const inc = await openIncumbentChat(browser, directProxy.origin, {
        credential: primary.mintPairing("p06-parity-inc"),
        threadId: alphaThreadId,
        envId: primary.envId,
      });
      await inc.page.evaluate(() => {
        try {
          localStorage.setItem("theme", "dark");
        } catch {}
      });
      await sleep(300);

      // Ensure Boat machine is in identical awake/idle state for both Electron and GPUI captures
      boatFixture.machines[0].status = "running";
      boatFixture.machines[0].state = "idle";
      boatFixture.machines[0].detail = "Idle";

      // Capture Electron incumbent on fresh primary server state + extract live computed-style specs
      const electronSpecs = {};

      // 1. Main Workspace
      const incWsPath = NodePath.join(rawDir, "parity-inc-workspace.png");
      electronSpecs.workspace = await extractElectronStyleSpec(inc.page, "workspace");
      await inc.page.screenshot({ path: incWsPath });

      // 2. Command Palette (Meta+K / Control+K + query "Sail Beta")
      const paletteKey = "ControlOrMeta+k";
      await inc.page.keyboard.press(paletteKey);
      await inc.page
        .waitForSelector('input[placeholder*="Search" i], [data-slot="command-input"]', {
          timeout: 5_000,
        })
        .catch(() => {});
      await inc.page.keyboard.type("Sail Beta");
      await sleep(350);
      const incPalPath = NodePath.join(rawDir, "parity-inc-palette.png");
      electronSpecs.palette = await extractElectronStyleSpec(inc.page, "palette");
      await inc.page.screenshot({ path: incPalPath });
      await inc.page.keyboard.press("Escape");
      await sleep(200);

      // 3. Settings -> General
      await inc.page.goto(`${directProxy.origin}/settings/general`, {
        waitUntil: "domcontentloaded",
      });
      await sleep(600);
      const incSettingsGenPath = NodePath.join(rawDir, "parity-inc-settings-general.png");
      electronSpecs.settingsGeneral = await extractElectronStyleSpec(inc.page, "settings-general");
      await inc.page.screenshot({ path: incSettingsGenPath });

      // 4. Settings -> Connections (Environments)
      await inc.page.goto(`${directProxy.origin}/settings/connections`, {
        waitUntil: "domcontentloaded",
      });
      await sleep(600);
      const incSettingsConnPath = NodePath.join(rawDir, "parity-inc-settings-connections.png");
      electronSpecs.settingsConnections = await extractElectronStyleSpec(
        inc.page,
        "settings-connections",
      );
      await inc.page.screenshot({ path: incSettingsConnPath });

      // 5. Settings -> Worktrees
      await inc.page.goto(`${directProxy.origin}/settings/worktrees`, {
        waitUntil: "domcontentloaded",
      });
      await sleep(600);
      const incSettingsWtPath = NodePath.join(rawDir, "parity-inc-settings-worktrees.png");
      electronSpecs.settingsWorktrees = await extractElectronStyleSpec(
        inc.page,
        "settings-worktrees",
      );
      await inc.page.screenshot({ path: incSettingsWtPath });

      // 6. Boats workspace route (in-pane right of persistent sidebar)
      await inc.page.goto(`${directProxy.origin}/boats`, {
        waitUntil: "domcontentloaded",
      });
      await inc.page
        .waitForFunction(() => document.body.innerText.includes("Sail Boat Prod"), {
          timeout: 8_000,
        })
        .catch(() => {});
      await sleep(400);
      const incBoatsPath = NodePath.join(rawDir, "parity-inc-boats.png");
      electronSpecs.boats = await extractElectronStyleSpec(inc.page, "boats");
      await inc.page.screenshot({ path: incBoatsPath });
      await inc.context.close();

      // 7. Pair / Relink standalone card (unauthenticated /pair route)
      const pairCtx = await browser.newContext({
        viewport: { width: 1200, height: 780 },
        colorScheme: "dark",
        ignoreHTTPSErrors: true,
      });
      const pairPage = await pairCtx.newPage();
      await pairPage.goto(`${directProxy.origin}/pair`, { waitUntil: "domcontentloaded" });
      await sleep(700);
      const incPairPath = NodePath.join(rawDir, "parity-inc-pair.png");
      electronSpecs.relink = await extractElectronStyleSpec(pairPage, "relink");
      await pairPage.screenshot({ path: incPairPath });
      await pairCtx.close();

      // Capture Rust/GPUI candidate on the EXACT SAME fresh primary server state
      const gpuiParity = await openWasmChat(browser, directProxy.origin, {
        credential: primary.mintPairing("p06-parity-gpui"),
        threadId: alphaThreadId,
        envId: primary.envId,
        theme: "dark",
        locale: "en",
      });
      await sleep(300);

      // 1. GPUI Workspace
      const gpuiWsPath = NodePath.join(rawDir, "parity-gpui-workspace.png");
      await gpuiParity.page.screenshot({ path: gpuiWsPath });
      makeSideBySide(
        incWsPath,
        gpuiWsPath,
        NodePath.join(outDir, "compare-workspace.png"),
        "Workspace",
      );

      // 2. GPUI Command Palette ("Sail Beta")
      await gpuiParity.page.evaluate(() => {
        window.__sailClient.openCommandPalette();
        window.__sailClient.setPaletteQuery("Sail Beta");
      });
      await waitForAttr(gpuiParity.page, "modal", "command-palette");
      await sleep(300);
      const gpuiPalPath = NodePath.join(rawDir, "parity-gpui-palette.png");
      await gpuiParity.page.screenshot({ path: gpuiPalPath });
      makeSideBySide(
        incPalPath,
        gpuiPalPath,
        NodePath.join(outDir, "compare-palette.png"),
        "Command Palette",
      );

      // 3. GPUI Settings -> General
      await gpuiParity.page.evaluate(() => window.__sailClient.openSettings("general"));
      await waitForAttr(gpuiParity.page, "settings-section", "general");
      await sleep(300);
      const gpuiSettingsGenPath = NodePath.join(rawDir, "parity-gpui-settings-general.png");
      await gpuiParity.page.screenshot({ path: gpuiSettingsGenPath });
      makeSideBySide(
        incSettingsGenPath,
        gpuiSettingsGenPath,
        NodePath.join(outDir, "compare-settings-general.png"),
        "Settings / General",
      );

      // 4. GPUI Settings -> Connections (Environments Map on identical 1-host primary state)
      await gpuiParity.page.evaluate(() => window.__sailClient.openSettings("environments"));
      await waitForAttr(gpuiParity.page, "settings-section", "environments");
      await sleep(300);
      const gpuiSettingsConnPath = NodePath.join(rawDir, "parity-gpui-settings-connections.png");
      await gpuiParity.page.screenshot({ path: gpuiSettingsConnPath });
      makeSideBySide(
        incSettingsConnPath,
        gpuiSettingsConnPath,
        NodePath.join(outDir, "compare-settings-connections.png"),
        "Settings / Connections",
      );

      // 5. GPUI Settings -> Worktrees (identical clean worktree preferences state)
      await gpuiParity.page.evaluate(() => window.__sailClient.openSettings("worktrees"));
      await waitForAttr(gpuiParity.page, "settings-section", "worktrees");
      await sleep(300);
      const gpuiSettingsWtPath = NodePath.join(rawDir, "parity-gpui-settings-worktrees.png");
      await gpuiParity.page.screenshot({ path: gpuiSettingsWtPath });
      makeSideBySide(
        incSettingsWtPath,
        gpuiSettingsWtPath,
        NodePath.join(outDir, "compare-settings-worktrees.png"),
        "Settings / Worktrees",
      );

      // 6. GPUI Boats Workspace (identical awake/idle machine + costs state)
      await gpuiParity.page.evaluate(() => window.__sailClient.openBoats());
      await waitForAttr(gpuiParity.page, "workspace-view", "boats");
      await waitForAttr(gpuiParity.page, "boat-count", "1");
      await sleep(450);
      const gpuiBoatsPath = NodePath.join(rawDir, "parity-gpui-boats.png");
      await gpuiParity.page.screenshot({ path: gpuiBoatsPath });
      makeSideBySide(
        incBoatsPath,
        gpuiBoatsPath,
        NodePath.join(outDir, "compare-boats.png"),
        "Boats Workspace",
      );
      await gpuiParity.context.close();

      // 7. GPUI Pair / Relink Screen (identical unauthenticated /pair state)
      const gpuiPair = await openWasmChat(browser, directProxy.origin, {
        theme: "dark",
        locale: "en",
        waitLive: false,
      });
      await waitForDataset(
        gpuiPair.page,
        () => {
          const c = document.documentElement.getAttribute("data-connection");
          return c === "pairing" || c === "revoked";
        },
        15_000,
        "GPUI Pair/Relink screen visible",
      );
      await sleep(350);
      const gpuiPairPath = NodePath.join(rawDir, "parity-gpui-pair.png");
      await gpuiPair.page.screenshot({ path: gpuiPairPath });
      await gpuiPair.context.close();
      makeSideBySide(
        incPairPath,
        gpuiPairPath,
        NodePath.join(outDir, "compare-relink.png"),
        "Pair / Relink Screen",
      );

      // Programmatic Style & Color Parity Verification (Theme Tokens + Per-Component Pixels + Palettes)
      const themeRsPath = NodePath.join(repoRoot, "native/sail-client/src/theme.rs");
      const themeAudit = auditRustThemeTokens(themeRsPath, electronSpecs.workspace.themeTokens);
      const surfaceReports = [
        compareSurfaceStyleParity(incWsPath, gpuiWsPath, electronSpecs.workspace),
        compareSurfaceStyleParity(incPalPath, gpuiPalPath, electronSpecs.palette),
        compareSurfaceStyleParity(
          incSettingsGenPath,
          gpuiSettingsGenPath,
          electronSpecs.settingsGeneral,
        ),
        compareSurfaceStyleParity(
          incSettingsConnPath,
          gpuiSettingsConnPath,
          electronSpecs.settingsConnections,
        ),
        compareSurfaceStyleParity(
          incSettingsWtPath,
          gpuiSettingsWtPath,
          electronSpecs.settingsWorktrees,
        ),
        compareSurfaceStyleParity(incBoatsPath, gpuiBoatsPath, electronSpecs.boats),
        compareSurfaceStyleParity(incPairPath, gpuiPairPath, electronSpecs.relink),
      ];
      const styleParityPass = themeAudit.pass && surfaceReports.every((r) => r.pass);
      const styleReportText = formatStyleParityReport(themeAudit, surfaceReports);
      console.log("\n" + styleReportText);
      const styleReportPath = NodePath.join(outDir, "style-parity-report.json");
      NodeFS.writeFileSync(
        styleReportPath,
        JSON.stringify(
          { pass: styleParityPass, themeAudit, surfaceReports, electronSpecs },
          null,
          2,
        ),
      );

      summary.visualParity = {
        pass: styleParityPass,
        styleReportPath,
        themeTokenPass: themeAudit.pass,
        surfacesPassed: surfaceReports.filter((r) => r.pass).length,
        surfacesTotal: surfaceReports.length,
        comparisons: [
          "compare-workspace.png",
          "compare-palette.png",
          "compare-settings-general.png",
          "compare-settings-connections.png",
          "compare-settings-worktrees.png",
          "compare-boats.png",
          "compare-relink.png",
        ],
      };
      if (!styleReportOnly) {
        NodeAssert.ok(
          styleParityPass,
          `Programmatic style & color parity failed! See ${styleReportPath} and report above.`,
        );
      }
      console.log("PASS Side-by-Side Visual Parity Capture:", summary.visualParity.comparisons);
    }

    if (styleOnly) {
      return;
    }

    console.log("\n--- Repeatability: zero-pixel diff (diff-p06-repeat.png) ---");
    {
      const shotA = NodePath.join(rawDir, "repeat-a.png");
      const shotB = NodePath.join(rawDir, "repeat-b.png");
      const diffPath = NodePath.join(outDir, "diff-p06-repeat.png");
      for (const [label, target] of [
        ["repeat-a", shotA],
        ["repeat-b", shotB],
      ]) {
        const w = await openWasmChat(browser, directProxy.origin, {
          credential: primary.mintPairing(`p06-${label}`),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
        });
        await w.page.evaluate(() => window.__sailClient.openSettings("general"));
        await waitForAttr(w.page, "settings-section", "general");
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

    console.log("\n--- Alternating Perf Probe: Direct HTTPS & Test Relay ---");
    {
      const measureTransport = async (label, proxy) => {
        const iterations = 5;
        const incSamples = { pairedReady: [], openProject: [], commandPalette: [] };
        const gpuiSamples = { pairedReady: [], openProject: [], commandPalette: [] };
        let gpuiMaxWsPerSession = 0;

        for (let i = 0; i < iterations; i++) {
          // 1. Incumbent measurement
          {
            const cred = primary.mintPairing(`perf-inc-${label}-${i}`);
            const context = await browser.newContext({
              viewport: { width: 1200, height: 780 },
              ignoreHTTPSErrors: true,
            });
            const page = await context.newPage();
            page.on("requestfailed", (r) =>
              console.error(
                `[perf-inc ${label}] requestfailed ${r.url()}: ${r.failure()?.errorText}`,
              ),
            );
            page.on("pageerror", (e) =>
              console.error(`[perf-inc ${label}] pageerror: ${e.message}`),
            );
            await page.goto(`${proxy.origin}/.well-known/t3/environment`, {
              waitUntil: "domcontentloaded",
            });
            const t0 = performance.now();
            await page.evaluate(async (c) => {
              await fetch("/api/auth/browser-session", {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                credentials: "include",
                body: JSON.stringify({ credential: c }),
              });
            }, cred);
            await page.goto(`${proxy.origin}/${primary.envId}/${alphaThreadId}`, {
              waitUntil: "domcontentloaded",
            });
            await page.waitForSelector(
              '[data-testid="composer-editor"], [contenteditable="true"], textarea',
              { timeout: 25_000 },
            );
            incSamples.pairedReady.push(Number((performance.now() - t0).toFixed(2)));

            // Open second project thread
            const tOpen0 = performance.now();
            await page.goto(`${proxy.origin}/${primary.envId}/${betaThreadId}`, {
              waitUntil: "domcontentloaded",
            });
            await page.waitForSelector(
              '[data-testid="composer-editor"], [contenteditable="true"], textarea',
              { timeout: 25_000 },
            );
            incSamples.openProject.push(Number((performance.now() - tOpen0).toFixed(2)));

            // Command palette (Cmd+K / Ctrl+K)
            const tPal0 = performance.now();
            const shortcut = "ControlOrMeta+k";
            await page.keyboard.press(shortcut);
            await page
              .waitForSelector('[role="dialog"], [cmdk-input], input[placeholder*="Search" i]', {
                timeout: 4_000,
              })
              .catch(() => {});
            await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
            incSamples.commandPalette.push(Number((performance.now() - tPal0).toFixed(2)));

            await context.close();
          }

          // 2. GPUI candidate measurement (alternating immediately after incumbent)
          {
            proxy.control.resetCounters();
            const cred = primary.mintPairing(`perf-gpui-${label}-${i}`);
            const context = await browser.newContext({
              viewport: { width: 1200, height: 780 },
              ignoreHTTPSErrors: true,
            });
            const page = await context.newPage();
            const params = new URLSearchParams({
              mode: "chat",
              credential: cred,
              thread: alphaThreadId,
              environment: primary.envId,
              theme: "dark",
              locale: "en",
            });
            const t0 = performance.now();
            await page.goto(`${proxy.origin}/gpui/index.html?${params.toString()}`, {
              waitUntil: "domcontentloaded",
            });
            await waitForAttr(page, "connection", "live");
            await waitForDataset(
              page,
              () => Number(document.documentElement.getAttribute("data-projects") || "0") >= 2,
              undefined,
              "GPUI paired host ready",
            );
            gpuiSamples.pairedReady.push(Number((performance.now() - t0).toFixed(2)));

            // Open second project thread
            const tOpen0 = performance.now();
            await page.evaluate((tid) => window.__sailClient.selectThread(tid), betaThreadId);
            await waitForAttr(page, "thread", betaThreadId);
            await waitForDataset(
              page,
              () => Number(document.documentElement.getAttribute("data-thread-seq") || "0") > 0,
              undefined,
              "GPUI project thread synced",
            );
            await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
            gpuiSamples.openProject.push(Number((performance.now() - tOpen0).toFixed(2)));

            // Command palette open + query + paint
            const tPal0 = performance.now();
            await page.evaluate(() => {
              window.__sailClient.openCommandPalette();
              window.__sailClient.setPaletteQuery("Sail");
            });
            await waitForAttr(page, "modal", "command-palette");
            await waitForDataset(
              page,
              () => Number(document.documentElement.getAttribute("data-palette-count") || "0") >= 1,
              undefined,
              "GPUI palette results",
            );
            await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
            gpuiSamples.commandPalette.push(Number((performance.now() - tPal0).toFixed(2)));

            const sessionWs = proxy.control.wsUpgradeCount;
            if (sessionWs > gpuiMaxWsPerSession) gpuiMaxWsPerSession = sessionWs;
            NodeAssert.equal(
              sessionWs,
              1,
              `[${label} iter ${i}] GPUI opened ${sessionWs} WebSockets (must be strictly 1)`,
            );
            await context.close();
          }
        }

        const metrics = {};
        for (const key of ["pairedReady", "openProject", "commandPalette"]) {
          const incP95 = percentile(incSamples[key], 95);
          const gpuiP95 = percentile(gpuiSamples[key], 95);
          const budget = Number(Math.max(incP95 * 1.1, incP95 + 150).toFixed(2));
          const pass = gpuiP95 <= budget;
          NodeAssert.ok(
            pass,
            `[${label}] GPUI ${key} p95 (${gpuiP95}ms) exceeded budget (${budget}ms, incumbent ${incP95}ms)`,
          );
          metrics[key] = {
            pass,
            incumbentP95Ms: incP95,
            gpuiP95Ms: gpuiP95,
            budgetMs: budget,
            incumbentSamples: incSamples[key],
            gpuiSamples: gpuiSamples[key],
          };
        }

        return {
          pass: true,
          wsConnectionsPerEnv: gpuiMaxWsPerSession,
          metrics,
        };
      };

      const directPerf = await measureTransport("direct-https", directProxy);
      const relayPerf = await measureTransport("test-relay", relayProxy);
      summary.perf = { directHttps: directPerf, testRelay: relayPerf };
      console.log(
        "PASS Perf Direct HTTPS:",
        Object.fromEntries(
          Object.entries(directPerf.metrics).map(([k, v]) => [
            k,
            `inc=${v.incumbentP95Ms}ms gpui=${v.gpuiP95Ms}ms (budget ${v.budgetMs}ms)`,
          ]),
        ),
        `wsPerEnv=${directPerf.wsConnectionsPerEnv}`,
      );
      console.log(
        "PASS Perf Test Relay:",
        Object.fromEntries(
          Object.entries(relayPerf.metrics).map(([k, v]) => [
            k,
            `inc=${v.incumbentP95Ms}ms gpui=${v.gpuiP95Ms}ms (budget ${v.budgetMs}ms)`,
          ]),
        ),
        `wsPerEnv=${relayPerf.wsConnectionsPerEnv}`,
      );
    }

    if (videoEnabled) {
      console.log("\n--- Recording 35–45s P06 Demo Video (p06-demo.mp4) ---");
      boatFixture.machines[0].status = "sleeping";
      const videoTmpDir = NodePath.join(rawDir, "video-tmp");
      NodeFS.mkdirSync(videoTmpDir, { recursive: true });
      const rec = await openWasmChat(
        browser,
        directProxy.origin,
        {
          credential: primary.mintPairing("p06-demo-video"),
          threadId: alphaThreadId,
          envId: primary.envId,
          theme: "dark",
          locale: "en",
          recordVideo: { dir: videoTmpDir, size: { width: 1280, height: 720 } },
        },
        { width: 1280, height: 720 },
      );

      // 1. Multi-project workspace overview (3s)
      await sleep(3000);
      // 2. Open Command Palette, search "Sail Beta", execute to switch project (5s)
      await rec.page.evaluate(() => window.__sailClient.openCommandPalette());
      await sleep(1500);
      await rec.page.evaluate(() => window.__sailClient.setPaletteQuery("Sail Beta"));
      await sleep(2000);
      await rec.page.evaluate(() => window.__sailClient.executePaletteSelection());
      await sleep(2000);
      // 3. Open Projects & Worktrees modal + list refs (4s)
      await rec.page.evaluate((cwd) => {
        window.__sailClient.openProjects();
        window.__sailClient.listVcsRefs(cwd);
      }, projectAlphaDir);
      await sleep(3500);
      // 4. Open Settings -> Appearance, toggle synced chatWidth & Light theme (5s)
      await rec.page.evaluate(() => {
        window.__sailClient.openSettings("appearance");
        window.__sailClient.setSyncedPreference("chatWidth", "wide");
      });
      await sleep(2500);
      await rec.page.evaluate(() => window.__sailClient.setTheme("light"));
      await sleep(2500);
      // 5. Settings -> Keybindings in French & rebind shortcut (5s)
      await rec.page.evaluate(() => {
        window.__sailClient.setTheme("dark");
        window.__sailClient.setLocale("fr");
        window.__sailClient.openSettings("keybindings");
        window.__sailClient.rebindKeybinding("commandPalette.toggle", "mod+shift+k");
      });
      await sleep(4500);
      // 6. Settings -> Environments with Direct + Sail Cloud accounts (5s)
      await rec.page.evaluate((relayOrigin) => {
        window.__sailClient.setLocale("en");
        window.__sailClient.pairDirectEnvironment(
          "env-lan-demo",
          "Mac Studio (LAN)",
          "https://192.168.1.42:3773",
          undefined,
          undefined,
        );
        window.__sailClient.switchCloudAccount("acct-demo", "pilot@sail.dev", "Sail Pilot", [
          {
            environmentId: "env-relay-demo",
            label: "T3 Connect EU Relay",
            relayBaseUrl: relayOrigin,
            hostId: "host-demo",
          },
        ]);
        window.__sailClient.openSettings("environments");
      }, relayProxy.origin);
      await sleep(4500);
      // 7. Open Boats modal -> sleeping -> wake -> running -> open forwarded Boat thread (8s)
      await rec.page.evaluate(() => window.__sailClient.openBoats());
      await sleep(2500);
      await rec.page.evaluate(() => window.__sailClient.wakeBoatMachine("boat-p06-prod"));
      await sleep(2500);
      await rec.page.evaluate(
        ([mid, tid]) => window.__sailClient.openBoatThread(mid, tid),
        ["boat-p06-prod", boatThreadId],
      );
      await sleep(3500);
      // 8. Navigate back to Alpha thread & show Russian locale briefly (3.5s)
      await rec.page.evaluate(() => {
        window.__sailClient.navigateBack();
        window.__sailClient.setLocale("ru");
      });
      await sleep(3500);

      const videoObj = rec.page.video();
      await rec.context.close();
      const webmPath = await videoObj.path();
      const mp4Path = NodePath.join(outDir, "p06-demo.mp4");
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
        NodeAssert.ok(
          durationSec >= 30 && durationSec <= 60,
          `Expected 30–60s video, got ${durationSec.toFixed(1)}s`,
        );
        summary.video = { pass: true, path: mp4Path, durationSec: Number(durationSec.toFixed(1)) };
        console.log("PASS Video:", summary.video);
      } else {
        throw new Error(`ffmpeg failed: ${ff.stderr}`);
      }
    }

    summary.finishedAt = new Date().toISOString();
    summary.allPassed = true;
    const reportPath = NodePath.join(outDir, "p06-report.json");
    NodeFS.writeFileSync(reportPath, JSON.stringify(summary, null, 2));
    console.log(`\nALL P06 VERIFICATION LANES PASSED! Report: ${reportPath}`);
  } finally {
    await browser.close().catch(() => {});
    directProxy.close();
    relayProxy.close();
    host2Proxy.close();
    primary.stop();
    secondary.stop();
  }
}

main().catch((err) => {
  console.error("P06 verification failed:", err);
  process.exit(1);
});
