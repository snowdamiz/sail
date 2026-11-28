import * as NodeAssert from "node:assert/strict";
import * as NodeCrypto from "node:crypto";
import { parseWireFrame, startLoopbackWireProxy } from "./loopback-wire-proxy.mjs";

const [upstreamPortText, threadId, mode] = process.argv.slice(2);
const upstreamPort = Number(upstreamPortText);
NodeAssert.ok(Number.isInteger(upstreamPort) && upstreamPort > 0 && upstreamPort <= 65535);
NodeAssert.ok(threadId, "Pass the empty Replay fixture thread ID");
NodeAssert.ok(mode === undefined || mode === "--hold");

let connectionCount = 0;
let original;
let acceptedReceipt;
let replayed = false;
let writingRetry = false;
let held = false;
let blockedAttempts = 0;
let openedThrough;
const upgradesAfterRestore = new WeakSet();
function report(event) {
  process.stdout.write(`${JSON.stringify(event)}\n`);
}

startLoopbackWireProxy({
  port: 0,
  upstreamPort,
  onHttp(request, response, url, forward) {
    if (mode !== "--hold" || !url.pathname.startsWith("/__send_once/")) {
      forward();
      return;
    }
    const status = {
      held,
      blockedAttempts,
      receiptDropped: acceptedReceipt !== undefined,
      receiptDelivered: replayed,
    };
    if (request.method === "GET" && url.pathname === "/__send_once/status") {
      response.writeHead(200, { "Content-Type": "application/json", "Cache-Control": "no-store" });
      response.end(JSON.stringify(status));
    } else if (
      request.method === "POST" &&
      url.pathname === "/__send_once/restore" &&
      held &&
      blockedAttempts > 0
    ) {
      held = false;
      openedThrough = connectionCount;
      report({ event: "restored", blockedAttempts, openedThrough });
      response.writeHead(200, { "Content-Type": "application/json", "Cache-Control": "no-store" });
      response.end(JSON.stringify({ ...status, held }));
    } else {
      response.writeHead(409);
      response.end();
    }
  },
  allowUpgrade(request) {
    if (!held) {
      if (openedThrough !== undefined) upgradesAfterRestore.add(request);
      return true;
    }
    if (request.headers.cookie === original.cookie) blockedAttempts++;
    return false;
  },
  onSocket(browser, request) {
    const connection = ++connectionCount;
    let requestId;
    return {
      toServer(data, binary, forward) {
        const frame = parseWireFrame(data, binary);
        if (
          frame?._tag === "Request" &&
          frame.tag === "orchestration.dispatchCommand" &&
          ((original && frame.payload?.commandId === original.command.commandId) ||
            (frame.payload?.type === "message.dispatch" && frame.payload.threadId === threadId))
        ) {
          NodeAssert.ok(
            typeof frame.id === "string" || typeof frame.id === "number",
            "Expected a wire request ID for the send",
          );
          NodeAssert.ok(typeof frame.payload.commandId === "string" && frame.payload.commandId);
          NodeAssert.equal(requestId, undefined, "Expected one send per connection");
          if (original) {
            NodeAssert.ok(acceptedReceipt, "Expected acceptance before retry");
            NodeAssert.equal(replayed, false, "Expected a single retry");
            NodeAssert.notEqual(connection, original.connection, "Expected a new connection");
            if (mode === "--hold") {
              NodeAssert.ok(
                upgradesAfterRestore.has(request) && request.headers.cookie === original.cookie,
                "Expected a fresh upgrade from the original browser cookie after restore",
              );
            }
            NodeAssert.deepEqual(frame.payload, original.command, "Retry changed the command");
          } else {
            const cookie = request.headers.cookie;
            NodeAssert.ok(mode !== "--hold" || (typeof cookie === "string" && cookie.length > 0));
            original = { connection, command: frame.payload, cookie };
          }
          requestId = String(frame.id);
          report({
            event: "send",
            connection,
            requestId,
            commandId: frame.payload.commandId,
            commandSha256: NodeCrypto.createHash("sha256")
              .update(JSON.stringify(frame.payload))
              .digest("hex"),
          });
        }
        forward();
      },
      toClient(data, binary, forward) {
        const frame = parseWireFrame(data, binary);
        if (
          requestId === undefined ||
          frame?._tag !== "Exit" ||
          String(frame.requestId) !== requestId
        ) {
          forward();
          return;
        }
        NodeAssert.equal(frame.exit?._tag, "Success", "Expected the server to accept the send");
        const receipt = frame.exit.value;
        NodeAssert.ok(Number.isSafeInteger(receipt?.sequence) && receipt.sequence > 0);
        NodeAssert.deepEqual(receipt, { sequence: receipt.sequence });
        if (connection === original.connection) {
          NodeAssert.equal(acceptedReceipt, undefined, "Expected one original receipt");
          acceptedReceipt = receipt;
          report({ event: "receipt-dropped", connection, requestId, receipt });
          held = mode === "--hold";
          browser.terminate();
          return;
        }
        NodeAssert.equal(replayed, false, "Expected one replayed receipt");
        NodeAssert.equal(writingRetry, false, "Expected one retry receipt write");
        NodeAssert.deepEqual(receipt, acceptedReceipt, "Retry returned a different receipt");
        writingRetry = true;
        forward(() => {
          replayed = true;
          report({ event: "receipt-delivered", connection, requestId, receipt });
        });
      },
    };
  },
});
