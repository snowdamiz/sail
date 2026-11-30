const NodeFS = require("node:fs");
const NodePath = require("node:path");
const NodeChildProcess = require("node:child_process");
const { app, BrowserWindow } = require("electron");

const out = NodePath.resolve(process.argv[2]);
NodeFS.mkdirSync(out);
app.setPath("userData", NodePath.join(out, "electron-state"));
app.commandLine.appendSwitch("force-device-scale-factor", "2");

async function capture() {
  const systemFont = process.argv.includes("--system");
  const weight = Number(
    process.argv.find((arg) => arg.startsWith("--weight="))?.split("=")[1] ?? 400,
  );
  if (![400, 500, 600].includes(weight) || (!systemFont && weight !== 400))
    throw Error("Unsupported font weight");
  const characters = systemFont
    ? weight === 400
      ? ["s", "r", "c", "m", "W", "2", ".", "a"]
      : ["F", "i", "l", "e", "s", "M", "1", "W"]
    : ["e", "x", "1", "f", "M", "g", "(", "λ"];
  const font = systemFont
    ? `${weight} 12px/24px -apple-system,system-ui,sans-serif`
    : "13px/20px Menlo";
  const cells = [];
  for (const [background, colors] of [
    ["#000000", ["#ffffff", "#ff678d", "#9b9b9b"]],
    ["#ffffff", ["#000000", "#ff678d", "#9b9b9b"]],
  ]) {
    for (const color of colors) {
      for (const character of characters) {
        for (let subpixel = 0; subpixel < 4; subpixel++) {
          const index = cells.length;
          cells.push({
            character,
            color,
            smoothing: "antialiased",
            background,
            subpixel,
            x: (index % 16) * 32,
            y: Math.floor(index / 16) * 32,
          });
        }
      }
    }
  }
  const width = 512;
  const height = Math.ceil(cells.length / 16) * 32;
  const window = new BrowserWindow({
    width: width + 32,
    height: height + 64,
    useContentSize: true,
    show: false,
    frame: false,
    backgroundColor: "#000000",
    webPreferences: { backgroundThrottling: false },
  });
  const html = `<!doctype html><style>body{margin:0;background:#000;overflow:hidden}div{position:absolute;width:32px;height:32px}span{position:absolute;font:${font};white-space:pre}</style>${cells.map((cell) => `<div style="left:${16 + cell.x}px;top:${48 + cell.y}px;background:${cell.background}"><span style="left:${8 + cell.subpixel / 8}px;top:5px;color:${cell.color};-webkit-font-smoothing:${cell.smoothing}">${cell.character}</span></div>`).join("")}`;
  await window.loadURL(`data:text/html;charset=utf-8,${encodeURIComponent(html)}`);
  await window.webContents.executeJavaScript(
    "document.fonts.ready.then(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))",
  );
  const actual = await window.webContents.executeJavaScript(
    "({scale:devicePixelRatio, width:innerWidth, height:innerHeight})",
  );
  if (actual.scale !== 2 || actual.width !== width + 32 || actual.height !== height + 64) {
    throw Error(`Unexpected fixture viewport: ${JSON.stringify(actual)}`);
  }
  window.webContents.debugger.attach("1.3");
  await window.webContents.debugger.sendCommand("DOM.enable");
  await window.webContents.debugger.sendCommand("CSS.enable");
  const { root } = await window.webContents.debugger.sendCommand("DOM.getDocument");
  const { nodeId } = await window.webContents.debugger.sendCommand("DOM.querySelector", {
    nodeId: root.nodeId,
    selector: "span",
  });
  const { fonts } = await window.webContents.debugger.sendCommand("CSS.getPlatformFontsForNode", {
    nodeId,
  });
  window.webContents.debugger.detach();
  const baseline = await window.webContents.executeJavaScript(
    `(() => {const span=document.createElement('span');span.style.cssText='left:0;top:5px;visibility:hidden';span.textContent='x';const marker=document.createElement('i');marker.style.cssText='display:inline-block;height:0;width:0;vertical-align:baseline';span.append(marker);document.body.append(span);const result=marker.getBoundingClientRect().top;span.remove();return result;})()`,
  );
  const rect = { x: 16, y: 48, width, height };
  const first = (await window.webContents.capturePage(rect)).toPNG({ scaleFactor: 2 });
  const second = (await window.webContents.capturePage(rect)).toPNG({ scaleFactor: 2 });
  if (!first.equals(second)) throw Error("Electron glyph fixture did not settle");
  NodeFS.writeFileSync(NodePath.join(out, "electron.png"), first);
  const canvasMask = await window.webContents.executeJavaScript(`(() => {
    const canvas = document.createElement("canvas");
    canvas.width = 1024;
    canvas.height = 128;
    const context = canvas.getContext("2d", { colorSpace: "srgb" });
    context.fillStyle = "#000";
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.scale(2, 2);
    context.font = ${JSON.stringify(systemFont ? `${weight} 12px -apple-system,system-ui,sans-serif` : "13px Menlo")};
    context.fillStyle = "#fff";
    for (const cell of ${JSON.stringify(cells.slice(0, 32))}) {
      context.fillText(cell.character, cell.x + 8 + cell.subpixel / 8, cell.y + ${baseline});
    }
    return canvas.toDataURL("image/png").split(",")[1];
  })()`);
  NodeFS.writeFileSync(NodePath.join(out, "canvas-masks.png"), Buffer.from(canvasMask, "base64"));
  if (process.argv.includes("--actual-window")) {
    window.showInactive();
    await window.webContents.executeJavaScript(
      "new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))",
    );
    const ownedWindow = NodeChildProcess.spawnSync(
      "swift",
      [
        "-e",
        `import CoreGraphics
import Foundation
let pid = Int(CommandLine.arguments[1])!
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
let ids = windows.filter {
  ($0[kCGWindowOwnerPID as String] as? Int) == pid &&
  ($0[kCGWindowLayer as String] as? Int) == 0 &&
  ($0[kCGWindowBounds as String] as? [String: CGFloat])?["Width"] == 544 &&
  ($0[kCGWindowBounds as String] as? [String: CGFloat])?["Height"] == ${height + 64}
}.compactMap { $0[kCGWindowNumber as String] as? Int }
guard ids.count == 1 else { fatalError("Expected one owned glyph window") }
print(ids[0])`,
        String(process.pid),
      ],
      { encoding: "utf8", timeout: 10000 },
    );
    if (ownedWindow.status !== 0)
      throw Error(ownedWindow.stderr || "Could not resolve owned Electron window");
    const id = ownedWindow.stdout.trim();
    for (let index = 0; index < 3; index++) {
      const path = NodePath.join(out, `electron-window-${index}.png`);
      const capture = NodeChildProcess.spawnSync("screencapture", ["-l", id, "-o", "-x", path]);
      if (capture.status !== 0) throw Error("Electron window capture failed");
    }
  }
  NodeFS.writeFileSync(
    NodePath.join(out, "cells.json"),
    JSON.stringify(
      {
        width,
        height,
        cells,
        fonts,
        font: systemFont ? "system" : "menlo",
        weight,
        baseline,
        electron: process.versions.electron,
        chromium: process.versions.chrome,
      },
      null,
      2,
    ),
  );
  window.destroy();
}
app
  .whenReady()
  .then(capture)
  .then(
    () => app.exit(0),
    (error) => {
      console.error(error);
      app.exit(1);
    },
  );
