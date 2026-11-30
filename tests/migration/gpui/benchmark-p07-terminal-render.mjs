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
for (const field of ["cdp", "thread", "native", "out"])
  NodeAssert.ok(args[field], `Missing --${field}`);
NodeAssert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(args.cdp).hostname));
const fixture = JSON.parse(
  NodeFS.readFileSync(new URL("./p07-terminal-frames.json", import.meta.url), "utf8"),
);
const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (candidate) =>
    candidate.type === "page" &&
    candidate.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(candidate.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the isolated Electron terminal fixture first");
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
let sequence = 0;
function evaluate(expression) {
  return new Promise((resolve, reject) => {
    const id = ++sequence;
    const receive = (event) => {
      const message = JSON.parse(event.data);
      if (message.id !== id) return;
      clearTimeout(timer);
      socket.removeEventListener("message", receive);
      if (message.error || message.result?.exceptionDetails)
        reject(Error("Electron fixture evaluation failed"));
      else resolve(message.result.result.value);
    };
    const timer = setTimeout(() => {
      socket.removeEventListener("message", receive);
      reject(Error("Electron benchmark timed out"));
    }, 60000);
    socket.addEventListener("message", receive);
    socket.send(
      JSON.stringify({
        id,
        method: "Runtime.evaluate",
        params: { expression, awaitPromise: true, returnByValue: true },
      }),
    );
  });
}
const rounds = 10;
const pairs = 5;
async function incumbent() {
  return evaluate(`(async()=>{
    const fixture=${JSON.stringify(fixture)};
    const { GhosttyTerminalCore } = await import('/src/terminal/ghostty/core.ts');
    const { renderGhosttySnapshot } = await import('/src/terminal/ghostty/renderer.ts');
    const rgb=n=>({r:n>>>16&255,g:n>>>8&255,b:n&255});
    const core=await GhosttyTerminalCore.create(fixture.cols,fixture.rows,fixture.cellWidth,fixture.cellHeight,{foreground:rgb(fixture.foreground),background:rgb(fixture.background),cursor:rgb(fixture.cursor),palette:fixture.palette.map(rgb)},()=>{});
    try {
      const frames=[];
      for(const step of fixture.steps){
        if(step.kind==='append')core.write(step.data);
        else if(step.kind==='reset')core.resetAndWrite(step.data);
        else if(step.kind==='resize')core.resize(step.cols,step.rows,fixture.cellWidth,fixture.cellHeight);
        const frame=core.snapshot();frames.push({...frame,rowData:[...frame.rowData]});
      }
      const samplesMs=[];
      let checksum;
      for(let round=0;round<${rounds}+3;round++){
        const start=performance.now();
        const images=frames.map(snapshot=>{
          const tile=document.createElement('canvas');tile.width=256;tile.height=192;
          const context=tile.getContext('2d',{colorSpace:'srgb',willReadFrequently:false});
          context.scale(2,2);
          renderGhosttySnapshot({context,snapshot,metrics:{width:8,height:16,baseline:12},fontSize:12,fontFamily:'Menlo',padding:4,forceFull:true,cursorOn:true,focused:true});
          return context.getImageData(0,0,256,192).data;
        });
        const elapsed=performance.now()-start;
        let hash=2166136261;
        for(const bytes of images){
          if(bytes.length!==256*192*4)throw Error('Invalid bitmap');
          for(const byte of bytes)hash=Math.imul(hash^byte,16777619)>>>0;
        }
        if(checksum!==undefined&&checksum!==hash)throw Error('Nonrepeatable bitmap');
        checksum=hash;
        if(round>=3)samplesMs.push(elapsed);
      }
      return {samplesMs,checksum,frames:frames.length,bytes:frames.length*256*192*4};
    }finally{core.dispose()}
  })()`);
}
function candidate() {
  const result = NodeChildProcess.spawnSync(
    NodePath.resolve(args.native),
    ["--benchmark", String(rounds)],
    { encoding: "utf8", timeout: 60000 },
  );
  NodeAssert.equal(result.status, 0, result.stderr || "Native terminal benchmark failed");
  return JSON.parse(result.stdout);
}
function validate(result) {
  NodeAssert.equal(result.frames, fixture.steps.length);
  NodeAssert.equal(result.bytes, fixture.steps.length * 256 * 192 * 4);
  NodeAssert.equal(result.samplesMs.length, rounds);
  NodeAssert.ok(result.samplesMs.every((value) => Number.isFinite(value) && value > 0));
}
const runs = [];
try {
  for (let index = 0; index < pairs; index++) {
    const baseline = await incumbent();
    const native = candidate();
    validate(baseline);
    validate(native);
    NodeAssert.equal(native.checksum, baseline.checksum, "Rendered fixture pixels must match");
    runs.push({ baseline, native });
  }
} finally {
  socket.close();
}
const summarize = (key) => {
  const values = runs.flatMap((run) => run[key].samplesMs).toSorted((a, b) => a - b);
  return {
    samples: values.length,
    minMs: values[0],
    medianMs: (values[values.length / 2 - 1] + values[values.length / 2]) / 2,
    p95Ms: values[Math.ceil(values.length * 0.95) - 1],
    maxMs: values.at(-1),
  };
};
const baseline = summarize("baseline"),
  native = summarize("native");
const report = {
  surface: "p07-terminal-full-raster-with-cpu-readback",
  framesPerSample: fixture.steps.length,
  bytesPerSample: fixture.steps.length * 256 * 192 * 4,
  baseline,
  native,
  p95Ratio: native.p95Ms / baseline.p95Ms,
  runs,
};
NodeFS.writeFileSync(NodePath.resolve(args.out), JSON.stringify(report, null, 2) + "\n", {
  flag: "wx",
});
console.log(JSON.stringify({ baseline, native, p95Ratio: report.p95Ratio }));
