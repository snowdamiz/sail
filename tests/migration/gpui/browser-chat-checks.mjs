#!/usr/bin/env node
// P03 browser verification: P02 compatibility, cancellation, resume, scope, and revocation.
import * as NodeAssert from "node:assert/strict";
import * as NodeFS from "node:fs";
import * as NodeHttp from "node:http";
import * as NodeModule from "node:module";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";

const __dirname = NodePath.dirname(NodeURL.fileURLToPath(import.meta.url));
const repoRoot = NodePath.resolve(__dirname, "../../..");
const previewDir = NodePath.join(repoRoot, "native/sail-client/target/preview");

const require = NodeModule.createRequire(import.meta.url);
const serverRequire = NodeModule.createRequire(NodePath.join(repoRoot, "apps/server/package.json"));
const { WebSocketServer } = NodeModule.createRequire(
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
};

function makeSnapshot(threadId, sequence, messages) {
  return {
    schemaVersion: 1,
    snapshotSequence: sequence,
    updatedAt: "2026-11-28T20:00:00.000Z",
    thread: {
      id: threadId,
      projectId: "proj-1",
      title: threadId === "thr-2" ? "Second thread" : "Compatibility replay",
      createdAt: "2026-11-28T19:59:00.000Z",
      updatedAt: "2026-11-28T20:00:00.000Z",
      archivedAt: null,
      runtimeMode: "full-access",
      interactionMode: "default",
    },
    runs: [
      {
        id: "run-1",
        threadId,
        status: "completed",
        userMessageId: "msg-1",
        assistantMessageId: "msg-2",
        createdAt: "2026-11-28T19:59:10.000Z",
        updatedAt: "2026-11-28T20:00:00.000Z",
      },
    ],
    messages,
    turnItems: [],
    visibleTurnItems: [],
  };
}

