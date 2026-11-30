import { describe, expect, it } from "vite-plus/test";
import {
  buildBulkCredentialSaveFields,
  parseDotenvContent,
  suggestDotenvItemTitle,
} from "./projectCredentialsImport.logic";

describe("parseDotenvContent", () => {
  it("parses standard, exported, quoted, multiline, and inline-comment entries", () => {
    const raw = [
      "\uFEFF# Production secrets",
      "",
      "DATABASE_URL=postgres://user:p#ss@db.example.com:5432/app?sslmode=require",
      "export STRIPE_SECRET_KEY=sk_live_abc123 # trailing comment",
      "SINGLE_QUOTED='value with # hash and = equals'",
      'DOUBLE_QUOTED="line1\\nline2\\t\\"quoted\\"\\\\end"',
      "BACKTICK_QUOTED=`raw # value`",
      'PRIVATE_KEY="-----BEGIN PRIVATE KEY-----',
      "MIIEvQIBADANBgkq",
      '-----END PRIVATE KEY-----"',
      "HASH_UNQUOTED=#not-a-comment",
    ].join("\r\n");

    const parsed = parseDotenvContent(raw);
    expect(parsed.invalidLines).toEqual([]);
    expect(parsed.emptyKeys).toEqual([]);
    expect(parsed.duplicateKeys).toEqual([]);
    expect(parsed.entries.map((entry) => [entry.key, entry.value, entry.blocked])).toEqual([
      ["DATABASE_URL", "postgres://user:p#ss@db.example.com:5432/app?sslmode=require", false],
      ["STRIPE_SECRET_KEY", "sk_live_abc123", false],
      ["SINGLE_QUOTED", "value with # hash and = equals", false],
      ["DOUBLE_QUOTED", 'line1\nline2\t"quoted"\\end', false],
      ["BACKTICK_QUOTED", "raw # value", false],
      [
        "PRIVATE_KEY",
        "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkq\n-----END PRIVATE KEY-----",
        false,
      ],
      ["HASH_UNQUOTED", "#not-a-comment", false],
    ]);
  });

  it("merges duplicate keys (last wins), skips empty values, flags blocked vars, and reports invalid lines", () => {
    const raw = [
      "API_KEY=old_value",
      "API_KEY=new_value",
      "EMPTY_ONE=",
      'EMPTY_TWO=""',
      "OVERRIDDEN_TO_EMPTY=temp",
      "OVERRIDDEN_TO_EMPTY=",
      "PATH=/usr/local/bin",
      "SAIL_SECRET=nope",
      "NODE_OPTIONS=--max-old-space-size=4096",
      "NOT_A_VALID_LINE",
      "123_INVALID=abc",
      "GOOD_KEY=ok",
    ].join("\n");

    const parsed = parseDotenvContent(raw);
    expect(parsed.entries.map((entry) => [entry.key, entry.value, entry.blocked])).toEqual([
      ["API_KEY", "new_value", false],
      ["PATH", "/usr/local/bin", true],
      ["SAIL_SECRET", "nope", true],
      ["NODE_OPTIONS", "--max-old-space-size=4096", true],
      ["GOOD_KEY", "ok", false],
    ]);
    expect(parsed.duplicateKeys).toEqual(["API_KEY", "OVERRIDDEN_TO_EMPTY"]);
    expect(parsed.emptyKeys).toEqual(["EMPTY_ONE", "EMPTY_TWO", "OVERRIDDEN_TO_EMPTY"]);
    expect(parsed.invalidLines).toEqual([
      { line: 10, reason: "invalid_syntax" },
      { line: 11, reason: "invalid_key" },
    ]);
  });
});

describe("buildBulkCredentialSaveFields", () => {
  it("excludes blocked and unselected entries and trims values", () => {
    const parsed = parseDotenvContent(
      ["A_KEY=  secret-a  ", "B_KEY=secret-b", "PATH=/bin"].join("\n"),
    );
    const fields = buildBulkCredentialSaveFields(parsed.entries, new Set(["A_KEY", "PATH"]));
    expect(fields).toEqual([
      {
        name: "A_KEY",
        label: "A_KEY",
        value: "secret-a",
        envVar: "A_KEY",
      },
    ]);
  });
});

describe("suggestDotenvItemTitle", () => {
  it("uses the sanitized file name or defaults to .env", () => {
    expect(suggestDotenvItemTitle(".env.production")).toBe(".env.production");
    expect(suggestDotenvItemTitle("  ")).toBe(".env");
    expect(suggestDotenvItemTitle(null)).toBe(".env");
  });
});
