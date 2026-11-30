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
for (const key of ["cdp", "thread", "native", "out"]) NodeAssert.ok(args[key], `Missing --${key}`);
NodeAssert.ok(
  ["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname),
  "Use the isolated Electron fixture",
);
const fixture = JSON.parse(
  NodeFS.readFileSync(new URL("./p07-workspace-tree.json", import.meta.url), "utf8"),
);
const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (p) =>
    p.type === "page" &&
    p.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(p.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the selected Replay fixture in Electron first");
const socket = new WebSocket(page.webSocketDebuggerUrl);
const incumbent = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(Error("Electron tree fixture timed out")), 15000);
  socket.addEventListener(
    "error",
    () => {
      clearTimeout(timer);
      reject(Error("CDP connection failed"));
    },
    { once: true },
  );
  socket.addEventListener("message", (event) => {
    const m = JSON.parse(event.data);
    if (m.id !== 1) return;
    clearTimeout(timer);
    if (m.error || m.result.exceptionDetails)
      reject(
        Error(
          m.error?.message ??
            m.result.exceptionDetails.exception?.description ??
            "Electron tree fixture failed",
        ),
      );
    else resolve(m.result.result.value);
  });
  socket.addEventListener(
    "open",
    () =>
      socket.send(
        JSON.stringify({
          id: 1,
          method: "Runtime.evaluate",
          params: {
            expression: `(async()=>{
    const fixture=${JSON.stringify(fixture)};
    const source=await fetch('/src/pierre-icons.ts').then(r=>r.text());
    const modulePath=source.match(/from "([^"\\n]*@pierre_trees\\.js[^"\\n]*)"/)?.[1];
    if(!modulePath?.startsWith('/node_modules/.vite/deps/'))throw Error('Missing incumbent tree module');
    const {FileTree}=await import(modulePath);
    const {T3_PIERRE_ICONS}=await import('/src/pierre-icons.ts');
    const {PIERRE_TREE_UNSAFE_CSS}=await import('/src/pierre-tree-theme.ts');
    const path=e=>e.kind==='directory'?e.path+'/':e.path;
    const dirs=fixture.entries.filter(e=>e.kind==='directory');
    const ignored=new Set(fixture.entries.filter(e=>e.ignored).map(path));
    const model=new FileTree({density:'compact',fileTreeSearchMode:'hide-non-matches',flattenEmptyDirectories:true,initialExpansion:'closed',icons:T3_PIERRE_ICONS,paths:fixture.entries.map(path),search:false,unsafeCSS:PIERRE_TREE_UNSAFE_CSS});
    model.setGitStatus([...ignored].map(path=>({path,status:'ignored'})));
    const select=path=>{for(const prior of model.getSelectedPaths())model.getItem(prior)?.deselect();model.getItem(path)?.select()};
    const states=[];
    try {
      for(const step of fixture.steps){
        if(step.kind==='expand')model.getItem(step.path)?.expand();
        else if(step.kind==='collapse')model.getItem(step.path)?.collapse();
        else if(step.kind==='select')select(step.path);
        else if(step.kind==='reveal'){model.closeSearch();const segments=step.path.split('/');for(let i=1;i<segments.length;i++)model.getItem(segments.slice(0,i).join('/')+'/')?.expand();select(step.path);}
        else if(step.kind==='search'){if(step.query.trim())model.setSearch(step.query);else model.closeSearch();}
        else if(step.kind==='expandAll')for(const dir of dirs.filter(e=>!e.ignored))model.getItem(path(dir))?.expand();
        else if(step.kind==='collapseAll')for(const dir of dirs)model.getItem(path(dir))?.collapse();
        const noMatch=model.getSearchValue().trim() && model.getSearchMatchingPaths().length===0;
        const rows=noMatch?[]:model.getVisibleRows(0,model.getVisibleCount());
        states.push(rows.map(row=>({path:row.path,segments:row.flattenedSegments?.map(x=>x.name)??[row.name],kind:row.kind,depth:row.depth,hasChildren:row.hasChildren,isExpanded:row.isExpanded,isSelected:row.isSelected,ignored:ignored.has(row.path)||!!row.flattenedSegments?.some(s=>ignored.has(s.path))})));
      }
      return states;
    } finally {model.cleanUp();}
  })()`,
            returnByValue: true,
            awaitPromise: true,
          },
        }),
      ),
    { once: true },
  );
}).finally(() => socket.close());
const native = NodeChildProcess.spawnSync(NodePath.resolve(args.native), [], {
  encoding: "utf8",
  maxBuffer: 4 * 1024 * 1024,
});
NodeAssert.equal(native.status, 0, native.stderr || "Native tree fixture failed");
const candidate = JSON.parse(native.stdout);
const results = fixture.steps.map((step, i) => ({
  index: i,
  kind: step.kind,
  pass: NodeUtil.isDeepStrictEqual(incumbent[i], candidate[i]),
}));
const pass =
  incumbent.length === candidate.length &&
  candidate.length === fixture.steps.length &&
  results.every((result) => result.pass);
NodeFS.mkdirSync(args.out, { recursive: true });
for (const [name, data] of [
  ["incumbent", incumbent],
  ["candidate", candidate],
  ["report", { pass, results }],
])
  NodeFS.writeFileSync(
    NodePath.join(args.out, `${name}.json`),
    `${JSON.stringify(data, null, 2)}\n`,
  );
console.log(
  JSON.stringify({
    pass,
    states: results.length,
    matches: results.filter((r) => r.pass).length,
    failures: results.filter((r) => !r.pass),
  }),
);
if (!pass) process.exitCode = 1;