function startMockProtocolServer() {
  const state = {
    authenticated: true,
    scopes: ["orchestration:read", "orchestration:operate"],
    receivedFrames: [],
    browserSessions: [],
    activeSockets: new Set(),
    deltaAfterResume: {
      kind: "event",
      sequence: 11,
      event: {
        id: "evt-11",
        threadId: "thr-1",
        type: "message.updated",
        occurredAt: "2026-11-28T20:00:05.000Z",
        payload: {
          id: "msg-3",
          role: "assistant",
          text: "Resumed cleanly after reconnect.",
          streaming: false,
          createdAt: "2026-11-28T20:00:05.000Z",
          updatedAt: "2026-11-28T20:00:05.000Z",
        },
      },
    },
  };

  const server = NodeHttp.createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");

    if (url.pathname.startsWith("/gpui")) {
      const rel = url.pathname.replace(/^\/gpui\/?/, "") || "index.html";
      const filePath = NodePath.join(previewDir, rel);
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

    if (url.pathname === "/api/auth/session" && req.method === "GET") {
      res.writeHead(200, { "Content-Type": "application/json", "Cache-Control": "no-store" });
      res.end(
        JSON.stringify({
          authenticated: state.authenticated,
          sessionMethod: "browser-session-cookie",
          scopes: state.authenticated ? state.scopes : [],
          permissions: state.authenticated ? state.scopes : [],
        }),
      );
      return;
    }

    if (url.pathname === "/api/auth/browser-session" && req.method === "POST") {
      let raw = "";
      req.on("data", (chunk) => {
        raw += chunk.toString();
      });
      req.on("end", () => {
        const parsed = JSON.parse(raw || "{}");
        state.browserSessions.push(parsed);
        if (parsed.credential === "fresh-pair-cred") {
          state.authenticated = true;
          state.scopes = ["orchestration:read", "orchestration:operate"];
          res.writeHead(200, {
            "Content-Type": "application/json",
            "Set-Cookie": "t3_session_test=ok; Path=/; HttpOnly; SameSite=Lax",
          });
          res.end(
            JSON.stringify({
              authenticated: true,
              scopes: state.scopes,
              permissions: state.scopes,
              sessionMethod: "browser-session-cookie",
              expiresAt: "2027-01-01T00:00:00.000Z",
            }),
          );
        } else {
          res.writeHead(401, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ error: "Invalid pairing credential" }));
        }
      });
      return;
    }

    res.writeHead(404);
    res.end("Not found");
  });

  const wss = new WebSocketServer({ noServer: true });
  server.on("upgrade", (req, socket, head) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname !== "/ws") {
      socket.destroy();
      return;
    }
    if (url.searchParams.get("orchestrationProtocol") !== "2") {
      socket.end("HTTP/1.1 426 Upgrade Required\r\nContent-Length: 0\r\n\r\n");
      return;
    }
    if (!state.authenticated) {
      socket.end("HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n");
      return;
    }
    wss.handleUpgrade(req, socket, head, (ws) => {
      state.activeSockets.add(ws);
      ws.on("close", () => state.activeSockets.delete(ws));
      ws.on("message", (data) => {
        const frame = JSON.parse(data.toString());
        state.receivedFrames.push(frame);

        if (frame._tag === "Ping") {
          ws.send(JSON.stringify({ _tag: "Pong" }));
          return;
        }
        if (frame._tag === "Interrupt") {
          ws.send(
            JSON.stringify({
              _tag: "Exit",
              requestId: frame.requestId,
              exit: { _tag: "Failure", cause: [{ _tag: "Interrupt" }] },
            }),
          );
          return;
        }
        if (frame._tag === "Ack") {
          return;
        }
        if (frame._tag !== "Request") return;

        if (frame.tag === "server.getConfig") {
          ws.send(
            JSON.stringify({
              _tag: "Exit",
              requestId: frame.id,
              exit: {
                _tag: "Success",
                value: {
                  environment: {
                    environmentId: "env-local-test",
                    label: "Test Sail Host",
                    capabilities: { threadStop: true },
                  },
                },
              },
            }),
          );
          return;
        }

        if (frame.tag === "orchestration.subscribeShell") {
          ws.send(
            JSON.stringify({
              _tag: "Chunk",
              requestId: frame.id,
              values: [
                {
                  kind: "snapshot",
                  snapshot: {
                    schemaVersion: 1,
                    snapshotSequence: 5,
                    projects: [
                      { id: "proj-1", title: "Compatibility demo", workspaceRoot: "/tmp/demo" },
                    ],
                    threads: [
                      {
                        id: "thr-1",
                        projectId: "proj-1",
                        title: "Compatibility replay",
                        createdAt: "2026-11-28T19:59:00.000Z",
                        updatedAt: "2026-11-28T20:00:00.000Z",
                      },
                      {
                        id: "thr-2",
                        projectId: "proj-1",
                        title: "Second thread",
                        createdAt: "2026-11-28T19:58:00.000Z",
                        updatedAt: "2026-11-28T19:59:00.000Z",
                      },
                    ],
                    archivedThreads: [],
                  },
                },
                { kind: "synchronized" },
              ],
            }),
          );
          return;
        }

        if (frame.tag === "orchestration.subscribeThread") {
          const { threadId, afterSequence } = frame.payload ?? {};
          if (typeof afterSequence === "number" && afterSequence === 10 && threadId === "thr-1") {
            ws.send(
              JSON.stringify({
                _tag: "Chunk",
                requestId: frame.id,
                values: [state.deltaAfterResume, { kind: "synchronized" }],
              }),
            );
            return;
          }
          const messages = [
            {
              id: "msg-1",
              role: "user",
              text: "Give me a short tour",
              streaming: false,
              createdAt: "2026-11-28T19:59:10.000Z",
              updatedAt: "2026-11-28T19:59:10.000Z",
            },
            {
              id: "msg-2",
              role: "assistant",
              text: "This turn is a replay.",
              streaming: false,
              createdAt: "2026-11-28T19:59:15.000Z",
              updatedAt: "2026-11-28T20:00:00.000Z",
            },
          ];
          ws.send(
            JSON.stringify({
              _tag: "Chunk",
              requestId: frame.id,
              values: [
                {
                  kind: "snapshot",
                  snapshotSequence: 10,
                  projection: makeSnapshot(threadId, 10, messages),
                },
                { kind: "synchronized" },
              ],
            }),
          );
          return;
        }

        if (frame.tag === "orchestration.dispatchCommand") {
          if (!state.scopes.includes("orchestration:operate")) {
            ws.send(
              JSON.stringify({
                _tag: "Exit",
                requestId: frame.id,
                exit: {
                  _tag: "Failure",
                  cause: [
                    {
                      _tag: "Fail",
                      error: {
                        _tag: "EnvironmentAuthorizationError",
                        message: "This connection cannot change threads.",
                        requiredScope: "orchestration:operate",
                        requiredPermission: "orchestration:operate",
                      },
                    },
                  ],
                },
              }),
            );
            return;
          }
          ws.send(
            JSON.stringify({
              _tag: "Exit",
              requestId: frame.id,
              exit: { _tag: "Success", value: { sequence: 12 } },
            }),
          );
        }
      });
    });
  });

  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({ server, wss, port, state, baseUrl: `http://127.0.0.1:${port}` });
    });
  });
}

async function waitForAttr(page, name, expected, timeout = 12_000) {
  try {
    await page.waitForFunction(
      ([attr, val]) => document.documentElement.getAttribute(`data-${attr}`) === val,
      [name, expected],
      { timeout },
    );
  } catch (error) {
    const dataset = await page
      .evaluate(() => ({ ...document.documentElement.dataset }))
      .catch(() => ({}));
    throw new Error(
      `Timed out waiting for data-${name}="${expected}". Current dataset: ${JSON.stringify(dataset)}`,
      { cause: error },
    );
  }
}

