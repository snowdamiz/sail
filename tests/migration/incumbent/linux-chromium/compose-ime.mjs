import * as NodeAssert from "node:assert/strict";
import * as NodeEvents from "node:events";
import * as NodeFS from "node:fs";

const { path, marker, editor } = JSON.parse(NodeFS.readFileSync(0, "utf8"));
const port = 47725;
const response = await fetch(`http://127.0.0.1:${port}/json/list`, {
  signal: AbortSignal.timeout(5000),
});
NodeAssert.ok(response.ok);
const [target, ...duplicates] = (await response.json()).filter(
  (page) => page.type === "page" && page.url === `http://127.0.0.1:47717${path}`,
);
NodeAssert.ok(target && duplicates.length === 0);
NodeAssert.ok(new URL(target.webSocketDebuggerUrl).host === `127.0.0.1:${port}`);
const client = new WebSocket(target.webSocketDebuggerUrl);
let nextId = 0;
let dispatchRequests = 0;
client.addEventListener("message", (event) => {
  const frame = JSON.parse(event.data);
  if (
    frame.method === "Network.webSocketFrameSent" &&
    frame.params.response.payloadData.includes('"tag":"orchestration.dispatchCommand"')
  ) {
    dispatchRequests += 1;
  }
});

async function call(method, params) {
  const id = ++nextId;
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 5000);
  const reply = new Promise((resolve, reject) => {
    client.addEventListener(
      "message",
      (event) => {
        const frame = JSON.parse(event.data);
        if (frame.id !== id) return;
        if (frame.error) reject(new Error(`${method}: ${frame.error.message}`));
        else resolve(frame.result);
      },
      { signal: controller.signal },
    );
    controller.signal.addEventListener(
      "abort",
      () => reject(new Error(`Timed out waiting for ${method}`)),
      { once: true },
    );
  });
  try {
    client.send(JSON.stringify({ id, method, params }));
    return await reply;
  } finally {
    clearTimeout(timer);
    controller.abort();
  }
}

async function evaluate(expression) {
  const result = await call("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
  });
  NodeAssert.ok(!result.exceptionDetails);
  return result.result.value;
}

try {
  await NodeEvents.once(client, "open", { signal: AbortSignal.timeout(5000) });
  NodeAssert.equal(
    await evaluate(`window.composerFixtureIme.marker`),
    marker,
    "IME attachment must target the page prepared by the Browser panel",
  );
  NodeAssert.equal(
    await evaluate(`document.activeElement.matches(${JSON.stringify(editor)})`),
    true,
  );
  await call("Network.enable", {});
  for (const text of ["nihon", "日本"]) {
    await call("Input.imeSetComposition", {
      text,
      selectionStart: text.length,
      selectionEnd: text.length,
    });
  }
  for (const type of ["rawKeyDown", "keyUp"]) {
    await call("Input.dispatchKeyEvent", {
      type,
      key: "Enter",
      code: "Enter",
      windowsVirtualKeyCode: 13,
    });
  }
  const observed = `({
    events: window.composerFixtureIme.events,
    editor: document.querySelector(${JSON.stringify(editor)}).innerText.trim(),
  })`;
  const before = await evaluate(observed);
  NodeAssert.deepEqual(before, {
    events: [
      { type: "compositionstart", data: "", trusted: true },
      { type: "compositionupdate", data: "nihon", trusted: true },
      { type: "compositionupdate", data: "日本", trusted: true },
      { type: "keydown", key: "Enter", composing: true, trusted: true },
    ],
    editor: "日本",
  });
  NodeAssert.equal(dispatchRequests, 0);
  await call("Input.insertText", { text: "日本語" });
  const after = await evaluate(observed);
  NodeAssert.equal(after.editor, "日本語");
  NodeAssert.deepEqual(after.events.slice(0, before.events.length), before.events);
  const committed = after.events.slice(before.events.length);
  NodeAssert.deepEqual(committed[0], {
    type: "compositionupdate",
    data: "日本語",
    trusted: true,
  });
  NodeAssert.ok(
    committed.some((event) => event.type === "compositionend" && event.data === "日本語"),
  );
  const inputs = await evaluate("window.composerFixtureIme.inputs");
  NodeAssert.ok(inputs.some((event) => event.data === "日本語" && event.trusted));
  await evaluate("document.fonts.ready.then(() => true)");
  await call("DOM.enable", {});
  await call("CSS.enable", {});
  const { root } = await call("DOM.getDocument", { depth: 0 });
  const { nodeId } = await call("DOM.querySelector", { nodeId: root.nodeId, selector: editor });
  NodeAssert.ok(nodeId);
  const { fonts } = await call("CSS.getPlatformFontsForNode", { nodeId });
  const resolvedFont = fonts.find((font) => font.familyName === "Noto Sans CJK JP");
  NodeAssert.ok(
    resolvedFont?.glyphCount === 3,
    "The committed Japanese glyphs must use the pinned font",
  );
  NodeAssert.equal(dispatchRequests, 0);
  process.stdout.write(
    JSON.stringify({
      before,
      after,
      inputs,
      dispatchRequests,
      renderedFont: { family: resolvedFont.familyName, glyphCount: resolvedFont.glyphCount },
    }) + "\n",
  );
} finally {
  client.close();
}
