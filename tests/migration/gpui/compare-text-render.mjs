import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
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
const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
const captures = Array.from({ length: 5 }, (_, i) => NodePath.join(out, `native-window-${i}.png`));
const commands = [
  { cmd: "resize", width: 544, height: 448 },
  ...captures.map((path) => ({ cmd: "capture", path })),
  { cmd: "quit" },
];
const driver = NodeChildProcess.spawnSync(
  NodePath.resolve(args.driver),
  [NodePath.resolve(args.native)],
  {
    encoding: "utf8",
    input: commands.map((command) => JSON.stringify(command)).join("\n") + "\n",
    timeout: 30_000,
  },
);
NodeAssert.equal(driver.status, 0, driver.stderr || "Native driver failed");
const replies = driver.stdout
  .trim()
  .split("\n")
  .map((line) => JSON.parse(line));
NodeAssert.ok(replies[0]?.ready && replies.slice(1).every((reply) => reply.ok));
const normalize = NodeURL.fileURLToPath(new URL("./normalize-native-viewport.py", import.meta.url));
const reference = NodePath.resolve(args.reference);
const metadata = JSON.parse(NodeFS.readFileSync(NodePath.join(reference, "cells.json"), "utf8"));
NodeAssert.equal(metadata.width, 512);
NodeAssert.equal(metadata.height, 384);
NodeAssert.equal(metadata.cells.length, 192);
const baseline = NodePath.join(out, "electron.png");
const candidate = NodePath.join(out, "gpui.png");
for (const [raw, dimensions, rectangle, path] of [
  [
    Array.from({ length: 3 }, (_, i) => NodePath.join(reference, `electron-window-${i}.png`)),
    [1088, 896],
    [32, 96, 1056, 864],
    baseline,
  ],
  [captures, [1088, 896], [32, 96, 1056, 864], candidate],
]) {
  const result = NodeChildProcess.spawnSync(
    args.python,
    [
      normalize,
      "--size",
      ...dimensions.map(String),
      "--rect",
      ...rectangle.map(String),
      "--out",
      path,
      ...raw,
    ],
    { stdio: "inherit" },
  );
  NodeAssert.equal(result.status, 0, `Unsettled window capture: ${path}`);
}
const spec = NodePath.join(out, "spec.json");
NodeFS.writeFileSync(
  spec,
  JSON.stringify(
    {
      surface: "macos-colored-glyphs",
      viewport: { width: 512, height: 384 },
      components: metadata.cells
        .filter((cell) => cell.smoothing === "antialiased")
        .map((cell, index) => ({
          id: `glyph-${index}`,
          rect: { x: cell.x, y: cell.y, width: 32, height: 32 },
        })),
    },
    null,
    2,
  ),
);
const audit = NodeChildProcess.spawnSync(
  args.python,
  [
    NodeURL.fileURLToPath(new URL("./region-parity.py", import.meta.url)),
    baseline,
    candidate,
    "--spec",
    spec,
    "--out",
    NodePath.join(out, "pixel-audit"),
  ],
  { stdio: "inherit" },
);
process.exitCode = audit.status ?? 2;
