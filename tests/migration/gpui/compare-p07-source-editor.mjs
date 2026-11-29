import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";
import * as NodeUtil from "node:util";

const { values: args } = NodeUtil.parseArgs({
  options: {
    cdp: { type: "string" },
    thread: { type: "string" },
    captures: { type: "string" },
    out: { type: "string" },
    python: { type: "string", default: "python3" },
    "window-id": { type: "string" },
  },
});
for (const name of ["cdp", "thread", "captures", "out"])
  NodeAssert.ok(args[name], `Missing --${name}`);
NodeAssert.ok(
  ["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname),
  "Use the isolated Electron fixture",
);
const fixture = JSON.parse(
  NodeFS.readFileSync(new URL("./p07-source-editor-fixture.json", import.meta.url), "utf8"),
);
const out = NodePath.resolve(args.out);
NodeFS.mkdirSync(out);
const page = (await (await fetch(new URL("/json/list", args.cdp))).json()).find(
  (page) =>
    page.type === "page" &&
    page.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(page.url).includes(args.thread),
);
NodeAssert.ok(page, "Select the isolated Replay thread in Electron");
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error("CDP connection timed out")), 10000);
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
let sequence = 0;
function call(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++sequence;
    const timer = setTimeout(() => {
      socket.removeEventListener("message", receive);
      reject(new Error(`${method} timed out`));
    }, 10000);
    function receive(event) {
      const message = JSON.parse(event.data);
      if (message.id !== id) return;
      clearTimeout(timer);
      socket.removeEventListener("message", receive);
      if (message.error) reject(new Error(message.error.message));
      else resolve(message.result);
    }
    socket.addEventListener("message", receive);
    socket.send(JSON.stringify({ id, method, params }));
  });
}
async function evaluate(expression) {
  const result = await call("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
  });
  if (result.exceptionDetails)
    throw new Error(
      result.exceptionDetails.exception?.description ?? "Reference evaluation failed",
    );
  return result.result.value;
}
const normalize = NodeURL.fileURLToPath(new URL("./normalize-native-viewport.py", import.meta.url));
const compare = NodeURL.fileURLToPath(new URL("./region-parity.py", import.meta.url));
const fixtureOrigin = args["window-id"] ? { x: 200, y: 100 } : { x: 0, y: 0 };
let pass = true;
try {
  await evaluate(`(async()=>{
    if (window.__p07SourceFixture) throw Error('Source fixture already mounted');
    const syntax=await import('/src/lib/syntaxHighlighting.ts');
    const source=await fetch('/src/lib/syntaxHighlighting.ts').then(r=>r.text());
    const modulePath=source.split('"').find(part=>part.startsWith('/node_modules/.vite/deps/@pierre_diffs.js?'));
    if (!modulePath) throw Error('Could not locate incumbent renderer module');
    const {File}=await import(modulePath);
    const {DIFF_VIEW_UNSAFE_CSS}=await import('/src/components/diffs/StyledDiffCodeView.tsx');
    const {FILE_LINK_REVEAL_UNSAFE_CSS}=await import('/src/components/files/fileSurfaceChrome.tsx');
    const {getRenderedAppearance}=await import('/src/hooks/useTheme.ts');
    const {resolveDiffThemeName}=await import('/src/lib/diffRendering.ts');
    if (getRenderedAppearance()!=='dark') throw Error('Use the matching dark fixture');
    await syntax.getSyntaxHighlighterPromise('typescript');
    const el=document.createElement('div');el.id='p07-source-visual-fixture';el.className='diff-render-surface';
    el.style.cssText='position:fixed;left:${fixtureOrigin.x}px;top:${fixtureOrigin.y}px;width:760px;height:388px;display:flex;flex-direction:column;background:black;pointer-events:none;z-index:2147483647;--code-background:var(--background)';
    document.body.append(el);
    window.__p07SourceFixture={el,File,options:{disableFileHeader:true,overflow:'scroll',theme:resolveDiffThemeName('dark'),themeType:'dark',preferredHighlighter:syntax.PREFERRED_HIGHLIGHTER,unsafeCSS:DIFF_VIEW_UNSAFE_CSS+'\\n'+FILE_LINK_REVEAL_UNSAFE_CSS}};
  })()`);
  for (const [state, contents] of [
    ["initial", fixture.contents],
    ["cancelled", fixture.edit + fixture.contents],
    ["discarded", fixture.externalContents],
  ]) {
    await evaluate(
      `(()=>{const f=window.__p07SourceFixture;f.view?.cleanUp();f.el.replaceChildren();f.view=new f.File(f.options);f.view.render({file:{name:${JSON.stringify(fixture.name)},contents:${JSON.stringify(contents)},cacheKey:${JSON.stringify(`p07-source-${state}`)}},containerWrapper:f.el});})()`,
    );
    const deadline = Date.now() + 10000;
    let style;
    while (Date.now() < deadline) {
      style = await evaluate(
        `(()=>{const sh=window.__p07SourceFixture.el.querySelector('diffs-container')?.shadowRoot;const lines=[...sh?.querySelectorAll('[data-line]')??[]];const line=lines.find(line=>line.textContent.includes('export function'));if(!line||line.querySelectorAll('span').length<2)return null;const number=sh.querySelector('[data-column-number]');return {text:lines.map(line=>line.textContent==='\\n'?'':line.textContent).join('\\n'),font:getComputedStyle(line).font,background:getComputedStyle(line).backgroundColor,line:line.getBoundingClientRect().toJSON(),gutter:number.getBoundingClientRect().toJSON(),gutterColor:getComputedStyle(number).color,gutterForeground:getComputedStyle(number).getPropertyValue('--diffs-fg'),gutterBackground:getComputedStyle(number).getPropertyValue('--diffs-bg')}})()`,
      );
      if (style) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    NodeAssert.ok(style, `${state}: incumbent syntax highlighting did not settle`);
    // The renderer represents a final empty source row explicitly.
    NodeAssert.equal(
      style.text.replace(/\n$/, ""),
      contents.replace(/\n$/, ""),
      `${state}: incumbent text mismatch`,
    );
    NodeFS.writeFileSync(NodePath.join(out, `${state}-style.json`), JSON.stringify(style, null, 2));
    const layout = await evaluate(`(()=>{
      const shadow=window.__p07SourceFixture.el.querySelector('diffs-container').shadowRoot;
      return [...shadow.querySelectorAll('[data-line]')].map(line=>{
        const glyphs=[];
        const walker=document.createTreeWalker(line,NodeFilter.SHOW_TEXT);
        let node;
        let run=0;
        while(node=walker.nextNode()){
          let offset=0;
          for(const char of node.textContent){
            const range=document.createRange();
            range.setStart(node,offset);
            offset+=char.length;
            range.setEnd(node,offset);
            const bounds=range.getBoundingClientRect();
            glyphs.push({char,run,x:bounds.x-${fixtureOrigin.x},y:bounds.y-${fixtureOrigin.y},width:bounds.width});
          }
          run++;
        }
        const style=getComputedStyle(line);
        return {paddingLeft:style.paddingLeft,glyphs};
      })
    })()`);
    NodeFS.writeFileSync(
      NodePath.join(out, `${state}-layout.json`),
      JSON.stringify(layout, null, 2),
    );
    let previous;
    let settled;
    for (let attempt = 0; attempt < 5; attempt += 1) {
      const capture = await call("Page.captureScreenshot", {
        format: "png",
        clip: { ...fixtureOrigin, width: 760, height: 388, scale: 1 },
        captureBeyondViewport: false,
      });
      const current = Buffer.from(capture.data, "base64");
      if (previous?.equals(current)) {
        settled = current;
        break;
      }
      previous = current;
    }
    NodeAssert.ok(settled, `${state}: incumbent source pixels did not settle`);
    const baseline = NodePath.join(out, `${state}-electron.png`);
    const raw = NodePath.join(out, `${state}-electron-display.png`);
    const repeat = NodePath.join(out, `${state}-electron-display-repeat.png`);
    NodeFS.writeFileSync(raw, settled);
    NodeFS.writeFileSync(repeat, previous);
    const normalizedReference = NodeChildProcess.spawnSync(
      args.python,
      [
        normalize,
        "--size",
        "1520",
        "776",
        "--rect",
        "0",
        "0",
        "1520",
        "776",
        "--out",
        baseline,
        raw,
        repeat,
      ],
      { stdio: "inherit" },
    );
    NodeAssert.equal(
      normalizedReference.status,
      0,
      `${state}: incumbent display profile normalization failed`,
    );
    let reference = baseline;
    if (args["window-id"]) {
      const captures = [0, 1, 2].map((index) =>
        NodePath.join(out, `${state}-electron-window-${index}.png`),
      );
      for (const path of captures) {
        const result = NodeChildProcess.spawnSync(
          "screencapture",
          ["-l", args["window-id"], "-o", "-x", path],
          { stdio: "inherit" },
        );
        NodeAssert.equal(result.status, 0, `${state}: Electron window capture failed`);
      }
      reference = NodePath.join(out, `${state}-electron-window-srgb.png`);
      const crop = NodeChildProcess.spawnSync(
        args.python,
        [
          normalize,
          "--size",
          "2200",
          "1560",
          "--rect",
          String(fixtureOrigin.x * 2),
          String(fixtureOrigin.y * 2),
          String((fixtureOrigin.x + 760) * 2),
          String((fixtureOrigin.y + 388) * 2),
          "--out",
          reference,
          ...captures,
        ],
        { stdio: "inherit" },
      );
      NodeAssert.equal(crop.status, 0, `${state}: actual Electron viewport did not settle`);
    }
    const candidate = NodePath.join(out, `${state}-gpui.png`);
    const crop = NodeChildProcess.spawnSync(
      args.python,
      [
        normalize,
        "--size",
        "1584",
        "992",
        "--rect",
        "32",
        "184",
        "1552",
        "960",
        "--out",
        candidate,
        NodePath.join(args.captures, `${state}.png`),
        NodePath.join(args.captures, `${state}-repeat.png`),
      ],
      { stdio: "inherit" },
    );
    NodeAssert.equal(crop.status, 0, `${state}: native source viewport capture failed`);
    const spec = NodePath.join(out, `${state}-spec.json`);
    NodeFS.writeFileSync(
      spec,
      JSON.stringify(
        {
          surface: `source-editor-${state}`,
          viewport: { width: 760, height: 388 },
          components: [
            { id: "source.gutter", rect: { x: 0, y: 0, width: style.gutter.width, height: 388 } },
            {
              id: "source.code",
              rect: { x: style.gutter.width, y: 0, width: 760 - style.gutter.width, height: 388 },
            },
          ],
        },
        null,
        2,
      ),
    );
    const audit = NodeChildProcess.spawnSync(
      args.python,
      [
        compare,
        reference,
        candidate,
        "--spec",
        spec,
        "--out",
        NodePath.join(out, `${state}-audit`),
      ],
      { stdio: "inherit" },
    );
    if (audit.status !== 0) pass = false;
  }
} finally {
  try {
    await evaluate(
      `(()=>{const f=window.__p07SourceFixture;f?.view?.cleanUp();f?.el.remove();delete window.__p07SourceFixture;})()`,
    );
  } finally {
    socket.close();
  }
}
if (!pass) process.exitCode = 1;
