import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeUtil from "node:util";
import { decodePng } from "./style-parity.mjs";

const { values: args } = NodeUtil.parseArgs({
  options: {
    cdp: { type: "string" },
    thread: { type: "string" },
    file: { type: "string" },
    "window-id": { type: "string" },
    out: { type: "string" },
  },
});
for (const name of ["cdp", "thread", "file", "window-id", "out"])
  NodeAssert.ok(args[name], `Missing --${name}`);
NodeAssert.ok(
  ["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname),
  "Use the isolated Electron fixture CDP endpoint",
);
const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (candidate) =>
    candidate.type === "page" &&
    candidate.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(candidate.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the selected Replay fixture in Electron first");
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error("CDP connection timed out")), 10_000);
  ws.addEventListener(
    "open",
    () => {
      clearTimeout(timer);
      resolve();
    },
    { once: true },
  );
  ws.addEventListener(
    "error",
    () => {
      clearTimeout(timer);
      reject(new Error("CDP connection failed"));
    },
    { once: true },
  );
});
let sequence = 0;
function call(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++sequence;
    const receive = (event) => {
      const message = JSON.parse(event.data);
      if (message.id !== id) return;
      clearTimeout(timer);
      ws.removeEventListener("message", receive);
      if (message.error) reject(new Error(`${method}: ${message.error.message}`));
      else resolve(message.result);
    };
    const timer = setTimeout(() => {
      ws.removeEventListener("message", receive);
      reject(new Error(`${method} timed out`));
    }, 10_000);
    ws.addEventListener("message", receive);
    ws.send(JSON.stringify({ id, method, params }));
  });
}
async function evaluate(expression) {
  const result = await call("Runtime.evaluate", { expression, returnByValue: true });
  if (result.exceptionDetails) throw new Error("Could not inspect the Electron fixture");
  return result.result.value;
}
async function waitFor(expression, description) {
  const deadline = Date.now() + 10_000;
  do {
    const value = await evaluate(expression);
    if (value) return value;
    await new Promise((resolve) => setTimeout(resolve, 100));
  } while (Date.now() < deadline);
  throw new Error(`Timed out waiting for ${description}`);
}
const button = (label) =>
  `Array.from(document.querySelectorAll('[aria-label]')).find(element => element.getAttribute('aria-label') === ${JSON.stringify(label)})`;
