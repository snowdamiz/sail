import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeReadline from "node:readline";

const [replay, receipt] = process.argv.slice(2);
const child = NodeChildProcess.spawn(process.execPath, [replay], {
  stdio: ["pipe", "pipe", "inherit"],
});
const client = NodeReadline.createInterface({ input: process.stdin });
const agent = NodeReadline.createInterface({ input: child.stdout });
const chunks = [];
let promptId;
let held = false;
let cancelled = false;

client.on("line", (line) => {
  const message = JSON.parse(line);
  if (message.method === "session/prompt") {
    if (promptId !== undefined) throw new Error("Use one Replay prompt per hold fixture");
    promptId = message.id;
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
  if (held && message.method === "session/update") return;
  if (!held && update?.sessionUpdate === "agent_message_chunk") {
    chunks.push(update.content.text);
    if (chunks.length === 2) {
      if (!child.kill("SIGSTOP")) throw new Error("Could not hold the owned Replay process");
      held = true;
    }
  }
  if (held && message.id === promptId && message.result?.stopReason !== undefined) {
    NodeFS.writeFileSync(
      receipt,
      JSON.stringify({ chunks, cancelled, stopReason: message.result.stopReason }) + "\n",
    );
  }
  process.stdout.write(line + "\n");
});

function stopChild() {
  if (held) child.kill("SIGCONT");
  child.kill();
}

client.on("close", stopChild);
process.on("SIGTERM", stopChild);
process.on("SIGINT", stopChild);
child.on("exit", (status) => process.exit(status ?? 0));