async function main() {
  if (!NodeFS.existsSync(NodePath.join(previewDir, "sail_client_bg.wasm"))) {
    throw new Error(
      `Missing WASM build at ${previewDir}. Run native/sail-client/build-web.sh first.`,
    );
  }

  const mock = await startMockProtocolServer();
  const playwright = loadPlaywright();
  const browser = await playwright.chromium.launch({
    headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"],
  });

  try {
    // 1. P02 preview fixture backward compatibility
    {
      const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
      const page = await context.newPage();
      page.on("pageerror", (err) => console.error("PAGEERROR:", err.message));
      page.on("console", (msg) => {
        if (msg.type() === "error") console.error("CONSOLE ERROR:", msg.text());
      });
      await page.goto(`${mock.baseUrl}/gpui/index.html`, { waitUntil: "domcontentloaded" });
      await waitForAttr(page, "status", "ready");
      const hasCanvas = await page.evaluate(() => Boolean(document.querySelector("canvas")));
      NodeAssert.equal(hasCanvas, true, "P02 fixture should render GPUI canvas");
      await context.close();
      console.log("PASS [1/5]: P02 preview fixture compatibility");
    }

    // 2. Browser stream cancellation (`Interrupt`) & thread-switch cancellation
    {
      mock.state.receivedFrames.length = 0;
      const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
      const page = await context.newPage();
      page.on("pageerror", (err) => console.error("PAGEERROR:", err.message));
      page.on("console", (msg) => {
        if (msg.type() === "error") console.error("CONSOLE ERROR:", msg.text());
      });
      await page.goto(`${mock.baseUrl}/gpui/index.html?mode=chat&thread=thr-1`, {
        waitUntil: "domcontentloaded",
      });
      await waitForAttr(page, "status", "ready");
      await waitForAttr(page, "connection", "live");
      await waitForAttr(page, "thread-seq", "10");

      // Explicit stream cancel emits Effect RPC Interrupt for the active streamThread requestId
      const streamReq = mock.state.receivedFrames.find(
        (f) => f._tag === "Request" && f.tag === "orchestration.subscribeThread",
      );
      NodeAssert.ok(streamReq, "Expected initial orchestration.subscribeThread request");

      await page.evaluate(() => window.__sailClient.cancelStream());
      await page.waitForTimeout(250);
      const interruptFrame = mock.state.receivedFrames.find(
        (f) => f._tag === "Interrupt" && f.requestId === streamReq.id,
      );
      NodeAssert.ok(
        interruptFrame,
        `Expected Interrupt frame for requestId=${streamReq.id}, saw: ${JSON.stringify(mock.state.receivedFrames)}`,
      );

      // Verify Ack was emitted for streamed chunks
      const ackFrame = mock.state.receivedFrames.find(
        (f) => f._tag === "Ack" && f.requestId === streamReq.id,
      );
      NodeAssert.ok(ackFrame, "Expected Ack frame for thread stream chunk");

      // Switch threads: new streamThread opens for thr-2 and previous stream is interrupted
      await page.evaluate(() => window.__sailClient.selectThread("thr-2"));
      await page.waitForFunction(
        () =>
          document.documentElement.getAttribute("data-title") === "Second thread" &&
          document.documentElement.getAttribute("data-thread-seq") === "10",
        undefined,
        { timeout: 10_000 },
      );
      const secondStreamReq = mock.state.receivedFrames.find(
        (f) =>
          f._tag === "Request" &&
          f.tag === "orchestration.subscribeThread" &&
          f.payload?.threadId === "thr-2",
      );
      NodeAssert.ok(secondStreamReq, "Expected streamThread for thr-2");
      await context.close();
      console.log("PASS [2/5]: Browser cancellation (Interrupt + Ack + thread switch)");
    }

    // 3. Browser reconnect cursor resume (`afterSequence`) without duplication
    {
      mock.state.receivedFrames.length = 0;
      const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
      const page = await context.newPage();
      page.on("pageerror", (err) => console.error("PAGEERROR:", err.message));
      page.on("console", (msg) => {
        if (msg.type() === "error") console.error("CONSOLE ERROR:", msg.text());
      });
      await page.goto(`${mock.baseUrl}/gpui/index.html?mode=chat&thread=thr-1`, {
        waitUntil: "domcontentloaded",
      });
      await waitForAttr(page, "connection", "live");
      await waitForAttr(page, "thread-seq", "10");
      await waitForAttr(page, "messages", "2");

      // Force socket drop -> stale -> auto-reconnect with afterSequence: 10 -> receives seq 11
      await page.evaluate(() => window.__sailClient.forceDisconnect());
      await waitForAttr(page, "thread-seq", "11", 15_000);
      await waitForAttr(page, "connection", "live");
      await waitForAttr(page, "stale", "false");
      await waitForAttr(page, "messages", "3");

      const resumeReq = mock.state.receivedFrames.find(
        (f) =>
          f._tag === "Request" &&
          f.tag === "orchestration.subscribeThread" &&
          f.payload?.afterSequence === 10,
      );
      NodeAssert.ok(
        resumeReq,
        `Expected reconnect streamThread with afterSequence=10, saw: ${JSON.stringify(
          mock.state.receivedFrames.filter((f) => f.tag === "orchestration.subscribeThread"),
        )}`,
      );
      const lastAssistant = await page.evaluate(() =>
        document.documentElement.getAttribute("data-last-assistant"),
      );
      NodeAssert.equal(lastAssistant, "Resumed cleanly after reconnect.");
      await context.close();
      console.log("PASS [3/5]: Browser reconnect cursor resume (afterSequence=10 -> seq 11)");
    }

    // 4. Read-only scope restriction + server EnvironmentAuthorizationError decoding
    {
      mock.state.receivedFrames.length = 0;
      mock.state.scopes = ["orchestration:read"];
      const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
      const page = await context.newPage();
      page.on("pageerror", (err) => console.error("PAGEERROR:", err.message));
      page.on("console", (msg) => {
        if (msg.type() === "error") console.error("CONSOLE ERROR:", msg.text());
      });
      await page.goto(`${mock.baseUrl}/gpui/index.html?mode=chat&thread=thr-1`, {
        waitUntil: "domcontentloaded",
      });
      await waitForAttr(page, "connection", "live");
      await waitForAttr(page, "read-only", "true");
      await waitForAttr(page, "can-operate", "false");

      // Typing & pressing Enter in read-only mode must NOT dispatch a command
      await page.keyboard.type("draft while read only");
      await page.keyboard.press("Enter");
      await page.waitForTimeout(250);
      const dispatchedByUi = mock.state.receivedFrames.filter(
        (f) => f._tag === "Request" && f.tag === "orchestration.dispatchCommand",
      );
      NodeAssert.equal(dispatchedByUi.length, 0, "Read-only composer must not dispatch commands");
      await waitForAttr(page, "error-banner", "This connection cannot change threads.");

      // Direct protocol probe verifies server EnvironmentAuthorizationError denial decodes cleanly
      await page.evaluate(() => window.__sailClient.sendMessageProbe("thr-1", "blocked probe"));
      await page.waitForFunction(
        () =>
          document.documentElement.getAttribute("data-error-banner") ===
          "This connection cannot change threads.",
        undefined,
        { timeout: 10_000 },
      );
      const dispatchedByProbe = mock.state.receivedFrames.filter(
        (f) => f._tag === "Request" && f.tag === "orchestration.dispatchCommand",
      );
      NodeAssert.equal(dispatchedByProbe.length, 1, "Expected read-only server denial probe RPC");
      await context.close();
      console.log("PASS [4/5]: Read-only composer block & server EnvironmentAuthorizationError");
    }

    // 5. Session revocation -> relink screen -> /api/auth/browser-session exchange -> live
    {
      mock.state.receivedFrames.length = 0;
      mock.state.browserSessions.length = 0;
      mock.state.authenticated = true;
      mock.state.scopes = ["orchestration:read", "orchestration:operate"];
      const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
      const page = await context.newPage();
      page.on("pageerror", (err) => console.error("PAGEERROR:", err.message));
      page.on("console", (msg) => {
        if (msg.type() === "error") console.error("CONSOLE ERROR:", msg.text());
      });
      await page.goto(`${mock.baseUrl}/gpui/index.html?mode=chat&thread=thr-1`, {
        waitUntil: "domcontentloaded",
      });
      await waitForAttr(page, "connection", "live");

      // Server revokes the session and closes active sockets
      mock.state.authenticated = false;
      for (const ws of mock.state.activeSockets) {
        ws.close(1008, "session revoked");
      }
      await waitForAttr(page, "connection", "revoked");

      // Submit fresh pairing credential -> browser-session exchange -> live again
      await page.evaluate(() => window.__sailClient.submitCredential("fresh-pair-cred"));
      await waitForAttr(page, "connection", "live");
      await waitForAttr(page, "can-operate", "true");
      NodeAssert.equal(mock.state.browserSessions.length, 1);
      NodeAssert.equal(mock.state.browserSessions[0].credential, "fresh-pair-cred");
      await context.close();
      console.log("PASS [5/5]: Session revocation -> relink -> /api/auth/browser-session recovery");
    }

    console.log("ALL 5 BROWSER UNIT CHECKS PASSED");
  } finally {
    await browser.close();
    mock.wss.close();
    mock.server.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
