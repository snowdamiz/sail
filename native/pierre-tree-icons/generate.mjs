import * as NodeAssert from "node:assert/strict";
import * as NodeFS from "node:fs";
import { getBuiltInSpriteSheet } from "../../apps/web/node_modules/@pierre/trees/dist/builtInIcons.js";

const sprite = getBuiltInSpriteSheet("complete");
const symbols = new Map(
  [...sprite.matchAll(/<symbol id="([^"]+)" viewBox="([^"]+)"[^>]*>([\s\S]*?)<\/symbol>/g)].map(
    ([, id, viewBox, paths]) => [id, { viewBox, paths }],
  ),
);
for (const [name, symbol, rotation] of [
  ["chevron-down", "file-tree-icon-chevron", false],
  ["chevron-right", "file-tree-icon-chevron", true],
  ["typescript", "file-tree-builtin-typescript", false],
  ["text", "file-tree-builtin-text", false],
  ["npm", "file-tree-builtin-npm", false],
  ["markdown", "file-tree-builtin-markdown", false],
  ["file", "file-tree-builtin-default", false],
]) {
  const value = symbols.get(symbol);
  NodeAssert.ok(value, `Missing pinned Pierre icon ${symbol}`);
  const paths = value.paths.replaceAll(/currentcolor/gi, "#000");
  const content = rotation ? `<g transform="rotate(-90 8 8)">${paths}</g>` : paths;
  NodeFS.writeFileSync(
    new URL(`./${name}.svg`, import.meta.url),
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${value.viewBox}">${content}</svg>`,
  );
}
