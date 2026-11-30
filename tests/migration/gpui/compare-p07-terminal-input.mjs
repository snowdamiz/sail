import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeCrypto from "node:crypto";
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
  "Use the isolated Electron fixture",
);
const cases = [];
const key = (id, code, text, options = {}) =>
  cases.push({
    id,
    kind: "key",
    setup: "",
    code,
    key: text,
    mods: 0,
    action: "press",
    composing: false,
    ...options,
  });
const paste = (id, text, setup = "") => cases.push({ id, kind: "paste", text, setup });
const focus = (id, focused, setup = "") => cases.push({ id, kind: "focus", focused, setup });
const kitty = "\x1b[>31u";
const appCursor = "\x1b[?1h";
const appKeypad = "\x1b[?66h";
const bracketed = "\x1b[?2004h";
const focusMode = "\x1b[?1004h";
for (const [code, text] of [
  ["KeyA", "a"],
  ["KeyZ", "z"],
  ["Digit1", "1"],
  ["Space", " "],
  ["KeyE", "é"],
  ["KeyE", "界"],
  ["Unidentified", "🙂"],
  ["Backspace", "Backspace"],
  ["Enter", "Enter"],
  ["Tab", "Tab"],
  ["Escape", "Escape"],
]) {
  key(`ordinary-${cases.length}`, code, text);
  key(`kitty-${cases.length}`, code, text, { setup: kitty });
}
for (const [code, text] of [
  ["KeyA", "A"],
  ["Digit1", "!"],
  ["Backquote", "~"],
  ["BracketLeft", "{"],
  ["BracketRight", "}"],
  ["Backslash", "|"],
  ["Semicolon", ":"],
  ["Quote", '"'],
  ["Comma", "<"],
  ["Period", ">"],
  ["Slash", "?"],
  ["KeyE", "É"],
]) {
  key(`shift-${cases.length}`, code, text, { mods: 1 });
  key(`kitty-shift-${cases.length}`, code, text, { mods: 1, setup: kitty });
}
for (const arrow of [
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "Home",
  "End",
  "PageUp",
  "PageDown",
  "Insert",
  "Delete",
]) {
  key(`navigation-${arrow}`, arrow, arrow);
  key(`application-${arrow}`, arrow, arrow, { setup: appCursor });
  key(`shift-${arrow}`, arrow, arrow, { mods: 1 });
}
for (const [code, text] of [
  ["Numpad8", "ArrowUp"],
  ["Numpad2", "ArrowDown"],
  ["Numpad4", "ArrowLeft"],
  ["Numpad6", "ArrowRight"],
  ["Numpad5", "Clear"],
  ["Numpad7", "Home"],
  ["Numpad9", "PageUp"],
  ["Numpad0", "Insert"],
  ["NumpadDecimal", "Delete"],
  ["Numpad8", "8"],
  ["NumpadEnter", "Enter"],
  ["NumpadAdd", "+"],
]) {
  key(`keypad-${cases.length}`, code, text);
  key(`application-keypad-${cases.length}`, code, text, { setup: appKeypad });
}
for (const code of ["F1", "F2", "F3", "F4", "F5", "F12"]) {
  key(`function-${code}`, code, code);
  key(`modified-${code}`, code, code, { mods: 1, setup: appKeypad });
}
key("repeat", "KeyA", "a", { action: "repeat" });
key("release", "KeyA", "a", { action: "release" });
key("kitty-repeat", "KeyA", "a", { setup: kitty, action: "repeat" });
key("kitty-release", "KeyA", "a", { setup: kitty, action: "release" });
key("composing", "KeyE", "é", { composing: true });
key("dead-key", "KeyE", "Dead", { composing: true });
key("option", "KeyE", "´", { mods: 4 });
key("control", "KeyA", "a", { mods: 2 });
key("super", "KeyA", "a", { mods: 8, setup: kitty });
key("caps-lock", "KeyA", "A", { mods: 16, setup: kitty });
key("num-lock", "Numpad1", "1", { mods: 32, setup: kitty });
key("missing-physical-code", "", "Backspace");
for (const [id, text] of [
  ["empty", ""],
  ["ascii", "fixture data"],
  ["line-ending", "first\nsecond\r\nthird"],
  ["unicode", "\uFEFFé 界 e\u0301 🙂"],
  ["large", "fixture row é界\n".repeat(8192)],
]) {
  paste(`paste-${id}`, text);
  paste(`bracketed-${id}`, text, bracketed);
}
focus("focus-disabled-gain", true);
focus("focus-disabled-loss", false);
focus("focus-enabled-gain", true, focusMode);
focus("focus-enabled-loss", false, focusMode);
focus("focus-disabled-again", true, `${focusMode}\x1b[?1004l`);

