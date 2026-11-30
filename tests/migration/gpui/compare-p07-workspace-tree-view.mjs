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
    cdp: { type: "string" },
    thread: { type: "string" },
    window: { type: "string" },
    native: { type: "string" },
    driver: { type: "string" },
    out: { type: "string" },
    python: { type: "string", default: "python3" },
  },
});
for (const key of ["cdp", "thread", "window", "native", "driver", "out"])
  NodeAssert.ok(args[key], `Missing --${key}`);
NodeAssert.ok(
  ["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname),
  "Use an isolated local Electron Replay fixture",
);
NodeAssert.match(args.window, /^\d+$/);
const fixture = JSON.parse(
  NodeFS.readFileSync(new URL("./p07-workspace-tree.json", import.meta.url), "utf8"),
);
const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
const local = (file) => NodeURL.fileURLToPath(new URL(file, import.meta.url));
const run = (bin, argv) => {
  const result = NodeChildProcess.spawnSync(bin, argv, { encoding: "utf8", timeout: 30000 });
  NodeAssert.equal(result.status, 0, result.stderr || result.stdout || `${bin} failed`);
};
const normalize = (captures, windowSize, crop, dest) =>
  run(args.python, [
    local("./normalize-native-viewport.py"),
    "--size",
    ...windowSize,
    "--rect",
    ...crop,
    "--out",
    dest,
    ...captures,
  ]);
const states = [
  "collapsed",
  "folder-hover",
  "expanded",
  "file-hover",
  "file-hover-repeat",
  "selected",
  "folder-collapsed",
  "folder-reopened",
];
const rowCounts = {
  collapsed: 7,
  "folder-hover": 7,
  expanded: 10,
  "file-hover": 10,
  "file-hover-repeat": 10,
  selected: 10,
  "folder-collapsed": 7,
  "folder-reopened": 10,
};
const results = [];
const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (page) =>
    page.type === "page" &&
    page.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(page.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the specified synthetic Replay fixture in Electron");
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  socket.addEventListener("open", resolve, { once: true });
  socket.addEventListener("error", reject, { once: true });
});
let sequence = 0;
function command(method, params) {
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    const finish = (error, value) => {
      clearTimeout(timeout);
      socket.removeEventListener("message", listener);
      if (error) reject(error);
      else resolve(value);
    };
    const timeout = setTimeout(() => finish(Error(`${method} timed out`)), 15000);
    const listener = (event) => {
      const message = JSON.parse(event.data);
      if (message.id !== id) return;
      if (message.error || message.result.exceptionDetails)
        finish(
          Error(
            message.error?.message ??
              message.result.exceptionDetails.exception?.description ??
              `${method} failed`,
          ),
        );
      else finish(null, message.result);
    };
    socket.addEventListener("message", listener);
    socket.send(JSON.stringify({ id, method, params }));
  });
}
const evaluate = async (expression) =>
  (await command("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }))
    .result.value;
const overlayKey = `__sailTreeFixture_${process.pid}`;
const overlayReference = `globalThis[${JSON.stringify(overlayKey)}]`;
try {
  await evaluate(`(async()=>{
    if(innerWidth!==1100||innerHeight!==780||devicePixelRatio!==2||!document.documentElement.classList.contains('dark')) throw Error('Expected 1100×780 dark Electron fixture at 2x');
    const source=await fetch('/src/pierre-icons.ts').then(r=>r.text());
    const modulePath=source.match(/from "([^"\\n]*@pierre_trees\\.js[^"\\n]*)"/)?.[1];
    if(!modulePath?.startsWith('/node_modules/.vite/deps/')) throw Error('Missing incumbent tree module');
    const {FileTree}=await import(modulePath);
    const {T3_PIERRE_ICONS}=await import('/src/pierre-icons.ts');
    const {PIERRE_TREE_UNSAFE_CSS,pierreTreeStyle}=await import('/src/pierre-tree-theme.ts');
    const entries=${JSON.stringify(fixture.entries)};
    const path=e=>e.kind==='directory'?e.path+'/':e.path;
    const model=new FileTree({density:'compact',fileTreeSearchMode:'hide-non-matches',flattenEmptyDirectories:true,initialExpansion:'closed',icons:T3_PIERRE_ICONS,paths:entries.map(path),search:false,unsafeCSS:PIERRE_TREE_UNSAFE_CSS});
    model.setGitStatus(entries.filter(e=>e.ignored).map(e=>({path:path(e),status:'ignored'})));
    const wrapper=document.createElement('div');
    wrapper.style.cssText='position:fixed;left:200px;top:100px;width:280px;height:340px;display:flex;flex-direction:column;overflow:hidden;background:var(--background);z-index:2147483647';
    document.body.append(wrapper);
    ${overlayReference}={model,wrapper};
    model.render({containerWrapper:wrapper});
    const host=wrapper.firstElementChild;
    if(!host) throw Error('Missing tree host');
    Object.assign(host.style,{minHeight:'0',flex:'1',overflow:'hidden'});
    for(const [key,value] of Object.entries(pierreTreeStyle('dark'))) host.style.setProperty(key==='colorScheme'?'color-scheme':key,value);
    return true;
  })()`);
  const settleGuides = async () => {
    await command("Page.captureScreenshot", { format: "png", fromSurface: true });
    await evaluate(
      `(async()=>{const root=${overlayReference}.wrapper.firstElementChild.shadowRoot;const guides=[...root.querySelectorAll('[data-item-section="spacing-item"]')];await Promise.all(guides.flatMap(g=>g.getAnimations().map(animation=>animation.finished)));return true;})()`,
    );
  };
  for (const state of states) {
    if (state === "expanded")
      await evaluate(
        `(()=>{const m=${overlayReference}.model;m.getItem('src/')?.expand();m.getItem('src/utils/')?.expand()})()`,
      );
    if (state === "selected")
      await evaluate(`${overlayReference}.model.getItem('src/math.ts').select()`);
    if (state === "folder-collapsed")
      await evaluate(
        `(()=>{const m=${overlayReference}.model;m.getItem('src/math.ts')?.deselect();m.getItem('src/')?.select();m.getItem('src/')?.collapse()})()`,
      );
    if (state === "folder-reopened")
      await evaluate(`${overlayReference}.model.getItem('src/').expand()`);
    if (state === "file-hover-repeat") {
      await command("Input.dispatchMouseEvent", { type: "mouseMoved", x: 500, y: 700 });
      await settleGuides();
    }
    const hoverIndex = state === "folder-hover" ? 2 : state.startsWith("file-hover") ? 5 : null;
    await command(
      "Input.dispatchMouseEvent",
      hoverIndex === null
        ? { type: "mouseMoved", x: 500, y: 700 }
        : { type: "mouseMoved", x: 300, y: 100 + hoverIndex * 24 + 12 },
    );
    await settleGuides();
    const frame = await command("Page.captureScreenshot", { format: "png", fromSurface: true });
    NodeFS.writeFileSync(
      NodePath.join(out, `${state}-electron-cdp.png`),
      Buffer.from(frame.data, "base64"),
    );
    const geometry = await evaluate(
      `(()=>{const root=${overlayReference}.wrapper.firstElementChild;const rows=[...root.shadowRoot.querySelectorAll('button[data-type=item]')];return {rootFont:getComputedStyle(document.documentElement).fontSize,guides:[...root.shadowRoot.querySelectorAll('[data-item-section=\"spacing-item\"]')].map(g=>({rect:g.getBoundingClientRect().toJSON(),opacity:Number(getComputedStyle(g).opacity)})),host:{rect:root.getBoundingClientRect().toJSON(),style:root.getAttribute('style')},rows:rows.map(row=>({label:row.getAttribute('aria-label'),rect:row.getBoundingClientRect().toJSON(),font:getComputedStyle(row).font,fontSize:getComputedStyle(row).fontSize,lineHeight:getComputedStyle(row).lineHeight,padding:getComputedStyle(row).padding,background:getComputedStyle(row).backgroundColor,hovered:row.matches(":hover"),iconColor:getComputedStyle(row.querySelector("svg")??row).color}))}})()`,
    );
    NodeAssert.equal(
      geometry.rows.length,
      rowCounts[state],
      `Unexpected Electron tree rows in ${state}`,
    );
    NodeAssert.deepEqual(
      geometry.rows.flatMap((row, index) => (row.hovered ? [index] : [])),
      hoverIndex === null ? [] : [hoverIndex],
      `Unexpected Electron hover state in ${state}`,
    );
    NodeAssert.ok(
      geometry.guides.every((guide) => guide.opacity === (hoverIndex === null ? 0 : 0.75)),
      "Indent-guide animation must settle",
    );
    NodeAssert.ok(
      geometry.rows.every((row) => row.rect.height === 24),
      "Incumbent compact density is required",
    );
    NodeFS.writeFileSync(
      NodePath.join(out, `${state}-electron-geometry.json`),
      JSON.stringify(geometry, null, 2),
    );
    const captures = [0, 1, 2].map((i) => NodePath.join(out, `${state}-electron-${i}.png`));
    for (const capture of captures)
      run("/usr/sbin/screencapture", ["-l", args.window, "-o", "-x", capture]);
    normalize(
      captures,
      [2200, 1560],
      [400, 200, 960, 880],
      NodePath.join(out, `${state}-electron.png`),
    );
  }
} finally {
  try {
    await evaluate(
      `(()=>{const f=${overlayReference};if(f){f.model.cleanUp();f.wrapper.remove();delete ${overlayReference}}})()`,
    );
  } finally {
    socket.close();
  }
}
async function candidate(initiallyExpanded, action) {
  const child = NodeChildProcess.spawn(
    NodePath.resolve(args.driver),
    [NodePath.resolve(args.native), ...(initiallyExpanded ? ["--expanded"] : [])],
    { stdio: ["pipe", "pipe", "inherit"] },
  );
  const exited = NodeEvents.once(child, "exit");
  const lines = NodeReadline.createInterface({ input: child.stdout });
  const iterator = lines[Symbol.asyncIterator]();
  async function next() {
    const result = await iterator.next();
    NodeAssert.ok(!result.done, "Native fixture driver exited");
    return JSON.parse(result.value);
  }
  async function send(req) {
    child.stdin.write(`${JSON.stringify(req)}\n`);
    const response = await next();
    NodeAssert.ok(response.ok, response.error || `Driver rejected ${req.cmd}`);
    return response;
  }
  async function capture(state, selected, hovered = null) {
    await send({ cmd: "assert_ax_label", label: `Selected file: ${selected ?? "(none)"}` });
    await send(
      hovered === null
        ? { cmd: "move_mouse", x: 150, y: 410 }
        : { cmd: "move_mouse", x: 95, y: 48 + hovered * 24 + 12 },
    );
    const hoverPath =
      state === "folder-hover" ? "src/" : state.startsWith("file-hover") ? "src/math.ts" : "(none)";
    await send({
      cmd: "assert_ax_label",
      label: `Visible rows: ${rowCounts[state]}; Hovered row: ${hoverPath}; Guides: ${hovered === null ? "hidden" : "shown"}`,
    });
    const captures = [0, 1, 2].map((i) => NodePath.join(out, `${state}-native-${i}.png`));
    for (const capture of captures) await send({ cmd: "capture", path: capture });
    const actual = NodePath.join(out, `${state}-native.png`);
    normalize(captures, [624, 860], [32, 96, 592, 776], actual);
    const spec = NodePath.join(out, `${state}-spec.json`);
    NodeFS.writeFileSync(
      spec,
      JSON.stringify({
        surface: `p07-workspace-tree-${state}`,
        viewport: { width: 280, height: 340 },
        components: [{ id: "workspace.tree", rect: { x: 0, y: 0, width: 280, height: 340 } }],
      }),
    );
    const audit = NodePath.join(out, `${state}-audit`);
    const comparison = NodeChildProcess.spawnSync(
      args.python,
      [
        local("./region-parity.py"),
        NodePath.join(out, `${state}-electron.png`),
        actual,
        "--spec",
        spec,
        "--out",
        audit,
      ],
      { encoding: "utf8", timeout: 30000 },
    );
    NodeAssert.ok(
      [0, 1].includes(comparison.status),
      comparison.stderr || "Pixel comparison failed",
    );
    const report = JSON.parse(NodeFS.readFileSync(NodePath.join(audit, "report.json"), "utf8"));
    results.push({
      state,
      pass: comparison.status === 0 && report.pass,
      differentPixels: report.frame.differentPixels,
    });
    console.log(`${state}: ${report.frame.differentPixels} differing pixels`);
  }
  try {
    NodeAssert.ok((await next()).ready, "Native fixture not ready");
    await send({ cmd: "resize", width: 312, height: 430 });
    await action(send, capture);
    await send({ cmd: "quit" });
  } finally {
    child.stdin.end();
    lines.close();
    await exited;
  }
}
let error = null;
try {
  await candidate(false, async (_, capture) => {
    await capture("collapsed");
    await capture("folder-hover", null, 2);
  });
  await candidate(true, async (send, capture) => {
    await capture("expanded");
    await capture("file-hover", null, 5);
    await send({ cmd: "move_mouse", x: 150, y: 410 });
    await send({
      cmd: "assert_ax_label",
      label: "Visible rows: 10; Hovered row: (none); Guides: hidden",
    });
    await capture("file-hover-repeat", null, 5);
    await send({ cmd: "drag_pointer", x: 95, y: 48 + 5 * 24 + 12, toX: 95, toY: 48 + 5 * 24 + 12 });
    await capture("selected", "src/math.ts");
    const folder = {
      cmd: "drag_pointer",
      x: 95,
      y: 48 + 2 * 24 + 12,
      toX: 95,
      toY: 48 + 2 * 24 + 12,
    };
    await send(folder);
    await capture("folder-collapsed", "src/math.ts");
    await send(folder);
    await capture("folder-reopened", "src/math.ts");
  });
} catch (failure) {
  error = failure instanceof Error ? failure.message : String(failure);
  console.error(error);
}
const repeatability = [];
if (error === null) {
  for (const renderer of ["electron", "native"]) {
    const audit = NodePath.join(out, `${renderer}-hover-repeatability`);
    const comparison = NodeChildProcess.spawnSync(
      args.python,
      [
        local("./region-parity.py"),
        NodePath.join(out, `file-hover-${renderer}.png`),
        NodePath.join(out, `file-hover-repeat-${renderer}.png`),
        "--spec",
        NodePath.join(out, "file-hover-spec.json"),
        "--out",
        audit,
      ],
      { encoding: "utf8", timeout: 30000 },
    );
    NodeAssert.ok(
      [0, 1].includes(comparison.status),
      comparison.stderr || "Repeatability check failed",
    );
    const report = JSON.parse(NodeFS.readFileSync(NodePath.join(audit, "report.json"), "utf8"));
    repeatability.push({
      renderer,
      pass: comparison.status === 0 && report.pass,
      differentPixels: report.frame.differentPixels,
    });
  }
}
const pass =
  error === null &&
  results.length === states.length &&
  results.every((r) => r.pass) &&
  repeatability.length === 2 &&
  repeatability.every((r) => r.pass);
NodeFS.writeFileSync(
  NodePath.join(out, "report.json"),
  JSON.stringify({ pass, results, repeatability, error }, null, 2) + "\n",
);
if (!pass) process.exitCode = 1;
