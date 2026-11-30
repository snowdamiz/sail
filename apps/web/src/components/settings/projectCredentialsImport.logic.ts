import { parseCredentialEnvVar } from "@t3tools/client-runtime/secret-request";
import {
  isAllowedCredentialEnvVar,
  type ProjectCredentialEnvVar,
  type ProjectCredentialSaveField,
} from "@t3tools/contracts";

export const MAX_DOTENV_BYTES = 1024 * 1024;

export interface ParsedDotenvEntry {
  readonly key: string;
  readonly envVar: ProjectCredentialEnvVar;
  readonly value: string;
  readonly line: number;
  readonly blocked: boolean;
}

export interface ParsedDotenvInvalidLine {
  readonly line: number;
  readonly reason: "invalid_syntax" | "invalid_key";
}

export interface ParsedDotenvResult {
  readonly entries: ReadonlyArray<ParsedDotenvEntry>;
  readonly emptyKeys: ReadonlyArray<string>;
  readonly duplicateKeys: ReadonlyArray<string>;
  readonly invalidLines: ReadonlyArray<ParsedDotenvInvalidLine>;
}

const VAULT_STORAGE_PREFIX = "t3code:project-credential-vault:v1";

function decodeDoubleQuotedValue(raw: string): string {
  let result = "";
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i]!;
    if (ch === "\\" && i + 1 < raw.length) {
      const next = raw[i + 1]!;
      switch (next) {
        case "n":
          result += "\n";
          i += 1;
          continue;
        case "r":
          result += "\r";
          i += 1;
          continue;
        case "t":
          result += "\t";
          i += 1;
          continue;
        case '"':
          result += '"';
          i += 1;
          continue;
        case "\\":
          result += "\\";
          i += 1;
          continue;
        case "$":
          result += "$";
          i += 1;
          continue;
        default:
          break;
      }
    }
    result += ch;
  }
  return result;
}

function stripUnquotedInlineComment(raw: string): string {
  for (let i = 0; i < raw.length; i += 1) {
    if (raw[i] === "#" && i > 0 && (raw[i - 1] === " " || raw[i - 1] === "\t")) {
      return raw.slice(0, i).trim();
    }
  }
  return raw.trim();
}

/**
 * Parses `.env`-formatted text into validated credential entries.
 * Supports `export KEY=value`, single/double/backtick quotes, multiline quoted values,
 * `#` comments, and inline `#` comments on unquoted values.
 */
