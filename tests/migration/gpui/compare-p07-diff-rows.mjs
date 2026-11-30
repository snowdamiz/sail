import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";
import * as NodeUtil from "node:util";
import { decodePng } from "./style-parity.mjs";

const { values: args } = NodeUtil.parseArgs({
  options: {
    cdp: { type: "string" },
    thread: { type: "string" },
    "window-id": { type: "string" },
    native: { type: "string" },
    driver: { type: "string" },
    out: { type: "string" },
    python: { type: "string", default: "python3" },
    selected: { type: "boolean", default: false },
  },
});
for (const key of ["cdp", "thread", "window-id", "native", "driver", "out"])
  NodeAssert.ok(args[key], `Missing --${key}`);
NodeAssert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname));
const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (candidate) =>
    candidate.type === "page" &&
    candidate.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(candidate.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the isolated P07 recorded diff fixture first");
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(Error("CDP connection timed out")), 10000);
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
      reject(Error("CDP connection failed"));
    },
    { once: true },
  );
});
let id = 0;
function call(method, params = {}) {
  return new Promise((resolve, reject) => {
    const request = ++id;
    const receive = (event) => {
      const message = JSON.parse(event.data);
      if (message.id !== request) return;
      clearTimeout(timer);
      socket.removeEventListener("message", receive);
      if (message.error || message.result?.exceptionDetails) reject(Error(`${method} failed`));
      else resolve(message.result);
    };
    const timer = setTimeout(() => {
      socket.removeEventListener("message", receive);
      reject(Error(`${method} timed out`));
    }, 10000);
    socket.addEventListener("message", receive);
    socket.send(JSON.stringify({ id: request, method, params }));
  });
}
async function evaluate(expression) {
  return (await call("Runtime.evaluate", { expression, returnByValue: true })).result.value;
}
async function click(label) {
  const clicked = await evaluate(
    `(()=>{const b=[...document.querySelectorAll('button')].find(e=>e.getAttribute('aria-label')===${JSON.stringify(label)});if(!b)return false;b.click();return true})()`,
  );
  NodeAssert.ok(clicked, `Missing fixture control ${label}`);
}
async function waitRect(mode, height) {
  const deadline = Date.now() + 10000;
  do {
    const rect = await evaluate(
      `(()=>{if(document.querySelector('[aria-label="Diff scope: Tool call"]')?.getAttribute('aria-expanded')==='true')return null;const container=document.querySelector('diffs-container');const shadow=container?.shadowRoot;const pre=shadow?.querySelector('pre[data-diff]');if(!pre||pre.getAttribute('data-diff-type')!==${JSON.stringify(mode === "split" ? "split" : "single")})return null;const lines=[...shadow.querySelectorAll('[data-line]')];const numbers=[...shadow.querySelectorAll('[data-column-number]')];if(lines.length!==${mode === "split" ? 10 : 7}||numbers.length<7)return null;const start=numbers[0].getBoundingClientRect(),last=lines.at(-1).getBoundingClientRect(),p=pre.getBoundingClientRect();const rect=[start.x,start.y,p.right,last.bottom];for(const x of [rect[0]+4,(rect[0]+rect[2])/2,rect[2]-4])for(const y of [rect[1]+4,(rect[1]+rect[3])/2,rect[3]-4])if(document.elementFromPoint(x,y)!==container)return null;return rect})()`,
    );
    if (rect && rect[2] - rect[0] === 483 && rect[3] - rect[1] === height) return rect;
    await new Promise((resolve) => setTimeout(resolve, 100));
  } while (Date.now() < deadline);
  throw Error(`${mode}: unexpected or occluded incumbent row geometry`);
}
function sameRegion(aPath, bPath, rect) {
  const a = decodePng(aPath),
    b = decodePng(bPath);
  if (a.width !== 2200 || a.height !== 1560 || b.width !== a.width || b.height !== a.height)
    return false;
  for (let y = rect[1] * 2; y < rect[3] * 2; y += 1) {
    for (let x = rect[0] * 2; x < rect[2] * 2; x += 1) {
      const ai = (y * a.width + x) * a.bpp;
      const bi = (y * b.width + x) * b.bpp;
      if (
        a.pixels[ai] !== b.pixels[bi] ||
        a.pixels[ai + 1] !== b.pixels[bi + 1] ||
        a.pixels[ai + 2] !== b.pixels[bi + 2]
      )
        return false;
    }
  }
  return true;
}
function normalize(captures, size, rect, path) {
  const result = NodeChildProcess.spawnSync(
    args.python,
    [
      NodeURL.fileURLToPath(new URL("./normalize-native-viewport.py", import.meta.url)),
      "--size",
      ...size.map(String),
      "--rect",
      ...rect.map(String),
      "--out",
      path,
      ...captures,
    ],
    { stdio: "inherit" },
  );
  NodeAssert.equal(result.status, 0, "Unsettled actual window capture");
}
async function captureReference(directory, rect) {
  // Full-surface CDP capture forces the actual window to submit its frame. A
  // clipped capture can leave the window's backing surface translated.
  await call("Page.captureScreenshot", {
    format: "png",
    fromSurface: true,
    captureBeyondViewport: false,
  });
  // This is a pixel gate, not a timing probe: allow the incumbent expansion animation to end.
  await new Promise((resolve) => setTimeout(resolve, 1500));
  const renderer = NodePath.join(directory, "electron-renderer.png");
  const captures = [];
  let stable = false;
  for (let attempt = 0; attempt < 12; attempt += 1) {
    const screenshot = await call("Page.captureScreenshot", {
      format: "png",
      fromSurface: true,
      captureBeyondViewport: false,
    });
    NodeFS.writeFileSync(renderer, Buffer.from(screenshot.data, "base64"));
    const path = NodePath.join(directory, `electron-window-${attempt}.png`);
    const result = NodeChildProcess.spawnSync("screencapture", [
      "-l",
      args["window-id"],
      "-o",
      "-x",
      path,
    ]);
    NodeAssert.equal(result.status, 0, "Actual Electron window capture failed");
    if (sameRegion(renderer, path, rect)) {
      if (captures.length && sameRegion(captures.at(-1), path, rect)) {
        captures.push(path);
        stable = true;
        break;
      }
      captures.length = 0;
      captures.push(path);
    } else captures.length = 0;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  NodeAssert.ok(stable, "Electron window did not match its settled full-surface rendering");
  const baseline = NodePath.join(directory, "electron.png");
  normalize(
    captures,
    [2200, 1560],
    rect.map((value) => value * 2),
    baseline,
  );
  return baseline;
}
function captureCandidate(directory, mode, height, drag) {
  const captures = Array.from({ length: 5 }, (_, i) =>
    NodePath.join(directory, `gpui-window-${i}.png`),
  );
  const commands = [
    { cmd: "resize", width: 515, height: 420 },
    ...(drag ? [drag, { cmd: "move_mouse", x: 500, y: 400 }] : []),
    ...captures.map((path) => ({ cmd: "capture", path })),
    { cmd: "quit" },
  ];
  const result = NodeChildProcess.spawnSync(
    NodePath.resolve(args.driver),
    [NodePath.resolve(args.native), ...(mode === "wrap" ? [] : [`--${mode}`])],
    {
      encoding: "utf8",
      input: commands.map((command) => JSON.stringify(command)).join("\n") + "\n",
      timeout: 30000,
    },
  );
  NodeAssert.equal(result.status, 0, result.stderr || "GPUI diff fixture failed");
  const replies = result.stdout
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line));
  NodeAssert.ok(replies[0]?.ready && replies.slice(1).every((reply) => reply.ok));
  const candidate = NodePath.join(directory, "gpui.png");
  normalize(captures, [1030, 840], [32, 96, 998, 96 + height * 2], candidate);
  return candidate;
}
async function clearReferenceSelection() {
  const selected = await evaluate(
    `(()=>[...document.querySelector('diffs-container').shadowRoot.querySelectorAll('[data-column-number][data-selected-line]')].map(e=>{const r=e.getBoundingClientRect();return{x:r.x+12,y:r.y+10,mark:e.getAttribute('data-selected-line')}}))()`,
  );
  if (selected.length === 0) return;
  const start =
    selected.find((row) => row.mark === "first" || row.mark === "single") ?? selected[0];
  const count = selected.every((row) => row.mark === "single") ? 1 : 2;
  for (let index = 0; index < count; index++) {
    const { x, y } = start;
    await call("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    await call("Input.dispatchMouseEvent", {
      type: "mousePressed",
      x,
      y,
      button: "left",
      buttons: 1,
      clickCount: 1,
    });
    await call("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      x,
      y,
      button: "left",
      buttons: 0,
      clickCount: 1,
    });
  }
  await call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 1050, y: 700 });
  const deadline = Date.now() + 10000;
  do {
    if (
      await evaluate(
        `document.querySelector('diffs-container').shadowRoot.querySelectorAll('[data-column-number][data-selected-line]').length===0`,
      )
    )
      return;
    await new Promise((resolve) => setTimeout(resolve, 100));
  } while (Date.now() < deadline);
  throw Error("Incumbent line selection did not clear");
}

