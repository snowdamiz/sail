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

const cases = [];
const bits = (mask, index) => Boolean(mask & (1 << index));
const input = (status, flags) => ({
  status,
  isBusy: bits(flags, 0),
  isDefaultRef: bits(flags, 1),
  hasPrimaryRemote: bits(flags, 2),
  canWriteSourceControl: bits(flags, 3),
  canPublishRepository: bits(flags, 4),
  hasNotice: bits(flags, 5),
});
const status = (mask, provider, pr, delta) => ({
  refName: bits(mask, 0) ? "fixture" : null,
  hasWorkingTreeChanges: bits(mask, 1),
  hasUpstream: bits(mask, 2),
  aheadCount: bits(mask, 3) ? 2 : 0,
  behindCount: bits(mask, 4) ? 3 : 0,
  ...(delta === null ? {} : { aheadOfDefaultCount: delta }),
  ...(provider ? { sourceControlProvider: { kind: provider } } : {}),
  pr: pr ? { state: pr } : null,
});
for (const provider of [null, "gitlab", "fixture-unknown"]) {
  for (const pr of [null, "open", "closed", "merged"]) {
    for (const delta of [null, 0, 4]) {
      for (let mask = 0; mask < 32; mask++) {
        for (let flags = 0; flags < 8; flags++) {
          cases.push(input(status(mask, provider, pr, delta), flags | 8));
        }
      }
    }
  }
}
for (let flags = 0; flags < 64; flags++) {
  cases.push(input(null, flags));
  cases.push(input(status(7, null, null, null), flags));
  cases.push(input(status(5, null, "open", 0), flags));
}
for (const provider of [
  "github",
  "cursor-origin",
  "gitcafe",
  "tanstack-source",
  "forgejo",
  "bitbucket",
  "azure-devops",
]) {
  cases.push(input(status(31, provider, null, null), 12));
  cases.push(input(status(15, provider, null, null), 12));
  cases.push(input(status(13, provider, null, null), 12));
}

const socket = new WebSocket(page.webSocketDebuggerUrl);
let nextId = 0;
const opened = new Promise((resolve, reject) => {
  socket.addEventListener("open", resolve, { once: true });
  socket.addEventListener("error", () => reject(Error("CDP connection failed")), { once: true });
});
await opened;
const evaluate = (expression) =>
  new Promise((resolve, reject) => {
    const id = ++nextId;
    const done = (error, result) => {
      clearTimeout(timer);
      socket.removeEventListener("message", handler);
      if (error) reject(error);
      else resolve(result);
    };
    const timer = setTimeout(() => done(Error("Electron presentation fixture timed out")), 15000);
    const handler = (event) => {
      const m = JSON.parse(event.data);
      if (m.id !== id) return;
      if (m.error || m.result.exceptionDetails) {
        done(
          Error(
            m.error?.message ??
              m.result.exceptionDetails.exception?.description ??
              "Fixture failed",
          ),
        );
      } else {
        done(null, m.result.result.value);
      }
    };
    socket.addEventListener("message", handler);
    socket.send(
      JSON.stringify({
        id,
        method: "Runtime.evaluate",
        params: { expression, returnByValue: true, awaitPromise: true },
      }),
    );
  });
const incumbent = [];
try {
  for (let start = 0; start < cases.length; start += 256) {
    incumbent.push(
      ...(await evaluate(`(async()=>{
      const {buildMenuItems, getMenuActionDisabledReason, resolveQuickAction, hasUsableGitMenuContent} = await import('/src/components/GitActionsControl.logic.ts');
      const {getActiveLocale} = await import('/src/i18n/messages.ts');
      const {DEFAULT_LOCALE} = await import('/src/i18n/locales.ts');
      if (getActiveLocale() !== DEFAULT_LOCALE) throw Error('Use the English Replay fixture');
      return ${JSON.stringify(cases.slice(start, start + 256))}.map(input => {
        const {status, isBusy, isDefaultRef, hasPrimaryRemote, canWriteSourceControl, canPublishRepository, hasNotice} = input;
        const menuItems = buildMenuItems(status, isBusy, hasPrimaryRemote);
        const menu = menuItems.map(item => ({...item, reason:getMenuActionDisabledReason({item,gitStatus:status,isBusy,hasPrimaryRemote})}));
        return {
          menu,
          quick: resolveQuickAction(status,isBusy,isDefaultRef,hasPrimaryRemote),
          hasUsableMenuContent: hasUsableGitMenuContent({menuItems,canWriteSourceControl,canPublishRepository,hasNotice})
        };
      });
    })()`)),
    );
  }
} finally {
  socket.close();
}
const native = NodeChildProcess.spawnSync(NodePath.resolve(args.native), [], {
  input: JSON.stringify(cases),
  encoding: "utf8",
  maxBuffer: 32 * 1024 * 1024,
});
NodeAssert.equal(native.status, 0, native.stderr || "Native presentation fixture failed");
const candidate = JSON.parse(native.stdout);
const results = cases.flatMap((input, i) =>
  NodeUtil.isDeepStrictEqual(incumbent[i], candidate[i])
    ? []
    : [{ index: i, input, incumbent: incumbent[i], candidate: candidate[i] }],
);
const pass =
  incumbent.length === candidate.length &&
  candidate.length === cases.length &&
  results.length === 0;
NodeFS.mkdirSync(args.out, { recursive: true });
for (const [name, value] of [
  ["inputs", cases],
  ["incumbent", incumbent],
  ["candidate", candidate],
  ["report", { pass, cases: cases.length, failures: results }],
]) {
  NodeFS.writeFileSync(NodePath.join(args.out, `${name}.json`), `${JSON.stringify(value)}\n`);
}
console.log(
  JSON.stringify({ pass, cases: cases.length, failures: results.length, firstFailure: results[0] }),
);
if (!pass) process.exitCode = 1;
