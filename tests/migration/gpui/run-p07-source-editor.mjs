import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";
import * as NodeUtil from "node:util";

const { values: args } = NodeUtil.parseArgs({
  options: {
    native: { type: "string" },
    driver: { type: "string" },
    out: { type: "string" },
  },
});
for (const name of ["native", "driver", "out"]) NodeAssert.ok(args[name], `Missing --${name}`);
const fixture = JSON.parse(
  NodeFS.readFileSync(new URL("./p07-source-editor-fixture.json", import.meta.url), "utf8"),
);
const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
const child = NodeChildProcess.spawn(
  NodePath.resolve(args.driver),
  [NodePath.resolve(args.native)],
  { stdio: ["pipe", "pipe", "inherit"] },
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
    }, 15_000);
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
async function expectState(status, contents) {
  const deadline = Date.now() + 5_000;
  do {
    const { nodes } = await command({ cmd: "ax_dump" });
    if (
      nodes.some((node) => node.title === status || node.value === status) &&
      nodes.some((node) => node.title === "File contents" && node.value === contents)
    )
      return;
    if (Date.now() >= deadline) {
      NodeFS.writeFileSync(NodePath.join(out, "failed-ax.json"), JSON.stringify(nodes, null, 2));
      throw new Error(`Did not observe ${status} and exact file contents`);
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  } while (true);
}
async function capture(state) {
  const path = NodePath.join(out, `${state}.png`);
  let previous;
  for (let attempt = 0; attempt < 8; attempt += 1) {
    const result = await command({ cmd: "capture", path });
    if (result.width !== 1584 || result.height !== 992) {
      previous = undefined;
      continue;
    }
    const current = NodeFS.readFileSync(path);
    if (previous?.equals(current)) {
      NodeFS.writeFileSync(NodePath.join(out, `${state}-repeat.png`), previous);
      return;
    }
    previous = current;
  }
  throw new Error(`${state}: owned window did not settle at 1584x992`);
}
try {
  NodeAssert.ok((await next()).ready, "Native editor fixture did not start");
  await command({ cmd: "resize", width: 792, height: 496 });
  await expectState("Clean", fixture.contents);
  await capture("initial");
  await command({ cmd: "focus_composer" });
  await command({ cmd: "type", text: fixture.edit.trimEnd() });
  await command({ cmd: "press_enter" });
  const draft = fixture.edit + fixture.contents;
  await expectState("Pending", draft);
  await command({ cmd: "press_undo" });
  await expectState("Pending", fixture.edit.trimEnd() + fixture.contents);
  await command({ cmd: "press_redo" });
  await expectState("Pending", draft);
  await capture("edited");
  await command({ cmd: "click_ax", name: "Receive external revision", exact: true });
  await expectState("Conflict", draft);
  await capture("conflict");
  await command({ cmd: "click_ax", name: "Cancel conflicting save", exact: true });
  await expectState("ConflictCancelled", draft);
  await capture("cancelled");
  await command({ cmd: "click_ax", name: "Discard local draft", exact: true });
  await expectState("Clean", fixture.externalContents);
  await capture("discarded");
  console.log(
    "PASS: native text input, draft preservation, conflict cancellation and explicit discard",
  );
  NodeFS.writeFileSync(
    NodePath.join(out, "report.json"),
    JSON.stringify(
      { pass: true, states: ["initial", "edited", "conflict", "cancelled", "discarded"] },
      null,
      2,
    ),
  );
} finally {
  if (exited === undefined) await command({ cmd: "quit" });
  child.stdin.end();
}
