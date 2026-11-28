import * as NodeChildProcess from "node:child_process";
import * as NodeEvents from "node:events";
import * as NodeHttp from "node:http";
import * as NodeModule from "node:module";
import * as NodeReadline from "node:readline";
import * as NodeURL from "node:url";
import { expect, it } from "vite-plus/test";

const serverRequire = NodeModule.createRequire(
  new URL("../../../apps/server/package.json", import.meta.url),
);
const { WebSocketServer } = NodeModule.createRequire(
  serverRequire.resolve("@effect/platform-node/NodeSocket"),
)("ws");
const host = "127.0.0.1";

async function withGate(mode, verify) {
  const server = NodeHttp.createServer();
  const upstream = new WebSocketServer({ server });
  const received = [];
  upstream.on("connection", (socket) => {
    socket.on("message", (data) => {
      const request = JSON.parse(data.toString());
      received.push(request.payload.threadId);
      socket.send(
        JSON.stringify({
          _tag: "Exit",
          requestId: request.id,
          exit: { _tag: "Success", value: { sequence: 9 } },
        }),
      );
    });
  });
  server.listen(0, host);
  const signal = AbortSignal.timeout(5_000);
  await NodeEvents.once(server, "listening", { signal });
  const gate = NodeChildProcess.spawn(
    process.execPath,
    [
      NodeURL.fileURLToPath(new URL("./send-once-gate.mjs", import.meta.url)),
      String(server.address().port),
      "fixture-thread",
      ...mode,
    ],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  const closed = NodeEvents.once(gate, "close");
  const lines = NodeReadline.createInterface({ input: gate.stdout });
  let stderr = "";
  gate.stderr.on("data", (data) => {
    stderr += data.toString();
  });
  const clients = [];
  try {
    const [line] = await NodeEvents.once(lines, "line", { signal });
    const port = Number(line.split(":").at(-1));
    expect(port).toBeGreaterThan(0);
    function browser(cookie) {
      const socket = new WebSocket(`ws://${host}:${port}/ws`, { headers: { cookie } });
      clients.push(socket);
      return socket;
    }
    const error = await verify({ browser, signal, origin: `http://${host}:${port}` });
    expect(await closed).toEqual([1, null]);
    expect(stderr).toContain(error);
    expect(received).toEqual(["fixture-thread"]);
  } finally {
    for (const socket of clients) socket.close();
    lines.close();
    if (gate.exitCode === null) gate.kill();
    await closed;
    for (const socket of upstream.clients) socket.terminate();
    upstream.close();
    server.close();
  }
}

async function sendUntilClose(socket, id, threadId, signal) {
  const disconnected = NodeEvents.once(socket, "close", { signal });
  socket.send(
    JSON.stringify({
      _tag: "Request",
      id,
      tag: "orchestration.dispatchCommand",
      payload: { type: "message.dispatch", threadId, commandId: "tracked", text: "fixture" },
    }),
  );
  await disconnected;
}

it("rejects a retry that reuses the tracked command ID on a different thread", async () => {
  await withGate([], async ({ browser, signal }) => {
    for (const [id, threadId] of [
      [7, "fixture-thread"],
      [8, "other-thread"],
    ]) {
      const socket = browser("fixture=paired");
      await NodeEvents.once(socket, "open", { signal });
      await sendUntilClose(socket, id, threadId, signal);
    }
    return "Retry changed the command";
  });
});

it("counts only the original cookie and rejects a retry on a preopened connection", async () => {
  await withGate(["--hold"], async ({ browser, signal, origin }) => {
    const original = browser("fixture=paired");
    await NodeEvents.once(original, "open", { signal });
    const early = browser("fixture=paired");
    await NodeEvents.once(early, "open", { signal });
    await sendUntilClose(original, 7, "fixture-thread", signal);

    async function refused(cookie) {
      const status = await new Promise((resolve, reject) => {
        const request = NodeHttp.request(origin + "/ws", {
          headers: { connection: "Upgrade", upgrade: "websocket", cookie },
          signal,
        });
        request.once("response", (response) => {
          response.resume();
          resolve(response.statusCode);
        });
        request.once("upgrade", (_, socket) => {
          socket.destroy();
          reject(new Error("The held gate admitted an upgrade"));
        });
        request.once("error", reject);
        request.end();
      });
      expect(status).toBe(503);
    }

    await refused("fixture=unrelated");
    const restore = () => fetch(origin + "/__send_once/restore", { method: "POST", signal });
    expect((await restore()).status).toBe(409);

    await refused("fixture=paired");
    expect((await restore()).status).toBe(200);
    await sendUntilClose(early, 8, "fixture-thread", signal);
    return "Expected a fresh upgrade from the original browser cookie after restore";
  });
});
