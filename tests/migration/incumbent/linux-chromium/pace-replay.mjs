import * as NodeChildProcess from "node:child_process";
import * as NodeReadline from "node:readline";

const [replay] = process.argv.slice(2);
const child = NodeChildProcess.spawn(process.execPath, [replay], {
  stdio: ["pipe", "pipe", "inherit"],
});
const client = NodeReadline.createInterface({ input: process.stdin });
const agent = NodeReadline.createInterface({ input: child.stdout });
const prompts = new Map();

client.on("line", (line) => {
  const message = JSON.parse(line);
  if (message.method === "session/prompt") prompts.set(message.id, performance.now());
  child.stdin.write(line + "\n");
});

agent.on("line", (line) => {
  const message = JSON.parse(line);
  const started = prompts.get(message.id);
  if (started !== undefined && message.result?.stopReason === "end_turn") {
    prompts.delete(message.id);
    // Sail rounds elapsed labels to whole seconds beyond ten seconds.
    setTimeout(() => process.stdout.write(line + "\n"), 11_750 - (performance.now() - started));
    return;
  }
  process.stdout.write(line + "\n");
});

function stopChild() {
  child.kill();
}

client.on("close", stopChild);
process.on("SIGTERM", stopChild);
process.on("SIGINT", stopChild);
child.on("exit", (status) => process.exit(status ?? 0));
