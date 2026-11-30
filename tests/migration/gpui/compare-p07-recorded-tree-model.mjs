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
const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (p) =>
    p.type === "page" &&
    p.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(p.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the selected Replay fixture in Electron first");

const paths = [
  [],
  ["src/math.ts"],
  ["src/b.ts", "src/a.ts", "docs/guides/a.md", "README.md"],
  ["README.md", "docs/guides/a.md", "src/a.ts", "src/b.ts"],
  ["src/inner/a.ts", "src/inner/b.ts", "src/c.ts", "tests/a.test.ts"],
  ["item10.txt", "item2.txt", "src/z.ts", "src/a.ts"],
  ["src/a.ts", "src/a.ts"],
  ["src/a.ts", "src/a.ts/child.txt", "other/a.ts\u200b", "src/a.ts"],
  ["src/a.ts/child.txt", "src/a.ts", "src/a.ts\u200b", "OTHER/A.TS\u200b\u200b"],
  ["nested/dir/file", "nested", "nested/dir", "later.txt"],
  ["src/é.ts", "src/α.ts", "z.ts", "src/file with spaces.md"],
];
const statuses = ["added", "modified", "deleted", "renamed"];
const cases = paths.flatMap((names) =>
  statuses.map((_, offset) =>
    names.map((path, index) => ({
      path,
      index,
      status: statuses[(index + offset) % statuses.length],
    })),
  ),
);
const socket = new WebSocket(page.webSocketDebuggerUrl);
const incumbent = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(Error("Electron recorded tree fixture timed out")), 15000);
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
    if (m.error || m.result.exceptionDetails) {
      reject(
        Error(
          m.error?.message ?? m.result.exceptionDetails.exception?.description ?? "Fixture failed",
        ),
      );
    } else resolve(m.result.result.value);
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
        const source=await fetch('/src/pierre-icons.ts').then(r=>r.text());
        const modulePath=source.match(/from "([^"\\n]*@pierre_trees\\.js[^"\\n]*)"/)?.[1];
        if(!modulePath?.startsWith('/node_modules/.vite/deps/'))throw Error('Missing incumbent tree module');
        const {FileTree}=await import(modulePath);
        const {PIERRE_TREE_UNSAFE_CSS}=await import('/src/pierre-tree-theme.ts');
        const {diffFileTreeEntries,diffFileTreeModel,compareDiffFileTreeEntries}=await import('/src/components/diffs/diffFileTree.logic.ts');
        const component=await fetch('/src/components/diffs/DiffFileTree.tsx').then(r=>r.text());
        const orderPath=component.match(/import\\s*\\{[^}]*diffFileTreePositions[^}]*\\}\\s*from\\s*"([^"]+)"/)?.[1];
        if(!orderPath?.startsWith('/'))throw Error('Missing incumbent diff ordering module');
        const {diffFileTreePositions}=await import(orderPath);
        const types={added:'new',modified:'change',deleted:'deleted',renamed:'rename-changed'};
        return ${JSON.stringify(cases)}.map(test=>{
          const entries=diffFileTreeEntries(test.map(file=>({name:file.path,type:types[file.status]})));
          const presented=diffFileTreeModel(entries.map(entry=>entry.path));
          const positions=diffFileTreePositions(presented.paths);
          const files=entries.map(entry=>({
            modelPath:presented.modelPath(entry.path),realPath:entry.path,status:entry.status,
            index:test.find(file=>file.path===entry.path).index
          }));
          const model=new FileTree({
            density:'compact',flattenEmptyDirectories:true,initialExpansion:'open',
            icons:presented.icons, paths:presented.paths,search:false,
            sort:compareDiffFileTreeEntries(()=>positions),unsafeCSS:PIERRE_TREE_UNSAFE_CSS
          });
          model.setGitStatus(entries.map(entry=>({path:presented.modelPath(entry.path),status:entry.status})));
          try {
            const rows=model.getVisibleRows(0,model.getVisibleCount()).map(row=>({
              path:row.path,segments:row.flattenedSegments?.map(segment=>segment.name)??[row.name],
              kind:row.kind,depth:row.depth,hasChildren:row.hasChildren,isExpanded:row.isExpanded,
              isSelected:row.isSelected,ignored:false
            }));
            return {files,rows};
          } finally {model.cleanUp();}
        });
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
  input: JSON.stringify(cases),
  encoding: "utf8",
  maxBuffer: 4 * 1024 * 1024,
});
NodeAssert.equal(native.status, 0, native.stderr || "Native recorded tree fixture failed");
const candidate = JSON.parse(native.stdout);
const failures = cases.flatMap((input, index) =>
  NodeUtil.isDeepStrictEqual(incumbent[index], candidate[index])
    ? []
    : [{ index, input, incumbent: incumbent[index], candidate: candidate[index] }],
);
const pass =
  incumbent.length === candidate.length &&
  candidate.length === cases.length &&
  failures.length === 0;
NodeFS.mkdirSync(args.out, { recursive: true });
for (const [name, data] of [
  ["inputs", cases],
  ["incumbent", incumbent],
  ["candidate", candidate],
  ["report", { pass, cases: cases.length, failures }],
]) {
  NodeFS.writeFileSync(
    NodePath.join(args.out, `${name}.json`),
    `${JSON.stringify(data, null, 2)}\n`,
  );
}
console.log(
  JSON.stringify({
    pass,
    cases: cases.length,
    failures: failures.length,
    firstFailure: failures[0],
  }),
);
if (!pass) process.exitCode = 1;
