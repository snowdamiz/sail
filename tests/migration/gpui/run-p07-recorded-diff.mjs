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
    "exercise-selection": { type: "boolean", default: false },
    "exercise-copy-path": { type: "boolean", default: false },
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
let driverReady = false;
child.stdin.on("error", (error) => {
  if (error.code !== "EPIPE") console.error("Driver input failed:", error.message);
});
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
  if (request.cmd === "click_ax") {
    NodeFS.appendFileSync(
      NodePath.join(output, "interaction-trace.ndjson"),
      `${JSON.stringify({ name: request.name, ok: reply.ok, x: reply.x, y: reply.y, error: reply.error })}\n`,
    );
  }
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
  const path = NodePath.join(output, `gpui-tool-call-${name}.png`);
  let previous;
  for (let attempt = 0; attempt < 5; attempt += 1) {
    const picture = await command({ cmd: "capture", path });
    NodeAssert.equal(picture.width, 2200);
    NodeAssert.equal(picture.height, 1560);
    const current = NodeFS.readFileSync(path);
    if (previous?.equals(current)) {
      if (name === "selected")
        NodeFS.writeFileSync(
          NodePath.join(output, "gpui-tool-call-selected-previous.png"),
          previous,
        );
      return;
    }
    previous = current;
  }
  throw new Error(`${name}: native pixels did not settle across consecutive captures`);
}

let interactionError;
try {
  const startup = await next();
  NodeAssert.ok(startup.ready, startup.error ?? "Native fixture did not start");
  driverReady = true;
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
  await click("Toggle sidebar", true);
  await waitForButton("Expand sidebar");
  await click("Expand sidebar", true);
  await waitForButton("Toggle sidebar");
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
  if (args["exercise-copy-path"]) {
    await command({ cmd: "move_mouse", x: 740, y: 108 });
    await command({ cmd: "capture", path: NodePath.join(output, "copy-header-hover.png") });
    await command({
      cmd: "click_ax",
      name: "Copy file path",
      exact: true,
      expectClipboard: args.file,
    });
    await waitForButton(`Collapse ${args.file}`);
    await capture("copy-cleared");
  }
  if (args["exercise-selection"]) {
    await command({ cmd: "drag_pointer", x: 629, y: 154, toX: 629, toY: 214 });
    await capture("selected");
    NodeAssert.ok(
      !NodeFS.readFileSync(NodePath.join(output, "gpui-tool-call-selected.png")).equals(
        NodeFS.readFileSync(NodePath.join(output, "gpui-tool-call-expanded.png")),
      ),
      "Selection did not change the rendered diff",
    );
    for (let index = 0; index < 2; index++)
      await command({ cmd: "drag_pointer", x: 629, y: 154, toX: 629, toY: 154 });
    await capture("selection-cleared");
  }
  await click("Split diff view", true);
  await capture("split");
  await click("Stacked diff view", true);
  await click("Disable diff line wrapping", true);
  await waitForButton("Enable diff line wrapping");
  await capture("nowrap");
  await click("Enable diff line wrapping", true);
  await waitForButton("Disable diff line wrapping");
  await click("Show whitespace changes", true);
  await waitForButton("Hide whitespace changes");
  await capture("whitespace");
  await click("Hide whitespace changes", true);
  await waitForButton("Show whitespace changes");
  await click("Show file tree", true);
  await waitForButton("Hide file tree");
  await waitForButton(args.file);
  await capture("tree");
  if (args.file.includes("/")) {
    await click("Collapse all folders", true);
    await waitForButton("Expand all folders");
    await waitFor(
      async () => !(await nodes()).some((node) => node.title === args.file),
      "collapsed tree hides the file",
    );
    await capture("tree-collapsed");
    await click("Expand all folders", true);
    await waitForButton("Collapse all folders");
    await waitForButton(args.file);
    await capture("tree-reopened");
  }
  await click(args.file, true);
  await waitForButton(`Collapse ${args.file}`);
  await click("Hide file tree", true);
  await waitForButton("Show file tree");
  await click("Maximize panel", true);
  await waitForButton("Restore panel size");
  await capture("maximized");
  await click("Restore panel size", true);
  await waitForButton("Maximize panel");
  await click("Diff scope: Tool call", true);
  await waitForButton("Tool call");
  await capture("scope-menu");
  await click("Tool call", true);
  await waitFor(
    async () => !(await nodes()).some((node) => node.title === "Tool call"),
    "closed diff scope menu",
  );
  await waitForButton(`Collapse ${args.file}`);
  await capture("expanded-restored");
  await click("Collapse all files", true);
  await waitForButton(`Expand ${args.file}`);
  await waitForButton("Expand all files");
  await click("Expand all files", true);
  await waitForButton(`Collapse ${args.file}`);
  await click("Collapse all files", true);
  await waitForButton(`Expand ${args.file}`);
  await capture("recollapsed");
  await click("Toggle right panel", true);
  await waitFor(
    async () => !(await nodes()).some((node) => node.title === `Expand ${args.file}`),
    "closed panel",
  );
  console.log(
    "PASS: recorded diff open, load, file and bulk expansion, split, wrap, whitespace, tree, maximize, scope and close",
  );
} catch (error) {
  interactionError = error;
  console.error(error);
  if (driverReady && exited === undefined) {
    try {
      NodeFS.writeFileSync(
        NodePath.join(output, "failed-interaction-ax.json"),
        JSON.stringify(await nodes(), null, 2),
      );
      await capture("failed-interaction");
    } catch (diagnosticError) {
      console.error("Could not capture failed interaction:", diagnosticError);
    }
  }
} finally {
  if (driverReady && exited === undefined) await command({ cmd: "quit" });
  child.stdin.end();
}

