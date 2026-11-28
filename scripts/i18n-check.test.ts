// @effect-diagnostics nodeBuiltinImport:off - Unit test for synchronous i18n-check helper.
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import { afterEach, describe, expect, it } from "vite-plus/test";

import { checkI18nCatalogs } from "./i18n-check.ts";

const tempDirs: string[] = [];

function makeTempRoot(): string {
  const dir = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "i18n-check-test-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    NodeFS.rmSync(dir, { recursive: true, force: true });
  }
});

describe("checkI18nCatalogs", () => {
  it("fails when zero app catalogs are found", () => {
    const root = makeTempRoot();
    const result = checkI18nCatalogs(root);
    expect(result.checkedApps).toEqual([]);
    expect(result.problems).toContain("i18n check found zero app catalogs to verify.");
  });

  it("fails when an existing app directory is missing gt.config.json while skipping absent app directories", () => {
    const root = makeTempRoot();
    NodeFS.mkdirSync(NodePath.join(root, "apps", "web"), { recursive: true });
    // apps/mobile is intentionally absent and should be skipped without error.
    const result = checkI18nCatalogs(root);
    expect(result.checkedApps).toEqual([]);
    expect(result.problems).toContain(
      "apps/web: expected gt.config.json in existing app directory",
    );
    expect(result.problems).not.toContain(
      "apps/mobile: expected gt.config.json in existing app directory",
    );
    expect(result.problems).toContain("i18n check found zero app catalogs to verify.");
  });
});