async function selectReference(mode, rect) {
  const points = await evaluate(
    `(()=>{const shadow=document.querySelector('diffs-container')?.shadowRoot;const gutters=[...shadow.querySelectorAll('[data-column-number]')];const useRight=${mode === "split"};const x=${rect[0]}+(useRight?242:0);const get=n=>{const e=gutters.find(e=>e.getAttribute('data-column-number')===String(n)&&Math.abs(e.getBoundingClientRect().x-x)<1);if(!e)return null;const r=e.getBoundingClientRect();return{x:r.x+12,y:r.y+10}};return [get(2),get(5)]})()`,
  );
  NodeAssert.ok(points[0] && points[1], "Missing selected gutter coordinates");
  const [start, end] = points;
  await call("Input.dispatchMouseEvent", { type: "mouseMoved", ...start });
  await call("Input.dispatchMouseEvent", {
    type: "mousePressed",
    ...start,
    button: "left",
    buttons: 1,
    clickCount: 1,
  });
  await call("Input.dispatchMouseEvent", {
    type: "mouseMoved",
    ...end,
    button: "left",
    buttons: 1,
  });
  await call("Input.dispatchMouseEvent", {
    type: "mouseReleased",
    ...end,
    button: "left",
    buttons: 0,
    clickCount: 1,
  });
  await call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 1050, y: 700 });
  const deadline = Date.now() + 10000;
  let actual;
  const expected = mode === "split" ? [2, 3, 2, 3, 4, 5] : [2, 3, 4, 5];
  do {
    actual = await evaluate(
      `(()=>[...document.querySelector('diffs-container').shadowRoot.querySelectorAll('[data-column-number][data-selected-line]')].map(e=>Number(e.getAttribute('data-column-number'))))()`,
    );
    if (JSON.stringify(actual) === JSON.stringify(expected)) break;
    await new Promise((resolve) => setTimeout(resolve, 100));
  } while (Date.now() < deadline);
  NodeAssert.deepEqual(actual, expected, "Expected selected source lines");
  return {
    cmd: "drag_pointer",
    x: 16 + start.x - rect[0],
    y: 48 + start.y - rect[1],
    toX: 16 + end.x - rect[0],
    toY: 48 + end.y - rect[1],
  };
}
const modes = [
  ["wrap", 160],
  ["split", 260],
  ["nowrap", 140],
];
let expanded = false;
let mode = "wrap";
try {
  await click("Expand src/math.ts");
  expanded = true;
  for (const [nextMode, height] of modes) {
    if (nextMode === "split") await click("Split diff view");
    if (nextMode === "nowrap") {
      await click("Stacked diff view");
      await click("Disable diff line wrapping");
    }
    mode = nextMode;
    const directory = NodePath.join(out, mode);
    NodeFS.mkdirSync(directory);
    const rect = await waitRect(mode, height);
    await clearReferenceSelection();
    const drag = args.selected ? await selectReference(mode, rect) : undefined;
    const baseline = await captureReference(directory, rect);
    const candidate = captureCandidate(directory, mode, height, drag);
    const spec = NodePath.join(directory, "spec.json");
    const regions =
      mode === "split"
        ? [
            ["left", 0, 240],
            ["separator", 240, 2],
            ["right", 242, 241],
          ]
        : [
            ["gutter", 0, 33.296875],
            ["content", 33.296875, 449.703125],
          ];
    NodeFS.writeFileSync(
      spec,
      JSON.stringify(
        {
          surface: `p07-recorded-diff-${mode}${args.selected ? "-selected" : ""}`,
          viewport: { width: 483, height },
          components: regions.map(([id, x, width]) => ({
            id: `diff.${id}`,
            rect: { x, y: 0, width, height },
          })),
        },
        null,
        2,
      ),
    );
    const result = NodeChildProcess.spawnSync(
      args.python,
      [
        NodeURL.fileURLToPath(new URL("./region-parity.py", import.meta.url)),
        baseline,
        candidate,
        "--spec",
        spec,
        "--out",
        NodePath.join(directory, "pixel-audit"),
      ],
      { stdio: "inherit" },
    );
    if (result.status !== 0) process.exitCode = 1;
    if (args.selected) await clearReferenceSelection();
  }
} finally {
  if (mode === "split") await click("Stacked diff view");
  if (mode === "nowrap") await click("Enable diff line wrapping");
  if (expanded) await click("Collapse src/math.ts");
  socket.close();
}