const compare = NodeURL.fileURLToPath(new URL("./region-parity.py", import.meta.url));
let parity = !interactionError;
for (const { state, reference, candidate } of [
  ...[
    "collapsed",
    "expanded",
    "split",
    "nowrap",
    "whitespace",
    "tree",
    ...(args.file.includes("/") ? ["tree-collapsed", "tree-reopened"] : []),
    "maximized",
    "scope-menu",
  ].map((state) => ({
    state,
    reference: NodePath.resolve(args.reference, `electron-tool-call-${state}.png`),
    candidate: NodePath.join(output, `gpui-tool-call-${state}.png`),
  })),
  ...(args.file.includes("/")
    ? [
        {
          state: "tree-repeatability",
          reference: NodePath.join(output, "gpui-tool-call-tree.png"),
          candidate: NodePath.join(output, "gpui-tool-call-tree-reopened.png"),
        },
      ]
    : []),
  {
    state: "repeatability",
    reference: NodePath.join(output, "gpui-tool-call-collapsed.png"),
    candidate: NodePath.join(output, "gpui-tool-call-recollapsed.png"),
  },
  ...(args["exercise-copy-path"]
    ? [
        {
          state: "copy-repeatability",
          reference: NodePath.join(output, "gpui-tool-call-expanded.png"),
          candidate: NodePath.join(output, "gpui-tool-call-copy-cleared.png"),
        },
      ]
    : []),
  ...(args["exercise-selection"]
    ? [
        {
          state: "selection-repeatability",
          reference: NodePath.join(output, "gpui-tool-call-expanded.png"),
          candidate: NodePath.join(output, "gpui-tool-call-selection-cleared.png"),
        },
      ]
    : []),
  {
    state: "expanded-repeatability",
    reference: NodePath.join(output, "gpui-tool-call-expanded.png"),
    candidate: NodePath.join(output, "gpui-tool-call-expanded-restored.png"),
  },
]) {
  if (!NodeFS.existsSync(reference) || !NodeFS.existsSync(candidate)) {
    console.error(`FAIL ${state}: missing capture`);
    parity = false;
    continue;
  }
  const stateSpec = NodePath.resolve(args.reference, `style-spec-${state}.json`);
  const result = NodeChildProcess.spawnSync(
    args.python,
    [
      compare,
      reference,
      candidate,
      "--spec",
      NodeFS.existsSync(stateSpec) ? stateSpec : NodePath.resolve(args.spec),
      "--out",
      NodePath.join(output, `${state}-audit`),
    ],
    { stdio: "inherit" },
  );
  if (result.status !== 0) parity = false;
}
if (!parity) process.exitCode = 1;
