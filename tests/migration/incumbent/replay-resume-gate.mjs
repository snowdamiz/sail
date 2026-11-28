import * as NodeAssert from "node:assert/strict";
import { parseWireFrame, startLoopbackWireProxy } from "./loopback-wire-proxy.mjs";

const [upstreamPortText, threadId] = process.argv.slice(2);
const upstreamPort = Number(upstreamPortText);
NodeAssert.ok(Number.isInteger(upstreamPort) && upstreamPort > 0 && upstreamPort <= 65535);
NodeAssert.ok(threadId);

const subscribe = "orchestration.subscribeThread";
let connections = 0;
let live;
let cut;
let resumed;
let held = false;
let blockedAttempts = 0;
let httpSnapshotsAfterCut = 0;
let rpcProjectionReadsAfterCut = 0;
let openedThrough;
const upgradesAfterRestore = new WeakSet();

function captureEvent(record) {
  const event = record.event;
  const result = { sequence: record.sequence, type: event.type };
  if (event.type === "message.updated") {
    const { id, role, text, streaming } = event.payload;
    result.message = { id, role, text, streaming, runId: event.runId };
  } else if (event.type === "run.updated") {
    result.run = { id: event.payload.id, status: event.payload.status };
  }
  return result;
}

function respond(response, status, body) {
  response.writeHead(status, { "Content-Type": "application/json", "Cache-Control": "no-store" });
  response.end(JSON.stringify(body));
}

startLoopbackWireProxy({
  port: 0,
  upstreamPort,
  onHttp(request, response, url, forward) {
    const threadRoute = url.pathname.match(/^\/api\/orchestration\/threads\/([^/]+)(?:\/|$)/);
    if (cut && threadRoute && decodeURIComponent(threadRoute[1]) === threadId) {
      httpSnapshotsAfterCut++;
      respond(response, 409, { error: "The fixture requires replay from the acknowledged cursor" });
      return;
    }
    if (url.pathname === "/__replay_resume/status" && request.method === "GET") {
      respond(response, 200, {
        held,
        blockedAttempts,
        openedThrough: openedThrough ?? null,
        cut: cut ?? null,
        resumed: resumed ?? null,
        httpSnapshotsAfterCut,
        rpcProjectionReadsAfterCut,
      });
      return;
    }
    if (url.pathname === "/__replay_resume/cut" && request.method === "POST") {
      if (
        cut ||
        !live ||
        !live.partial ||
        !live.acknowledged ||
        live.acknowledged !== live.cursor
      ) {
        respond(response, 409, { error: "Acknowledge the visible streamed update before cutting" });
        return;
      }
      cut = { connection: live.connection, sequence: live.acknowledged, partial: live.partial };
      held = true;
      live.browser.terminate();
      respond(response, 200, cut);
      return;
    }
    if (url.pathname === "/__replay_resume/restore" && request.method === "POST") {
      if (!held || blockedAttempts === 0) {
        respond(response, 409, { error: "Hold at least one attempted reconnect before restoring" });
        return;
      }
      held = false;
      openedThrough = connections;
      respond(response, 200, { blockedAttempts, openedThrough });
      return;
    }
    forward();
  },
  allowUpgrade(request) {
    if (!held) {
      if (openedThrough !== undefined) upgradesAfterRestore.add(request);
      return true;
    }
    if (request.headers.cookie === live.cookie) blockedAttempts++;
    return false;
  },
  onSocket(browser, request) {
    const connection = ++connections;
    let stream;
    const pending = [];
    return {
      toServer(data, binary, forward) {
        const frame = parseWireFrame(data, binary);
        if (
          cut &&
          frame?._tag === "Request" &&
          frame.payload?.threadId === threadId &&
          (frame.tag === "orchestration.getThreadProjection" ||
            frame.tag === "orchestration.getTurnItem")
        ) {
          rpcProjectionReadsAfterCut++;
          return;
        }
        if (
          frame?._tag === "Request" &&
          frame.tag === subscribe &&
          frame.payload.threadId === threadId
        ) {
          NodeAssert.equal(stream, undefined, "Expected one target subscription per connection");
          const cursor = frame.payload.afterSequence ?? 0;
          NodeAssert.ok(Number.isSafeInteger(cursor) && cursor >= 0);
          NodeAssert.equal(frame.payload.requestCompletionMarker, true);
          const cookie = request.headers.cookie;
          NodeAssert.ok(typeof cookie === "string" && cookie.length > 0);
          stream = { id: String(frame.id), cursor, connection, browser, cookie, acknowledged: 0 };
          if (cut) {
            NodeAssert.equal(held, false);
            NodeAssert.equal(resumed, undefined, "Expected one resumed subscription");
            NodeAssert.notEqual(connection, cut.connection);
            NodeAssert.ok(upgradesAfterRestore.has(request) && cookie === live.cookie);
            NodeAssert.equal(
              cursor,
              cut.sequence,
              "The browser must resume its acknowledged cursor",
            );
            resumed = {
              connection,
              afterSequence: cursor,
              requestCompletionMarker: true,
              events: [],
              postSynchronization: [],
            };
          } else {
            live = stream;
          }
        }
        if (stream && frame?._tag === "Ack" && String(frame.requestId) === stream.id) {
          const acknowledged = pending.shift();
          NodeAssert.ok(acknowledged, "Unexpected target chunk acknowledgement");
          stream.acknowledged = acknowledged.sequence;
          if (resumed?.connection === connection && acknowledged.marker) {
            resumed.acknowledgedThrough = acknowledged.sequence;
          }
        }
        forward();
      },
      toClient(data, binary, forward) {
        const frame = parseWireFrame(data, binary);
        if (stream && frame?._tag === "Chunk" && String(frame.requestId) === stream.id) {
          const replay = resumed?.connection === connection ? resumed : undefined;
          let marker = false;
          for (const record of frame.values) {
            if (record.kind === "snapshot") {
              NodeAssert.equal(replay, undefined, "A resumed subscription replaced the projection");
              stream.cursor = record.snapshotSequence;
            } else if (record.kind === "synchronized") {
              marker = true;
              if (replay) {
                NodeAssert.equal(
                  replay.synchronizedThrough,
                  undefined,
                  "Duplicate synchronization marker",
                );
                replay.synchronizedThrough = stream.cursor;
              }
            } else if (record.kind === "event") {
              NodeAssert.equal(record.event.threadId, threadId);
              NodeAssert.ok(
                Number.isSafeInteger(record.sequence) && record.sequence > stream.cursor,
              );
              stream.cursor = record.sequence;
              const event = captureEvent(record);
              if (replay) {
                if (replay.synchronizedThrough === undefined) {
                  replay.events.push(event);
                } else {
                  replay.postSynchronization.push({ sequence: event.sequence, type: event.type });
                  if (event.type !== "thread.visit-recorded") return;
                }
              } else if (event.message?.role === "assistant" && event.message.streaming) {
                stream.partial = { sequence: event.sequence, ...event.message };
              }
            }
          }
          pending.push({ sequence: stream.cursor, marker });
        }
        forward();
      },
    };
  },
});
