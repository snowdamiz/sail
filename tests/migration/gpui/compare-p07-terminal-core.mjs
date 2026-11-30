import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeUtil from "node:util";
import * as NodeURL from "node:url";

const { values: args } = NodeUtil.parseArgs({
  options: {
    cdp: { type: "string" },
    selection: { type: "boolean" },
    thread: { type: "string" },
    native: { type: "string" },
    out: { type: "string" },
    viewport: { type: "string" },
    driver: { type: "string" },
    python: { type: "string", default: "python3" },
    "window-id": { type: "string" },
  },
});
for (const name of ["cdp", "thread", "native", "out"])
  NodeAssert.ok(args[name], `Missing --${name}`);
NodeAssert.equal(
  Boolean(args.viewport),
  Boolean(args.driver),
  "Supply both --viewport and --driver for rendered comparisons",
);
NodeAssert.ok(
  !args["window-id"] || args.viewport,
  "An actual Electron window requires rendered comparison",
);
NodeAssert.ok(
  ["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname),
  "Use the isolated Electron development fixture",
);

const fixtureEnv = { ...process.env };
if (args.selection) fixtureEnv.SAIL_TERMINAL_SELECTION_FIXTURE = "1";
else delete fixtureEnv.SAIL_TERMINAL_SELECTION_FIXTURE;
const fixture = JSON.parse(
  NodeFS.readFileSync(
    new URL(
      args.selection ? "./p07-terminal-selection-frames.json" : "./p07-terminal-frames.json",
      import.meta.url,
    ),
    "utf8",
  ),
);
const native = NodeChildProcess.spawnSync(NodePath.resolve(args.native), [], {
  encoding: "utf8",
  env: fixtureEnv,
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
let rendered;
let actualWindowReference;
const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
const gridHeight = 96 * Math.ceil(fixture.steps.length / 4);
try {
  const expression = `(async () => {
    const fixture = ${JSON.stringify(fixture)};
    const { GhosttyTerminalCore } = await import('/src/terminal/ghostty/core.ts');
    const { renderGhosttySnapshot } = await import('/src/terminal/ghostty/renderer.ts');
    const rgb = n => ({ r: n >>> 16 & 255, g: n >>> 8 & 255, b: n & 255 });
    const pack = c => c.r * 65536 + c.g * 256 + c.b;
    const core = await GhosttyTerminalCore.create(fixture.cols, fixture.rows,
      fixture.cellWidth, fixture.cellHeight, {
        foreground: rgb(fixture.foreground), background: rgb(fixture.background),
        cursor: rgb(fixture.cursor), palette: fixture.palette.map(rgb),
      }, () => {});
    try {
      const states = [];
      const capturePixels = ${Boolean(args.viewport)};
      const canvas = document.createElement('canvas');
      canvas.width = 128 * 4 * 2;
      canvas.height = 96 * Math.ceil(fixture.steps.length / 4) * 2;
      const context = canvas.getContext('2d', {colorSpace: 'srgb'});
      context.fillStyle = '#080808';
      context.fillRect(0, 0, canvas.width, canvas.height);
      for (const step of fixture.steps) {
        if (step.kind === 'append') core.write(step.data);
        else if (step.kind === 'reset') core.resetAndWrite(step.data);
        else if (step.kind === 'resize') core.resize(step.cols, step.rows, fixture.cellWidth, fixture.cellHeight);
        else if (step.kind === 'scroll') core.scroll(step.delta);
        else if (step.kind === 'scrollBottom') core.scrollToBottom();
        else if (step.kind === 'select') { const tag = step.space === 'screen' ? 2 : 1; core.setSelection({...step.start,tag},{...step.end,tag}); }
        else if (step.kind === 'selectWord') core.selectWord(step.at.x,step.at.y);
        else if (step.kind === 'selectLine') core.selectLine(step.at.x,step.at.y);
        else if (step.kind === 'selectAll') core.selectAll();
        else if (step.kind === 'clearSelection') core.clearSelection();
        const frame = core.snapshot();
        if (capturePixels) {
          const tile = document.createElement('canvas');
          tile.width = 256; tile.height = 192;
          const tileContext = tile.getContext('2d', {colorSpace: 'srgb'});
          tileContext.scale(2, 2);
          renderGhosttySnapshot({ context: tileContext, snapshot: frame,
            metrics: { width: 8, height: 16, baseline: 12 }, fontSize: 12, fontFamily: 'Menlo',
            padding: 4, forceFull: true, cursorOn: true, focused: true });
          context.drawImage(tile, (states.length % 4) * 256, Math.floor(states.length / 4) * 192);
        }
        states.push({
          ...(${Boolean(args.selection)} ? {selection:{range:core.selectionRange(),text:core.selectionText(),scrollbar:core.scrollbarState(),viewportActive:core.isViewportActive()}} : {}),
          cols: frame.cols, rows: frame.rows, foreground: pack(frame.foreground), background: pack(frame.background),
          cursor: frame.cursorX < 0 ? null : {col: frame.cursorX, row: frame.cursorY,
            color: pack(frame.cursor), visible: frame.cursorVisible, blinking: frame.cursorBlinking, style: frame.cursorStyle},
          dirtyRows: [...frame.dirtyRows], rowData: frame.rowData.map(row => ({
            wrapsToNext: row.wrapsToNext, isWrapContinuation: row.isWrapContinuation,
            cells: row.cells.map(cell => ({...cell, foreground: pack(cell.foreground), background: pack(cell.background)})),
          })),
        });
      }
      if (${Boolean(args["window-id"])}) {
        if (window.__p07TerminalFixture) throw Error('Terminal fixture already mounted');
        canvas.style.cssText='position:fixed;left:200px;top:100px;width:512px;height:${gridHeight}px;pointer-events:none;z-index:2147483647';
        window.__p07TerminalFixture=canvas;
        document.body.append(canvas);
      }
      return {states, png: capturePixels ? canvas.toDataURL('image/png').split(',')[1] : null};
    } finally { core.dispose(); }
  })()`;
  const receipt = await new Promise((resolve, reject) => {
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
  incumbent = receipt.states;
  rendered = receipt.png;
  if (args["window-id"]) {
    // A renderer capture forces a paint even when the owned Electron window is occluded.
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("Terminal fixture paint timed out")), 10000);
      socket.addEventListener("message", (event) => {
        const message = JSON.parse(event.data);
        if (message.id !== 3) return;
        clearTimeout(timer);
        if (message.error) reject(new Error(message.error.message));
        else resolve(message.result);
      });
      socket.send(
        JSON.stringify({
          id: 3,
          method: "Page.captureScreenshot",
          params: {
            format: "png",
            clip: { x: 200, y: 100, width: 512, height: gridHeight, scale: 1 },
            captureBeyondViewport: false,
          },
        }),
      );
    });
    const captures = Array.from({ length: 3 }, (_, index) =>
      NodePath.join(out, `electron-window-${index}.png`),
    );
    for (const path of captures) {
      const capture = NodeChildProcess.spawnSync(
        "screencapture",
        ["-l", args["window-id"], "-o", "-x", path],
        { stdio: "inherit" },
      );
      NodeAssert.equal(capture.status, 0, "Electron terminal window capture failed");
    }
    actualWindowReference = NodePath.join(out, "electron-terminal-window-srgb.png");
    const crop = NodeChildProcess.spawnSync(
      args.python,
      [
        NodeURL.fileURLToPath(new URL("./normalize-native-viewport.py", import.meta.url)),
        "--size",
        "2200",
        "1560",
        "--rect",
        "400",
        "200",
        "1424",
        String(200 + gridHeight * 2),
        "--out",
        actualWindowReference,
        ...captures,
      ],
      { stdio: "inherit" },
    );
    NodeAssert.equal(crop.status, 0, "Actual Electron terminal viewport did not settle");
  }
} finally {
  if (args["window-id"]) {
    await new Promise((resolve) => {
      const timer = setTimeout(resolve, 3000);
      socket.addEventListener("message", (event) => {
        if (JSON.parse(event.data).id !== 2) return;
        clearTimeout(timer);
        resolve();
      });
      socket.send(
        JSON.stringify({
          id: 2,
          method: "Runtime.evaluate",
          params: {
            expression: "window.__p07TerminalFixture?.remove();delete window.__p07TerminalFixture;",
          },
        }),
      );
    });
  }
  socket.close();
}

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

if (args.viewport) {
  NodeAssert.ok(rendered, "Incumbent renderer did not return pixels");
  const baseline = NodePath.join(out, "electron-terminal-viewport.png");
  NodeFS.writeFileSync(baseline, Buffer.from(rendered, "base64"));
  const captures = [0, 1, 2, 3, 4].map((index) => NodePath.join(out, `native-window-${index}.png`));
  const driver = NodeChildProcess.spawnSync(
    NodePath.resolve(args.driver),
    [NodePath.resolve(args.viewport)],
    {
      encoding: "utf8",
      env: fixtureEnv,
      input:
        [
          { cmd: "resize", width: 544, height: gridHeight + 64 },
          ...captures.map((path) => ({ cmd: "capture", path })),
          { cmd: "quit" },
        ]
          .map((command) => JSON.stringify(command))
          .join("\n") + "\n",
      timeout: 30_000,
      maxBuffer: 1024 * 1024,
    },
  );
  NodeAssert.equal(driver.status, 0, driver.stderr || "Native viewport driver failed");
  const replies = driver.stdout
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line));
  NodeAssert.ok(
    replies[0]?.ready && replies.slice(1).every((reply) => reply.ok),
    "Native viewport capture failed",
  );
  const candidatePng = NodePath.join(out, "gpui-terminal-viewport.png");
  const crop = NodeChildProcess.spawnSync(
    args.python,
    [
      NodeURL.fileURLToPath(new URL("./normalize-native-viewport.py", import.meta.url)),
      "--size",
      "1088",
      String((gridHeight + 64) * 2),
      "--rect",
      "32",
      "96",
      "1056",
      String(96 + gridHeight * 2),
      "--out",
      candidatePng,
      ...captures,
    ],
    { stdio: "inherit" },
  );
  NodeAssert.equal(crop.status, 0, "Native viewport crop failed");
  const spec = NodePath.join(out, "viewport-spec.json");
  NodeFS.writeFileSync(
    spec,
    JSON.stringify(
      {
        surface: "terminal-viewport-fixtures",
        viewport: { width: 512, height: 96 * Math.ceil(fixture.steps.length / 4) },
        components: fixture.steps.map((step, index) => ({
          id: `frame-${index}-${step.kind}`,
          rect: { x: (index % 4) * 128, y: Math.floor(index / 4) * 96, width: 128, height: 96 },
        })),
      },
      null,
      2,
    ),
  );
  if (args["window-id"]) {
    const raw = NodeChildProcess.spawnSync(NodePath.resolve(args.viewport), ["--raw-bgra"], {
      maxBuffer: 16 * 1024 * 1024,
      env: fixtureEnv,
      timeout: 30_000,
    });
    NodeAssert.equal(
      raw.status,
      0,
      raw.error?.message ?? (raw.stderr?.toString() || "Native canvas raster failed"),
    );
    const rawPath = NodePath.join(out, "gpui-terminal-canvas.bgra");
    const rawPng = NodePath.join(out, "gpui-terminal-canvas.png");
    NodeFS.writeFileSync(rawPath, raw.stdout);
    const assemble = NodeChildProcess.spawnSync(
      args.python,
      [
        NodeURL.fileURLToPath(new URL("./terminal-canvas-bgra.py", import.meta.url)),
        rawPath,
        String(fixture.steps.length),
        rawPng,
      ],
      { stdio: "inherit" },
    );
    NodeAssert.equal(assemble.status, 0, "Native canvas raster assembly failed");
    const rawAudit = NodeChildProcess.spawnSync(
      args.python,
      [
        NodeURL.fileURLToPath(new URL("./region-parity.py", import.meta.url)),
        baseline,
        rawPng,
        "--spec",
        spec,
        "--out",
        NodePath.join(out, "raw-canvas-audit"),
      ],
      { stdio: "inherit" },
    );
    if (rawAudit.status !== 0) process.exitCode = 1;
  }
  const comparison = NodeChildProcess.spawnSync(
    args.python,
    [
      NodeURL.fileURLToPath(new URL("./region-parity.py", import.meta.url)),
      actualWindowReference ?? baseline,
      candidatePng,
      "--spec",
      spec,
      "--out",
      NodePath.join(out, "pixel-audit"),
    ],
    { stdio: "inherit" },
  );
  if (comparison.status !== 0) process.exitCode = 1;
}
