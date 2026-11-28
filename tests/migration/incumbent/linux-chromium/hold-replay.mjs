import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";

const [replay, receipt, resumeMarker, followUp] = process.argv.slice(2);
const child = NodeChildProcess.spawn(process.execPath, [replay], {
  stdio: ["pipe", "pipe", "inherit"],
});
const client = NodeReadline.createInterface({ input: process.stdin });
const agent = NodeReadline.createInterface({ input: child.stdout });
const chunks = [];
const waiting = [];
let promptId;
let held = false;
let cancelled = false;
let watcher;
let finished = false;

function resumeIfRequested() {
  if (!held || !NodeFS.existsSync(resumeMarker) || cancelled) return;
  watcher.close();
  held = false;
  for (const line of waiting.splice(0)) process.stdout.write(line + "\n");
  child.kill("SIGCONT");
}

client.on("line", (line) => {
  const message = JSON.parse(line);
  if (message.method === "session/prompt") {
    if (promptId === undefined) promptId = message.id;
    else if (followUp !== "--follow-up" || !finished) {
      throw new Error("Use one Replay prompt before the hold fixture finishes");
    }
  }
  child.stdin.write(line + "\n");
  if (held && message.method === "session/cancel") {
    cancelled = true;
    child.kill("SIGCONT");
  }
});

agent.on("line", (line) => {
  const message = JSON.parse(line);
  const update = message.params?.update;
  if (held && message.method === "session/update") {
    if (resumeMarker && !cancelled) waiting.push(line);
    return;
  }
  if (chunks.length < 2 && update?.sessionUpdate === "agent_message_chunk") {
    chunks.push(update.content.text);
    if (chunks.length === 2) {
      if (!child.kill("SIGSTOP")) throw new Error("Could not hold the owned Replay process");
      held = true;
      if (resumeMarker) {
        watcher = NodeFS.watch(NodePath.dirname(resumeMarker), resumeIfRequested);
        resumeIfRequested();
      }
    }
  }
  if (chunks.length === 2 && message.id === promptId && message.result?.stopReason !== undefined) {
    finished = true;
    NodeFS.writeFileSync(
      receipt,
      JSON.stringify({ chunks, cancelled, stopReason: message.result.stopReason }) + "\n",
    );
  }
  process.stdout.write(line + "\n");
});

function stopChild() {
  watcher?.close();
  if (held) child.kill("SIGCONT");
  child.kill();
}

client.on("close", stopChild);
process.on("SIGTERM", stopChild);
process.on("SIGINT", stopChild);
child.on("exit", (status) => process.exit(status ?? 0));
