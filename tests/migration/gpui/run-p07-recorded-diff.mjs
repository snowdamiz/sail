import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";
import * as NodeURL from "node:url";
import * as NodeUtil from "node:util";

const { values: args } = NodeUtil.parseArgs({
  options: {
    server: { type: "string" },
    incumbent: { type: "string" },
    environment: { type: "string" },
    thread: { type: "string" },
    file: { type: "string" },
    native: { type: "string" },
    driver: { type: "string" },
    out: { type: "string" },
    reference: { type: "string" },
    spec: { type: "string" },
    python: { type: "string", default: "python3" },
  },
});
for (const name of [
  "server",
  "incumbent",
  "environment",
  "thread",
  "file",
  "native",
  "driver",
  "out",
  "reference",
  "spec",
]) {
  NodeAssert.ok(args[name], `Missing --${name}`);
}
NodeAssert.ok(
  process.env.SAIL_ACCESS_TOKEN,
  "Supply the isolated fixture session in SAIL_ACCESS_TOKEN",
);
NodeAssert.ok(
  ["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.server).hostname),
  "Use an isolated loopback fixture server",
);

const output = NodePath.resolve(args.out);
NodeFS.mkdirSync(output, { recursive: false });
const events = NodePath.join(output, "events.ndjson");
const child = NodeChildProcess.spawn(
  NodePath.resolve(args.driver),
  [
    NodePath.resolve(args.native),
    "--server",
    args.server,
    "--incumbent",
    args.incumbent,
    "--environment",
    args.environment,
    "--thread",
    args.thread,
    "--theme",
    "dark",
    "--locale",
    "en",
    "--window-size",
    "1100x780",
    "--state-dir",
    NodePath.join(output, "state"),
    "--experimental-recorded-diff",
  ],
  { env: { ...process.env, SAIL_EVENTS_LOG: events }, stdio: ["pipe", "pipe", "inherit"] },
);

const messages = [];
let pending;
let exited;
NodeReadline.createInterface({ input: child.stdout }).on("line", (line) => {
  const message = JSON.parse(line);
  if (pending) {
    const resolve = pending;
    pending = undefined;
    resolve(message);
  } else messages.push(message);
});
child.on("exit", (code) => {
  exited = code ?? -1;
  if (pending) pending({ ok: false, error: `Driver exited ${exited}` });
});
function next() {
  if (messages.length) return Promise.resolve(messages.shift());
  if (exited !== undefined) return Promise.reject(new Error(`Driver exited ${exited}`));
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      pending = undefined;
      reject(new Error("Driver response timed out"));
    }, 20_000);
    pending = (value) => {
      clearTimeout(timer);
      resolve(value);
    };
  });
}
async function command(request) {
  child.stdin.write(`${JSON.stringify(request)}\n`);
  const reply = await next();
  NodeAssert.ok(reply.ok, `${request.cmd}: ${reply.error ?? "failed"}`);
  return reply;
}
async function waitFor(fn, description) {
  const deadline = Date.now() + 15_000;
  do {
    const result = await fn();
    if (result) return result;
    await new Promise((resolve) => setTimeout(resolve, 100));
  } while (Date.now() < deadline);
  throw new Error(`Timed out waiting for ${description}`);
}
const nodes = async () => (await command({ cmd: "ax_dump" })).nodes;
const waitForButton = (name) =>
  waitFor(async () => (await nodes()).some((node) => node.title === name), name);
const click = (name, exact = false) => command({ cmd: "click_ax", name, exact, timeoutMs: 6000 });
async function capture(name) {
  await command({ cmd: "move_mouse", x: 1050, y: 700 });
  const picture = await command({
    cmd: "capture",
    path: NodePath.join(output, `gpui-tool-call-${name}.png`),
  });
  NodeAssert.equal(picture.width, 2200);
  NodeAssert.equal(picture.height, 1560);
}

try {
  NodeAssert.ok((await next()).ready, "Native fixture did not start");
  await waitFor(() => {
    try {
      const rows = NodeFS.readFileSync(events, "utf8").trim().split("\n");
      const state = JSON.parse(rows.at(-1));
      return (
        state.connection === "live" && state.threadId === args.thread && state.timelineCount > 0
      );
    } catch {
      return false;
    }
  }, "live selected thread");
  await command({ cmd: "resize", width: 1100, height: 780 });
  await command({ cmd: "scroll", x: 600, y: 250, delta: 1500 });
  await click("Worked for");
  await waitForButton(`Diff ${args.file}`);
  await click(`Diff ${args.file}`, true);
  await waitForButton("Open diff");
  await click("Open diff", true);
  await waitForButton(`Expand ${args.file}`);
  await capture("collapsed");
  await click(`Expand ${args.file}`, true);
  await waitForButton(`Collapse ${args.file}`);
  await capture("expanded");
  await click(`Collapse ${args.file}`, true);
  await waitForButton(`Expand ${args.file}`);
  await capture("recollapsed");
  await click("Toggle right panel", true);
  await waitFor(
    async () => !(await nodes()).some((node) => node.title === `Expand ${args.file}`),
    "closed panel",
  );
  console.log("PASS: open, load recorded diff, expand, collapse, close");
} finally {
  if (exited === undefined) await command({ cmd: "quit" });
  child.stdin.end();
}

const compare = NodeURL.fileURLToPath(new URL("./region-parity.py", import.meta.url));
let parity = true;
for (const { state, reference, candidate } of [
  ...["collapsed", "expanded"].map((state) => ({
    state,
    reference: NodePath.resolve(args.reference, `electron-tool-call-${state}.png`),
    candidate: NodePath.join(output, `gpui-tool-call-${state}.png`),
  })),
  {
    state: "repeatability",
    reference: NodePath.join(output, "gpui-tool-call-collapsed.png"),
    candidate: NodePath.join(output, "gpui-tool-call-recollapsed.png"),
  },
]) {
  const result = NodeChildProcess.spawnSync(
    args.python,
    [
      compare,
      reference,
      candidate,
      "--spec",
      NodePath.resolve(args.spec),
      "--out",
      NodePath.join(output, `${state}-audit`),
    ],
    { stdio: "inherit" },
  );
  if (result.status !== 0) parity = false;
}
if (!parity) process.exitCode = 1;
