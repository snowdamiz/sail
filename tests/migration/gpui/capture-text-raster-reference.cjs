const NodeFS = require("node:fs");
const NodePath = require("node:path");
const { app, BrowserWindow } = require("electron");

const out = NodePath.resolve(process.argv[2]);
NodeFS.mkdirSync(out);
app.setPath("userData", NodePath.join(out, "electron-state"));
app.commandLine.appendSwitch("force-device-scale-factor", "2");

async function capture() {
  const characters = ["e", "x", "1", "f", "M", "g", "(", "λ"];
  const cells = [];
  for (const smoothing of ["antialiased", "auto"]) {
    for (const color of ["#ffffff", "#ff678d", "#9b9b9b"]) {
      for (const character of characters) {
        for (let subpixel = 0; subpixel < 4; subpixel++) {
          const index = cells.length;
          cells.push({
            character,
            color,
            smoothing,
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
    width,
    height,
    useContentSize: true,
    show: false,
    backgroundColor: "#000000",
    webPreferences: { backgroundThrottling: false },
  });
  const html = `<!doctype html><style>body{margin:0;background:#000;overflow:hidden}span{position:absolute;font:13px/20px Menlo;white-space:pre}</style>${cells.map((cell) => `<span style="left:${cell.x + 8 + cell.subpixel / 8}px;top:${cell.y + 5}px;color:${cell.color};-webkit-font-smoothing:${cell.smoothing}">${cell.character}</span>`).join("")}`;
  await window.loadURL(`data:text/html;charset=utf-8,${encodeURIComponent(html)}`);
  await window.webContents.executeJavaScript(
    "document.fonts.ready.then(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))",
  );
  const actual = await window.webContents.executeJavaScript(
    "({scale:devicePixelRatio, width:innerWidth, height:innerHeight})",
  );
  if (actual.scale !== 2 || actual.width !== width || actual.height !== height) {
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
  const first = (await window.webContents.capturePage()).toPNG({ scaleFactor: 2 });
  const second = (await window.webContents.capturePage()).toPNG({ scaleFactor: 2 });
  if (!first.equals(second)) throw Error("Electron glyph fixture did not settle");
  NodeFS.writeFileSync(NodePath.join(out, "electron.png"), first);
  NodeFS.writeFileSync(
    NodePath.join(out, "cells.json"),
    JSON.stringify(
      {
        width,
        height,
        cells,
        fonts,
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
