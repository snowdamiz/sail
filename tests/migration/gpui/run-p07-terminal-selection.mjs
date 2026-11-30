import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeEvents from "node:events";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeReadline from "node:readline";
import * as NodeURL from "node:url";
import * as NodeUtil from "node:util";

const { values: args } = NodeUtil.parseArgs({
  options: {
    reference: { type: "string" },
    native: { type: "string" },
    driver: { type: "string" },
    out: { type: "string" },
    python: { type: "string", default: "python3" },
  },
});
for (const key of ["reference", "native", "driver", "out"])
  NodeAssert.ok(args[key], `Missing --${key}`);
const reference = NodePath.resolve(args.reference);
const out = NodePath.resolve(args.out);
const read = (path) => JSON.parse(NodeFS.readFileSync(path, "utf8"));
NodeAssert.ok(
  read(NodePath.join(reference, "report.json")).pass,
  "Re-run --selection engine comparison first",
);
const audit = read(NodePath.join(reference, "pixel-audit/report.json"));
NodeAssert.ok(
  audit.pass && audit.frame.differentPixels === 0 && audit.regions.length === 20,
  "Use the strict 20-frame selection comparison",
);
NodeAssert.deepEqual(audit.frame.baselineSize, [1024, 960]);
const receipt = read(NodePath.join(reference, "incumbent.json"));
NodeAssert.equal(receipt[1].selection.text, "lpha beta\n界é del");
NodeFS.mkdirSync(out);
const eventsPath = NodePath.join(out, "events.ndjson");
const results = [];
const local = (name) => NodeURL.fileURLToPath(new URL(name, import.meta.url));
const runPython = (script, inputs) => {
  const result = NodeChildProcess.spawnSync(args.python, [script, ...inputs], {
    encoding: "utf8",
    maxBuffer: 1024 * 1024,
  });
  NodeAssert.equal(result.status, 0, result.stderr || result.stdout || `Failed ${script}`);
};
const point = (x, y) => ({ x: 24 + x * 8, y: 60 + y * 16 });
async function withFixture(extra, action) {
  const child = NodeChildProcess.spawn(
    NodePath.resolve(args.driver),
    [NodePath.resolve(args.native), ...extra],
    { stdio: ["pipe", "pipe", "inherit"] },
  );
  const exited = NodeEvents.once(child, "exit");
  const lines = NodeReadline.createInterface({ input: child.stdout });
  const iterator = lines[Symbol.asyncIterator]();
  async function next() {
    const result = await iterator.next();
    NodeAssert.ok(!result.done, "Native selection driver exited");
    NodeFS.appendFileSync(eventsPath, `${result.value}\n`);
    return JSON.parse(result.value);
  }
  async function command(command) {
    child.stdin.write(`${JSON.stringify(command)}\n`);
    const response = await next();
    NodeAssert.ok(response.ok, response.error || `Driver rejected ${command.cmd}`);
    return response;
  }
  async function drag(from, to, clickCount = 1) {
    await command({
      cmd: "drag_pointer",
      ...point(...from),
      toX: point(...to).x,
      toY: point(...to).y,
      clickCount,
    });
  }
  async function check(label, index, { copy = false } = {}) {
    const expected = receipt[index].selection.text;
    await command({
      cmd: "assert_ax_label",
      label: expected ? `Selected: ${expected}` : "Selected: (none)",
    });
    if (copy) await command({ cmd: "press_copy", expectedClipboard: expected });
    const captures = [0, 1, 2].map((i) => NodePath.join(out, `${label}-${i}.png`));
    for (const path of captures) await command({ cmd: "capture", path });
    const actual = NodePath.join(out, `${label}-native.png`);
    runPython(local("./normalize-native-viewport.py"), [
      "--size",
      "640",
      "480",
      "--rect",
      "32",
      "96",
      "288",
      "288",
      "--out",
      actual,
      ...captures,
    ]);
    const expectedImage = NodePath.join(out, `${label}-electron.png`);
    runPython("-c", [
      "from PIL import Image; import sys; i=int(sys.argv[3]); Image.open(sys.argv[1]).crop((i%4*256,i//4*192,(i%4+1)*256,(i//4+1)*192)).save(sys.argv[2])",
      NodePath.join(reference, "electron-terminal-window-srgb.png"),
      expectedImage,
      String(index),
    ]);
    const spec = NodePath.join(out, `${label}-spec.json`);
    NodeFS.writeFileSync(
      spec,
      JSON.stringify({
        surface: `p07-terminal-${label}`,
        viewport: { width: 128, height: 96 },
        components: [{ id: "terminal.viewport", rect: { x: 0, y: 0, width: 128, height: 96 } }],
      }),
    );
    const reportDir = NodePath.join(out, `${label}-audit`);
    const compared = NodeChildProcess.spawnSync(
      args.python,
      [local("./region-parity.py"), expectedImage, actual, "--spec", spec, "--out", reportDir],
      { encoding: "utf8", maxBuffer: 1024 * 1024 },
    );
    const comparison = read(NodePath.join(reportDir, "report.json"));
    results.push({
      label,
      pass: compared.status === 0 && comparison.pass,
      differentPixels: comparison.frame.differentPixels,
      selectedText: expected,
      copy,
    });
    console.log(`${label}: ${comparison.frame.differentPixels} differing pixels`);
  }
  try {
    NodeAssert.ok((await next()).ready, "Native fixture not ready");
    await command({ cmd: "resize", width: 320, height: 240 });
    await action({ command, drag, check });
    await command({ cmd: "quit" });
  } finally {
    child.stdin.end();
    lines.close();
    await exited;
  }
}
let error = null;
try {
  await withFixture([], async ({ drag, check }) => {
    await check("initial", 0);
    await drag([1, 0], [6, 1]);
    await check("forward", 1, { copy: true });
    await drag([1, 0], [1, 0]);
    await check("cleared", 0);
    await drag([6, 1], [1, 0]);
    await check("reverse", 1);
    await drag([7, 0], [7, 0], 2);
    await check("word", 4);
    await drag([2, 1], [2, 1], 3);
    await check("line", 5);
  });
  await withFixture(["--scrollback"], async ({ command, drag, check }) => {
    await check("scrollback-bottom", 7);
    await command({ cmd: "move_mouse", x: 50, y: 68 });
    await command({ cmd: "scroll", x: 50, y: 68, delta: 32 });
    await check("scrolled-up", 8);
    await drag([7, 2], [2, 0]);
    await check("scrollback-reverse", 9);
    await drag([3, 1], [3, 1], 3);
    await check("scrollback-wrapped-line", 10);
    await command({ cmd: "move_mouse", x: 50, y: 68 });
    await command({ cmd: "scroll", x: 50, y: 68, delta: -32 });
    await check("scrollback-restored", 11);
  });
} catch (failure) {
  error = failure instanceof Error ? failure.message : String(failure);
  console.error(error);
}
const pass = error === null && results.length === 11 && results.every((result) => result.pass);
NodeFS.writeFileSync(
  NodePath.join(out, "report.json"),
  `${JSON.stringify({ pass, results, error }, null, 2)}\n`,
);
if (!pass) process.exitCode = 1;
