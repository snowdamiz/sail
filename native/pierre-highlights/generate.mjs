import * as NodeCrypto from "node:crypto";
import * as NodeFS from "node:fs";
import * as NodeModule from "node:module";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";

const directory = NodePath.dirname(NodeURL.fileURLToPath(import.meta.url));
const repo = NodePath.resolve(directory, "../..");
const diffsDirectory = NodeFS.realpathSync(
  NodePath.join(repo, "apps/web/node_modules/@pierre/diffs"),
);
const diffsPackage = JSON.parse(
  NodeFS.readFileSync(NodePath.join(diffsDirectory, "package.json"), "utf8"),
);
const diffsEntry = NodePath.resolve(diffsDirectory, diffsPackage.exports["."].import);
const highlightsRequire = NodeModule.createRequire(diffsEntry);
const packagePath = highlightsRequire.resolve("@pierre/highlights/package.json");
const packageDirectory = NodePath.dirname(packagePath);
const pkg = JSON.parse(NodeFS.readFileSync(packagePath, "utf8"));
const modulePath = (name) =>
  NodeURL.pathToFileURL(NodePath.join(packageDirectory, "dist", name)).href;
const { default: languages } = await import(modulePath("languages.js"));
const { default: tokenTypes } = await import(modulePath("token-types.js"));
const { prepareTheme } = await import(modulePath("theme.js"));
const { getResolvedOrResolveTheme, getSharedHighlighter } = await import(
  NodeURL.pathToFileURL(diffsEntry).href
);
await import(
  NodeURL.pathToFileURL(NodePath.join(repo, "apps/web/src/lib/readableSyntaxTheme.ts")).href
);
const themes = {};
for (const name of ["pierre-dark", "t3-light"]) {
  const resolved = await getResolvedOrResolveTheme(name, "highlights");
  if (!resolved.zed) throw Error(`Missing Zed theme: ${name}`);
  const theme = prepareTheme(resolved.zed);
  themes[name] = tokenTypes.map((_, index) => {
    const style = theme.styles[index];
    const color = style?.color ?? theme.fg;
    if (!/^#[0-9a-f]{6}$/i.test(color)) throw Error(`Non-RGB color: ${color}`);
    return {
      color: Number.parseInt(color.slice(1), 16),
      italic: style?.italic === true,
      bold: (style?.weight ?? 0) >= 600,
    };
  });
}
function ranges(regex) {
  const result = [];
  let start = null;
  for (let code = 0; code <= 0x10ffff; code += 1) {
    const match = regex.test(String.fromCodePoint(code));
    if (match && start === null) start = code;
    if (!match && start !== null) {
      result.push([start, code - 1]);
      start = null;
    }
  }
  if (start !== null) result.push([start, 0x10ffff]);
  return result;
}
const wasm = NodeFS.readFileSync(NodePath.join(packageDirectory, "dist/highlights.wasm"));
const manifest = {
  version: pkg.version,
  sha256: NodeCrypto.createHash("sha256").update(wasm).digest("hex"),
  unicode: process.versions.unicode,
  languages,
  tokenTypes,
  themes,
  identifierStart: ranges(/^\p{ID_Start}$/u),
  identifierContinue: ranges(/^[\u200C\u200D\p{ID_Continue}]$/u),
};
NodeFS.writeFileSync(NodePath.join(directory, "highlights.wasm"), wasm);
NodeFS.writeFileSync(NodePath.join(directory, "manifest.json"), `${JSON.stringify(manifest)}\n`);
const sourceFixture = JSON.parse(
  NodeFS.readFileSync(
    NodePath.join(repo, "tests/migration/gpui/p07-source-editor-fixture.json"),
    "utf8",
  ),
);
const samples = [
  { language: "typescript", text: sourceFixture.contents },
  { language: "typescript", text: 'const café = "🙂";\r\n// comment\r\nlet λ = `a\n${café}`;\n' },
  { language: "rust", text: "pub fn sum(a: usize, b: usize) -> usize {\n    a + b\n}\n" },
  { language: "python", text: 'def greet(name: str):\n    return f"hello {name}"\n' },
  { language: "json", text: '{"value": 42, "ok": true, "text": "héllo"}\n' },
  { language: "typescript", text: "let value = " + "x".repeat(1060) + ";\n" },
];
const highlighter = await getSharedHighlighter({
  themes: Object.keys(themes),
  langs: [...new Set(samples.map((sample) => sample.language))],
  preferredHighlighter: "highlights",
});
const fixtures = samples.flatMap((sample) =>
  Object.keys(themes).map((theme) => ({
    ...sample,
    theme,
    rows: highlighter
      .codeToTokens(sample.text, { lang: sample.language, theme, tokenizeMaxLineLength: 1000 })
      .tokens.map((row) =>
        row.map((token) => ({
          content: token.content,
          color: Number.parseInt(token.color.slice(1), 16),
          italic: (token.fontStyle & 1) !== 0,
          bold: (token.fontStyle & 2) !== 0,
        })),
      ),
  })),
);
NodeFS.writeFileSync(
  NodePath.join(directory, "fixtures.json"),
  `${JSON.stringify(fixtures, null, 2)}\n`,
);
for (const name of ["LICENSE.md", "NOTICE.md"])
  NodeFS.copyFileSync(NodePath.join(packageDirectory, name), NodePath.join(directory, name));
console.log(`Generated Highlights ${pkg.version}: ${manifest.sha256}`);