export function parseDotenvContent(rawText: string): ParsedDotenvResult {
  const normalized = rawText
    .replace(/^\uFEFF/, "")
    .replaceAll("\r\n", "\n")
    .replaceAll("\r", "\n");

  const entriesByKey = new Map<string, ParsedDotenvEntry>();
  const emptyKeySet = new Set<string>();
  const duplicateKeySet = new Set<string>();
  const seenKeys = new Set<string>();
  const invalidLines: Array<ParsedDotenvInvalidLine> = [];

  let index = 0;
  let lineNumber = 1;
  const length = normalized.length;

  while (index < length) {
    const startLine = lineNumber;
    let lineEnd = normalized.indexOf("\n", index);
    if (lineEnd === -1) lineEnd = length;

    const rawLine = normalized.slice(index, lineEnd);
    const trimmedStart = rawLine.trimStart();

    if (trimmedStart.length === 0 || trimmedStart.startsWith("#")) {
      index = lineEnd < length ? lineEnd + 1 : length;
      lineNumber += 1;
      continue;
    }

    const withoutExport = trimmedStart.replace(/^export(?=[ \t]+)/, "").trimStart();
    const eqIndex = withoutExport.indexOf("=");
    if (eqIndex === -1) {
      invalidLines.push({ line: startLine, reason: "invalid_syntax" });
      index = lineEnd < length ? lineEnd + 1 : length;
      lineNumber += 1;
      continue;
    }

    const rawKey = withoutExport.slice(0, eqIndex).trim();
    const envVar = parseCredentialEnvVar(rawKey);
    if (envVar === undefined) {
      invalidLines.push({ line: startLine, reason: "invalid_key" });
      index = lineEnd < length ? lineEnd + 1 : length;
      lineNumber += 1;
      continue;
    }

    // Locate the exact index of `=` in `normalized` so multiline quoted values can continue scanning.
    const eqOffsetInRawLine = rawLine.indexOf("=", rawLine.length - withoutExport.length);
    let valueCursor = index + eqOffsetInRawLine + 1;
    while (
      valueCursor < lineEnd &&
      (normalized[valueCursor] === " " || normalized[valueCursor] === "\t")
    ) {
      valueCursor += 1;
    }

    let value: string;
    const firstChar = valueCursor < lineEnd ? normalized[valueCursor] : undefined;
    if (firstChar === '"' || firstChar === "'" || firstChar === "`") {
      const quote = firstChar;
      let cursor = valueCursor + 1;
      const contentStart = cursor;
      let contentEnd = length;
      let foundClosing = false;

      while (cursor < length) {
        const ch = normalized[cursor]!;
        if (ch === "\n") {
          lineNumber += 1;
        }
        if (quote === '"' && ch === "\\" && cursor + 1 < length) {
          if (normalized[cursor + 1] === "\n") {
            lineNumber += 1;
          }
          cursor += 2;
          continue;
        }
        if (ch === quote) {
          contentEnd = cursor;
          foundClosing = true;
          cursor += 1;
          break;
        }
        cursor += 1;
      }

      const rawQuoted = normalized.slice(contentStart, contentEnd);
      value = quote === '"' ? decodeDoubleQuotedValue(rawQuoted) : rawQuoted;

      // Advance to the next newline after the closing quote (ignoring trailing spaces/comments).
      if (foundClosing) {
        const nextNewline = normalized.indexOf("\n", cursor);
        if (nextNewline === -1) {
          index = length;
        } else {
          index = nextNewline + 1;
          lineNumber += 1;
        }
      } else {
        index = length;
      }
    } else {
      const rawValue = normalized.slice(valueCursor, lineEnd);
      value = stripUnquotedInlineComment(rawValue);
      index = lineEnd < length ? lineEnd + 1 : length;
      lineNumber += 1;
    }

    if (seenKeys.has(envVar)) {
      duplicateKeySet.add(envVar);
    } else {
      seenKeys.add(envVar);
    }

    if (value.trim().length === 0) {
      entriesByKey.delete(envVar);
      emptyKeySet.add(envVar);
      continue;
    }

    emptyKeySet.delete(envVar);
    entriesByKey.set(envVar, {
      key: envVar,
      envVar,
      value,
      line: startLine,
      blocked: !isAllowedCredentialEnvVar(envVar),
    });
  }

  return {
    entries: [...entriesByKey.values()],
    emptyKeys: [...emptyKeySet],
    duplicateKeys: [...duplicateKeySet],
    invalidLines,
  };
}

export function suggestDotenvItemTitle(fileName?: string | null): string {
  const cleaned = (fileName ?? "")
    .trim()
    .replaceAll(/[\r\n]+/g, " ")
    .slice(0, 100);
  return cleaned.length > 0 ? cleaned : ".env";
}

export function buildBulkCredentialSaveFields(
  entries: ReadonlyArray<ParsedDotenvEntry>,
  selectedKeys: ReadonlySet<string>,
): ReadonlyArray<ProjectCredentialSaveField> {
  const fields: Array<ProjectCredentialSaveField> = [];
  for (const entry of entries) {
    if (entry.blocked || !selectedKeys.has(entry.key)) continue;
    const trimmedValue = entry.value.trim();
    if (trimmedValue.length === 0) continue;
    fields.push({
      name: entry.envVar,
      label: entry.envVar.slice(0, 100),
      value: trimmedValue,
      envVar: entry.envVar,
    });
  }
  return fields;
}

function rememberedVaultStorageKey(environmentId: string, providerId: string): string {
  return `${VAULT_STORAGE_PREFIX}:${environmentId}:${providerId}`;
}

export function readRememberedVault(environmentId: string, providerId: string): string {
  try {
    return window.localStorage.getItem(rememberedVaultStorageKey(environmentId, providerId)) ?? "";
  } catch {
    return "";
  }
}

export function writeRememberedVault(
  environmentId: string,
  providerId: string,
  vault: string,
): void {
  const trimmed = vault.trim();
  if (trimmed.length === 0) return;
  try {
    window.localStorage.setItem(rememberedVaultStorageKey(environmentId, providerId), trimmed);
  } catch {
    // Ignore storage quota or private-mode failures.
  }
}