async function click(label) {
  await evaluate(
    `(()=>{const e=${button(label)};if(!e)return false;const r=e.getBoundingClientRect();const top=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);if(!top||!e.contains(top))e.scrollIntoView({block:"nearest",inline:"nearest"});return true})()`,
  );
  const target = await waitFor(
    `(()=>{const e=${button(label)};if(!e)return null;const r=e.getBoundingClientRect();const x=r.x+r.width/2,y=r.y+r.height/2;const top=document.elementFromPoint(x,y);return top && e.contains(top)?{x,y}:null})()`,
    label,
  );
  await call("Input.dispatchMouseEvent", { type: "mouseMoved", ...target });
  await call("Input.dispatchMouseEvent", {
    type: "mousePressed",
    button: "left",
    clickCount: 1,
    ...target,
  });
  await call("Input.dispatchMouseEvent", {
    type: "mouseReleased",
    button: "left",
    clickCount: 1,
    ...target,
  });
}
const has = (label) => `!!(${button(label)})`;
const waitForButton = (label) => waitFor(has(label), label);
async function styleSpec() {
  const spec = await evaluate(
    `(()=>{const rect=e=>{const r=e.getBoundingClientRect();return{x:r.x,y:r.y,width:r.width,height:r.height}};const components=[['workspace.diff-panel','[data-preview-panel-mode="inline"]'],['workspace.diff-tabbar','[data-right-panel-tabbar]'],['workspace.diff-toolbar','[data-surface-subheader]']].map(([id,selector])=>({id,rect:rect(document.querySelector(selector))}));const tree=document.querySelector('[data-preview-panel-mode="inline"] aside[aria-label="File explorer"]');if(tree)components.push({id:'workspace.diff-tree',rect:rect(tree)});const menu=document.querySelector('[role="menu"][data-open]');if(menu)components.push({id:'workspace.diff-scope-menu',rect:rect(menu)});return{surface:'recorded-tool-call-diff',viewport:{width:innerWidth,height:innerHeight},components}})()`,
  );
  NodeAssert.deepEqual(spec.viewport, { width: 1100, height: 780 });
  return spec;
}
function samePanel(leftFile, rightFile, spec) {
  const left = decodePng(leftFile),
    right = decodePng(rightFile);
  if (
    left.width !== 2200 ||
    left.height !== 1560 ||
    right.width !== left.width ||
    right.height !== left.height
  )
    return false;
  const { x, y, width, height } = spec.components[0].rect;
  for (let row = Math.floor(y * 2); row < Math.ceil((y + height) * 2); row++) {
    for (let col = Math.floor(x * 2); col < Math.ceil((x + width) * 2); col++) {
      const a = (row * left.width + col) * left.bpp,
        b = (row * right.width + col) * right.bpp;
      if (
        left.pixels[a] !== right.pixels[b] ||
        left.pixels[a + 1] !== right.pixels[b + 1] ||
        left.pixels[a + 2] !== right.pixels[b + 2]
      )
        return false;
    }
  }
  return true;
}
async function capture(state) {
  const spec = await styleSpec();
  if (state.startsWith("tree"))
    NodeAssert.ok(
      spec.components.some((component) => component.id === "workspace.diff-tree"),
      "Missing actual incumbent file tree geometry",
    );
  const reference = NodePath.join(out, `electron-tool-call-${state}.png`);
  const renderer = NodePath.join(out, `electron-tool-call-${state}-renderer.png`);
  const previous = NodePath.join(out, `electron-tool-call-${state}-previous.png`);
  await call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 1050, y: 700 });
  let stable = false;
  for (let attempt = 0; attempt < 12; attempt++) {
    const screenshot = await call("Page.captureScreenshot", {
      format: "png",
      fromSurface: true,
      captureBeyondViewport: false,
    });
    NodeFS.writeFileSync(renderer, Buffer.from(screenshot.data, "base64"));
    const native = NodeChildProcess.spawnSync("screencapture", [
      "-l",
      args["window-id"],
      "-o",
      "-x",
      reference,
    ]);
    NodeAssert.equal(native.status, 0, "Could not capture owned Electron window");
    if (
      NodeFS.existsSync(previous) &&
      samePanel(renderer, previous, spec) &&
      samePanel(renderer, reference, spec)
    ) {
      stable = true;
      break;
    }
    NodeFS.copyFileSync(renderer, previous);
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
  NodeAssert.ok(
    stable,
    `${state}: incumbent renderer and actual window did not settle to matching panel pixels`,
  );
  NodeFS.writeFileSync(
    NodePath.join(out, `style-spec-${state}.json`),
    `${JSON.stringify(spec, null, 2)}\n`,
  );
  if (state === "collapsed")
    NodeFS.writeFileSync(
      NodePath.join(out, "style-spec.json"),
      `${JSON.stringify(spec, null, 2)}\n`,
    );
  console.log(`Captured ${state}: ${spec.components[0].rect.width}pt panel, 2200×1560`);
}
try {
  await call("Page.bringToFront");
  NodeAssert.ok(
    await evaluate(
      `document.querySelector('[data-surface-subheader]')?.innerText.includes('Tool call')`,
    ),
    "Open the recorded tool-call diff first",
  );
  await waitForButton("Diff scope: Tool call");
  if (await evaluate(has("Hide file tree"))) await click("Hide file tree");
  if (await evaluate(has(`Collapse ${args.file}`))) await click(`Collapse ${args.file}`);
  await waitForButton(`Expand ${args.file}`);
  await capture("collapsed");
  await click(`Expand ${args.file}`);
  await waitForButton(`Collapse ${args.file}`);
  await capture("expanded");
  await click("Split diff view");
  await waitFor(
    `(${button("Split diff view")})?.getAttribute('aria-pressed') === 'true'`,
    "split diff layout",
  );
  await capture("split");
  await click("Stacked diff view");
  await click("Disable diff line wrapping");
  await waitForButton("Enable diff line wrapping");
  await capture("nowrap");
  await click("Enable diff line wrapping");
  await click("Show whitespace changes");
  await waitForButton("Hide whitespace changes");
  await capture("whitespace");
  await click("Hide whitespace changes");
  await click("Show file tree");
  await waitForButton("Hide file tree");
  await capture("tree");
  if (args.file.includes("/")) {
    await click("Collapse all folders");
    await waitForButton("Expand all folders");
    await capture("tree-collapsed");
    await click("Expand all folders");
    await waitForButton("Collapse all folders");
    await capture("tree-reopened");
    const spec = await styleSpec();
    NodeAssert.ok(
      samePanel(
        NodePath.join(out, "electron-tool-call-tree.png"),
        NodePath.join(out, "electron-tool-call-tree-reopened.png"),
        spec,
      ),
      "Incumbent file tree did not return to identical panel pixels",
    );
  }
  await click("Hide file tree");
  await click("Maximize panel");
  await waitForButton("Restore panel size");
  await capture("maximized");
  await click("Restore panel size");
  await waitForButton("Maximize panel");
  // A pointer press can toggle this Base UI menu before the CDP release is delivered.
  // Open via its real keyboard interaction if the pointer pair did not leave it open.
  const scopeMenu = `document.querySelector('[aria-label="Diff scope: Tool call"]')?.getAttribute('aria-expanded') === 'true' && !!document.querySelector('[role="menu"][data-open]')`;
  await click("Diff scope: Tool call");
  if (!(await evaluate(scopeMenu))) {
    await evaluate(
      `document.querySelector('[aria-label="Diff scope: Tool call"]')?.focus({preventScroll:true});true`,
    );
    for (const type of ["keyDown", "keyUp"]) {
      await call("Input.dispatchKeyEvent", {
        type,
        key: " ",
        code: "Space",
        windowsVirtualKeyCode: 32,
      });
    }
  }
  await waitFor(scopeMenu, "open diff scope menu");
  // Normalize to the same unhighlighted visual state as the pointer-open native fixture.
  if (await evaluate(`!!document.querySelector('[role="menu"][data-open] [data-highlighted]')`)) {
    const target = await evaluate(
      `(()=>{const e=document.querySelector('[role="menu"][data-open] [data-highlighted]');const r=e.getBoundingClientRect();return{x:r.x+r.width/2,y:r.y+r.height/2}})()`,
    );
    await call("Input.dispatchMouseEvent", { type: "mouseMoved", ...target });
    await call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 1050, y: 700 });
    await waitFor(
      `!document.querySelector('[role="menu"][data-open] [data-highlighted]')`,
      "unhighlighted scope menu",
    );
  }
  await capture("scope-menu");
  await call("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
  });
  await call("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
  });
  await click(`Collapse ${args.file}`);
} finally {
  ws.close();
}
