import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeUtil from "node:util";

const { values: args } = NodeUtil.parseArgs({
  options: {
    cdp: { type: "string" },
    thread: { type: "string" },
    native: { type: "string" },
    out: { type: "string" },
  },
});
for (const name of ["cdp", "thread", "native", "out"])
  NodeAssert.ok(args[name], `Missing --${name}`);
NodeAssert.ok(
  ["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname),
  "Use the isolated Electron development fixture",
);

const fixture = JSON.parse(
  NodeFS.readFileSync(new URL("./p07-terminal-frames.json", import.meta.url), "utf8"),
);
const native = NodeChildProcess.spawnSync(NodePath.resolve(args.native), [], {
  encoding: "utf8",
  maxBuffer: 16 * 1024 * 1024,
});
NodeAssert.equal(native.status, 0, native.stderr || "Native Ghostty fixture failed");
const candidate = JSON.parse(native.stdout);
const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (candidate) =>
    candidate.type === "page" &&
    candidate.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(candidate.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the selected Replay fixture in Electron first");

const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error("CDP connection timed out")), 10_000);
  socket.addEventListener(
    "open",
    () => {
      clearTimeout(timer);
      resolve();
    },
    { once: true },
  );
  socket.addEventListener(
    "error",
    () => {
      clearTimeout(timer);
      reject(new Error("CDP connection failed"));
    },
    { once: true },
  );
});

let incumbent;
try {
  const expression = `(async () => {
    const fixture = ${JSON.stringify(fixture)};
    const { GhosttyTerminalCore } = await import('/src/terminal/ghostty/core.ts');
    const rgb = n => ({ r: n >>> 16 & 255, g: n >>> 8 & 255, b: n & 255 });
    const pack = c => c.r * 65536 + c.g * 256 + c.b;
    const core = await GhosttyTerminalCore.create(fixture.cols, fixture.rows,
      fixture.cellWidth, fixture.cellHeight, {
        foreground: rgb(fixture.foreground), background: rgb(fixture.background),
        cursor: rgb(fixture.cursor), palette: fixture.palette.map(rgb),
      }, () => {});
    try {
      const states = [];
      for (const step of fixture.steps) {
        if (step.kind === 'append') core.write(step.data);
        else if (step.kind === 'reset') core.resetAndWrite(step.data);
        else if (step.kind === 'resize') core.resize(step.cols, step.rows, fixture.cellWidth, fixture.cellHeight);
        const frame = core.snapshot();
        states.push({
          cols: frame.cols, rows: frame.rows, foreground: pack(frame.foreground), background: pack(frame.background),
          cursor: frame.cursorX < 0 ? null : {col: frame.cursorX, row: frame.cursorY,
            color: pack(frame.cursor), visible: frame.cursorVisible, blinking: frame.cursorBlinking, style: frame.cursorStyle},
          dirtyRows: [...frame.dirtyRows], rowData: frame.rowData.map(row => ({
            wrapsToNext: row.wrapsToNext, isWrapContinuation: row.isWrapContinuation,
            cells: row.cells.map(cell => ({...cell, foreground: pack(cell.foreground), background: pack(cell.background)})),
          })),
        });
      }
      return states;
    } finally { core.dispose(); }
  })()`;
  incumbent = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("Ghostty fixture timed out")), 15_000);
    socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      if (message.id !== 1) return;
      clearTimeout(timer);
      if (message.error || message.result.exceptionDetails) {
        reject(
          new Error(
            message.error?.message ??
              message.result.exceptionDetails.exception?.description ??
              "Electron Ghostty fixture failed",
          ),
        );
      } else resolve(message.result.result.value);
    });
    socket.send(
      JSON.stringify({
        id: 1,
        method: "Runtime.evaluate",
        params: { expression, awaitPromise: true, returnByValue: true },
      }),
    );
  });
} finally {
  socket.close();
}

const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
NodeFS.writeFileSync(
  NodePath.join(out, "incumbent.json"),
  `${JSON.stringify(incumbent, null, 2)}\n`,
);
NodeFS.writeFileSync(
  NodePath.join(out, "candidate.json"),
  `${JSON.stringify(candidate, null, 2)}\n`,
);
const results = fixture.steps.map((step, index) => ({
  index,
  kind: step.kind,
  pass: NodeUtil.isDeepStrictEqual(incumbent[index], candidate[index]),
}));
const pass =
  incumbent.length === fixture.steps.length &&
  candidate.length === fixture.steps.length &&
  results.every((result) => result.pass);
NodeFS.writeFileSync(
  NodePath.join(out, "report.json"),
  `${JSON.stringify({ pass, results }, null, 2)}\n`,
);
console.log(
  `${results.filter((result) => result.pass).length}/${results.length} exact terminal snapshots match`,
);
if (!pass) process.exitCode = 1;