const pages = await fetch(new URL("/json/list", args.cdp)).then((response) => response.json());
const page = pages.find(
  (candidate) =>
    candidate.type === "page" &&
    candidate.url.startsWith("sail-dev://app/") &&
    decodeURIComponent(candidate.url).includes(args.thread),
);
NodeAssert.ok(page, "Open the selected Replay fixture in Electron first");
const socket = new WebSocket(page.webSocketDebuggerUrl);
const receipt = await new Promise((resolveReceipt, reject) => {
  const timer = setTimeout(() => reject(new Error("Electron input fixture timed out")), 30000);
  socket.addEventListener(
    "error",
    () => {
      clearTimeout(timer);
      reject(new Error("CDP connection failed"));
    },
    { once: true },
  );
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    if (message.id !== 1) return;
    clearTimeout(timer);
    if (message.error || message.result.exceptionDetails)
      reject(
        new Error(
          message.error?.message ??
            message.result.exceptionDetails.exception?.description ??
            "Electron input fixture failed",
        ),
      );
    else resolveReceipt(message.result.result.value);
  });
  socket.addEventListener(
    "open",
    () =>
      socket.send(
        JSON.stringify({
          id: 1,
          method: "Runtime.evaluate",
          params: {
            expression: `(async () => {
      const cases = ${JSON.stringify(cases)};
      const {GhosttyTerminalCore} = await import('/src/terminal/ghostty/core.ts');
      const {ghosttyKeyForEvent, loadGhosttyKeyboardLayoutMap} = await import('/src/terminal/ghostty/keyCodes.ts');
      const layoutMap = await loadGhosttyKeyboardLayoutMap();
      const theme = {foreground:{r:238,g:238,b:238},background:{r:8,g:8,b:8},cursor:{r:180,g:203,b:255},palette:Array.from({length:16},()=>({r:0,g:0,b:0}))};
      const outputs = [];
      for (const c of cases) {
        const core = await GhosttyTerminalCore.create(80,24,8,16,theme,()=>{});
        try {
          await Promise.resolve();
          core.write(c.setup);
          let normalizedKey = null, encoded, layoutCharacter = null;
          if (c.kind === 'key') {
            const event = {code:c.code,key:c.key,shiftKey:!!(c.mods&1),ctrlKey:!!(c.mods&2),altKey:!!(c.mods&4),metaKey:!!(c.mods&8),repeat:c.action==='repeat',isComposing:c.composing,getModifierState:name=>name==='CapsLock'?!!(c.mods&16):name==='NumLock'?!!(c.mods&32):false};
            const layout = layoutMap?.get(c.code);
            layoutCharacter = layout && [...layout].length === 1 ? layout : null;
            normalizedKey = ghosttyKeyForEvent(event);
            encoded = core.encodeKey(event,c.action==='release'?'release':'press');
          } else if (c.kind === 'paste') encoded=core.encodePaste(c.text);
          else encoded=core.encodeFocus(c.focused);
          outputs.push({id:c.id,normalizedKey,encoded,layoutCharacter});
        } finally {core.dispose();}
      }
      return {macos:navigator.platform.includes('Mac'),outputs};
    })()`,
            awaitPromise: true,
            returnByValue: true,
          },
        }),
      ),
    { once: true },
  );
}).finally(() => socket.close());
const incumbent = receipt.outputs;
const nativeInput = cases.map((c, index) => ({
  ...c,
  macos: receipt.macos,
  layoutCharacter: incumbent[index].layoutCharacter,
}));
const native = NodeChildProcess.spawnSync(NodePath.resolve(args.native), [], {
  input: JSON.stringify(nativeInput),
  encoding: "utf8",
  maxBuffer: 8 * 1024 * 1024,
});
NodeAssert.equal(native.status, 0, native.stderr || "Native input fixture failed");
const candidate = JSON.parse(native.stdout);
NodeAssert.equal(candidate.length, cases.length);
const describe = (text) => ({
  bytes: Buffer.byteLength(text),
  sha256: NodeCrypto.createHash("sha256").update(text).digest("hex"),
});
const results = incumbent.map((reference, i) => {
  const actual = candidate[i];
  NodeAssert.equal(actual.id, reference.id);
  const pass =
    actual.normalizedKey === reference.normalizedKey && actual.encoded === reference.encoded;
  return {
    id: reference.id,
    pass,
    incumbent: describe(reference.encoded),
    native: describe(actual.encoded),
    incumbentKey: reference.normalizedKey,
    nativeKey: actual.normalizedKey,
    ...(!pass && reference.encoded.length < 128 && actual.encoded.length < 128
      ? { expected: reference.encoded, actual: actual.encoded }
      : {}),
  };
});
const report = {
  pass: results.every((result) => result.pass),
  cases: results.length,
  matches: results.filter((result) => result.pass).length,
  totalBytes: results.reduce((sum, result) => sum + result.incumbent.bytes, 0),
  results,
};
NodeFS.mkdirSync(args.out, { recursive: true });
NodeFS.writeFileSync(
  NodePath.resolve(args.out, "report.json"),
  `${JSON.stringify(report, null, 2)}\n`,
);
console.log(
  JSON.stringify(
    {
      pass: report.pass,
      cases: report.cases,
      matches: report.matches,
      totalBytes: report.totalBytes,
      differences: results.filter((result) => !result.pass),
    },
    null,
    2,
  ),
);
if (!report.pass) process.exitCode = 1;
