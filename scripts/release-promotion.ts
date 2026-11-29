#!/usr/bin/env node
// @effect-diagnostics nodeBuiltinImport:off extendsNativeError:off globalDate:off - Standalone Node release promotion CLI runs without installing workspace dependencies.
import * as NodeChildProcess from "node:child_process";
import * as NodeCrypto from "node:crypto";
import * as NodeFSP from "node:fs/promises";
import * as NodePath from "node:path";
import * as NodeUtil from "node:util";
import * as NodeZlib from "node:zlib";
import { RELEASE_VERSION_PATTERN, isSafeReleaseAssetName } from "./lib/release-version.ts";
import { parseUpdateManifest } from "./lib/update-manifest.ts";

export const RELEASE_RECEIPT_FILENAME = "release-receipt.json";
export const GPUI_WASM_MAX_GZIP_BYTES = 8 * 1024 * 1024;
const REQUIRED_WASM_FILES = [
  "index.html",
  "boot.js",
  "boot-meta.json",
  "sail_client.js",
  "sail_client_bg.wasm",
] as const;

const SHA256_HEX = /^[0-9a-f]{64}$/;
const GIT_COMMIT_SHA = /^[0-9a-f]{40}$/;
const OCI_DIGEST = /^sha256:[0-9a-f]{64}$/;
const SHA512_BASE64 = /^[A-Za-z0-9+/]{86}==$/;
const GH_API_MAX_BUFFER_BYTES = 64 * 1024 * 1024;

export type ReleaseChannel = "stable" | "nightly" | "preview" | "pr" | "lane";

export type ReleaseAssetKind =
  | "desktop-mac-dmg"
  | "desktop-mac-zip"
  | "desktop-linux-appimage"
  | "desktop-linux-deb"
  | "cli-archive"
  | "updater-manifest"
  | "installer-script"
  | "checksums"
  | "blockmap"
  | "other";

export interface ReleaseAssetRecord {
  readonly name: string;
  readonly kind: ReleaseAssetKind;
  readonly sha256: string;
  readonly sha512: string;
  readonly size: number;
}

export interface UpdaterManifestFileEntry {
  readonly url: string;
  readonly sha512: string;
  readonly size: number;
}

export interface UpdaterManifestRecord {
  readonly name: string;
  readonly sha256: string;
  readonly version: string;
  readonly files: ReadonlyArray<UpdaterManifestFileEntry>;
}

export interface WebWasmBootMeta {
  readonly releaseVersion: string;
  readonly sourceSha: string;
}

export interface WebWasmReceipt {
  readonly route: "/gpui/";
  readonly wasmFile: "sail_client_bg.wasm";
  readonly wasmSha256: string;
  readonly wasmBytes: number;
  readonly wasmGzipBytes: number;
  readonly bootMeta: WebWasmBootMeta;
  readonly files: Readonly<Record<string, { readonly sha256: string; readonly size: number }>>;
}

export interface ReleaseReceipt {
  readonly schemaVersion: 1;
  readonly repository: string;
  readonly version: string;
  readonly tag: string;
  readonly channel: ReleaseChannel;
  readonly sourceSha: string;
  readonly workflowRunId: string;
  readonly createdAt: string;
  readonly serverImage: {
    readonly repository: string;
    readonly digest: string;
    readonly platforms: {
      readonly amd64: string;
      readonly arm64: string;
    };
  };
  readonly webWasm: WebWasmReceipt;
  readonly assets: ReadonlyArray<ReleaseAssetRecord>;
  readonly updaterManifests: ReadonlyArray<UpdaterManifestRecord>;
}

export interface ExistingGitHubRelease {
  readonly id?: number;
  readonly tag_name: string;
  readonly draft: boolean;
  readonly target_commitish?: string;
  readonly assets?: ReadonlyArray<{ readonly name: string; readonly size?: number }>;
}

export class ReleasePromotionError extends Error {
  readonly code:
    | "INVALID_INPUT"
    | "DUPLICATE_TAG"
    | "DUPLICATE_DRAFT"
    | "ASSET_REPLACEMENT"
    | "STALE_RECEIPT"
    | "WRONG_SOURCE_SHA"
    | "CHANGED_OCI_DIGEST"
    | "ASSET_MISMATCH"
    | "WASM_MISMATCH";

  constructor(code: ReleasePromotionError["code"], message: string) {
    super(message);
    this.name = "ReleasePromotionError";
    this.code = code;
  }
}

export function classifyReleaseChannel(version: string): ReleaseChannel {
  if (!RELEASE_VERSION_PATTERN.test(version) || version.length > 128) {
    throw new ReleasePromotionError("INVALID_INPUT", `Invalid Sail release version "${version}".`);
  }
  if (version.includes("-lane.")) return "lane";
  if (version.includes("-nightly.")) return "nightly";
  if (version.includes("-preview.")) return "preview";
  if (version.includes("-pr.")) return "pr";
  return "stable";
}

export function classifyReleaseAsset(name: string): ReleaseAssetKind {
  if (name === "SHA256SUMS") return "checksums";
  if (name === "install.sh" || name === "install-desktop.sh") return "installer-script";
  if (name.endsWith(".blockmap")) return "blockmap";
  if (/^(?:latest|nightly)(?:-[a-z0-9-]+)?\.yml$/.test(name)) return "updater-manifest";
  if (name.endsWith(".dmg")) return "desktop-mac-dmg";
  if (name.endsWith(".zip")) return "desktop-mac-zip";
  if (name.endsWith(".AppImage")) return "desktop-linux-appimage";
  if (name.endsWith(".deb")) return "desktop-linux-deb";
  if (name.endsWith(".tar.gz")) return "cli-archive";
  return "other";
}

export function sha256Hex(bytes: Uint8Array | string): string {
  return NodeCrypto.createHash("sha256").update(bytes).digest("hex");
}

export function sha512Base64(bytes: Uint8Array): string {
  return NodeCrypto.createHash("sha512").update(bytes).digest("base64");
}

export function assertReleaseVersionAvailable(input: {
  readonly version: string;
  readonly tag?: string;
  readonly existingTags: ReadonlyArray<string>;
  readonly existingReleases: ReadonlyArray<ExistingGitHubRelease>;
  readonly allowExistingDraft?: boolean;
}): void {
  classifyReleaseChannel(input.version);
  const tag = input.tag ?? `v${input.version}`;
  if (tag !== `v${input.version}`) {
    throw new ReleasePromotionError(
      "INVALID_INPUT",
      `Release tag "${tag}" does not match version "${input.version}".`,
    );
  }

  const normalizedTags = new Set(
    input.existingTags.map((entry) => entry.replace(/^refs\/tags\//, "")),
  );
  if (normalizedTags.has(tag)) {
    throw new ReleasePromotionError(
      "DUPLICATE_TAG",
      `Release tag "${tag}" already exists; reusing a release version is forbidden.`,
    );
  }

  const matchingReleases = input.existingReleases.filter((release) => release.tag_name === tag);
  if (matchingReleases.some((release) => !release.draft)) {
    throw new ReleasePromotionError(
      "DUPLICATE_TAG",
      `Published release "${tag}" already exists; reusing a release version is forbidden.`,
    );
  }
  if (matchingReleases.length > 1) {
    throw new ReleasePromotionError(
      "DUPLICATE_DRAFT",
      `Multiple draft releases (${matchingReleases.length}) exist for "${tag}"; resolve duplicates before promoting.`,
    );
  }
  if (matchingReleases.length === 1 && !input.allowExistingDraft) {
    throw new ReleasePromotionError(
      "DUPLICATE_DRAFT",
      `Draft release "${tag}" already exists; delete or bump the version before rebuilding.`,
    );
  }
}

export function assertNoAssetReplacement(input: {
  readonly tag: string;
  readonly existingAssetNames: ReadonlyArray<string>;
  readonly candidateAssetNames: ReadonlyArray<string>;
}): void {
  const existing = new Set(input.existingAssetNames);
  const replaced = input.candidateAssetNames.filter((name) => existing.has(name)).sort();
  if (replaced.length > 0) {
    throw new ReleasePromotionError(
      "ASSET_REPLACEMENT",
      `Refusing to replace existing release assets on "${input.tag}": ${replaced.join(", ")}.`,
    );
  }
}

export function parseSha256Sums(content: string): ReadonlyMap<string, string> {
  const map = new Map<string, string>();
  const lines = content
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  for (const line of lines) {
    const match = /^([0-9a-f]{64})\s+\*?(.+)$/.exec(line);
    if (!match?.[1] || !match[2]) {
      throw new ReleasePromotionError("ASSET_MISMATCH", `Malformed SHA256SUMS entry: "${line}".`);
    }
    const name = match[2].trim();
    if (!isSafeReleaseAssetName(name)) {
      throw new ReleasePromotionError("ASSET_MISMATCH", `Unsafe SHA256SUMS asset name: "${name}".`);
    }
    if (map.has(name)) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `Duplicate SHA256SUMS entry for "${name}".`,
      );
    }
    map.set(name, match[1]);
  }
  return map;
}

export function parseUpdaterManifest(name: string, content: string): UpdaterManifestRecord {
  let parsed: ReturnType<typeof parseUpdateManifest>;
  try {
    parsed = parseUpdateManifest(content, name, "release");
  } catch (error) {
    throw new ReleasePromotionError(
      "ASSET_MISMATCH",
      error instanceof Error ? error.message : `Invalid updater manifest "${name}".`,
    );
  }
  const files: UpdaterManifestFileEntry[] = [];
  for (const entry of parsed.files) {
    if (!SHA512_BASE64.test(entry.sha512) || !Number.isSafeInteger(entry.size) || entry.size <= 0) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `Updater manifest "${name}" has an invalid sha512 or size for "${entry.url}".`,
      );
    }
    files.push({
      url: decodeURIComponent(entry.url),
      sha512: entry.sha512,
      size: entry.size,
    });
  }
  return {
    name,
    sha256: sha256Hex(content),
    version: parsed.version,
    files,
  };
}

function parseBootMeta(raw: string): WebWasmBootMeta {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new ReleasePromotionError("WASM_MISMATCH", "GPUI boot-meta.json is not valid JSON.");
  }
  if (
    typeof parsed !== "object" ||
    parsed === null ||
    typeof (parsed as { releaseVersion?: unknown }).releaseVersion !== "string" ||
    typeof (parsed as { sourceSha?: unknown }).sourceSha !== "string"
  ) {
    throw new ReleasePromotionError(
      "WASM_MISMATCH",
      "GPUI boot-meta.json must contain string releaseVersion and sourceSha fields.",
    );
  }
  const releaseVersion = (parsed as { releaseVersion: string }).releaseVersion;
  const sourceSha = (parsed as { sourceSha: string }).sourceSha;
  return { releaseVersion, sourceSha };
}

export async function inspectWebWasmDir(
  wasmDir: string,
  expectedProvenance?: { readonly version: string; readonly sourceSha: string },
): Promise<WebWasmReceipt> {
  const entries = (await NodeFSP.readdir(wasmDir)).sort();
  const files: Record<string, { readonly sha256: string; readonly size: number }> = {};

  for (const required of REQUIRED_WASM_FILES) {
    if (!entries.includes(required)) {
      throw new ReleasePromotionError(
        "WASM_MISMATCH",
        `Missing required GPUI WASM asset "${required}" in ${wasmDir}.`,
      );
    }
  }

  let wasmBytes = 0;
  let wasmGzipBytes = 0;
  let wasmSha256 = "";
  let bootMeta: WebWasmBootMeta | undefined;

  for (const entry of entries) {
    const fullPath = NodePath.join(wasmDir, entry);
    const stat = await NodeFSP.stat(fullPath);
    if (!stat.isFile()) continue;
    const bytes = await NodeFSP.readFile(fullPath);
    const digest = sha256Hex(bytes);
    files[entry] = { sha256: digest, size: bytes.byteLength };
    if (entry === "sail_client_bg.wasm") {
      wasmBytes = bytes.byteLength;
      wasmSha256 = digest;
      wasmGzipBytes = NodeZlib.gzipSync(bytes, { level: 9 }).byteLength;
    } else if (entry === "boot-meta.json") {
      bootMeta = parseBootMeta(bytes.toString("utf8"));
    }
  }

  if (wasmBytes <= 0 || !SHA256_HEX.test(wasmSha256)) {
    throw new ReleasePromotionError(
      "WASM_MISMATCH",
      `GPUI WASM binary in ${wasmDir} is empty or missing.`,
    );
  }
  if (wasmGzipBytes > GPUI_WASM_MAX_GZIP_BYTES) {
    throw new ReleasePromotionError(
      "WASM_MISMATCH",
      `GPUI WASM gzipped size (${wasmGzipBytes} bytes) exceeds ${GPUI_WASM_MAX_GZIP_BYTES} byte budget.`,
    );
  }
  if (bootMeta === undefined) {
    throw new ReleasePromotionError(
      "WASM_MISMATCH",
      `GPUI boot-meta.json in ${wasmDir} is missing.`,
    );
  }
  if (expectedProvenance !== undefined) {
    if (bootMeta.releaseVersion !== expectedProvenance.version) {
      throw new ReleasePromotionError(
        "WASM_MISMATCH",
        `GPUI boot-meta.json releaseVersion "${bootMeta.releaseVersion}" does not match expected "${expectedProvenance.version}".`,
      );
    }
    if (bootMeta.sourceSha !== expectedProvenance.sourceSha) {
      throw new ReleasePromotionError(
        "WASM_MISMATCH",
        `GPUI boot-meta.json sourceSha "${bootMeta.sourceSha}" does not match expected "${expectedProvenance.sourceSha}".`,
      );
    }
  }

  return {
    route: "/gpui/",
    wasmFile: "sail_client_bg.wasm",
    wasmSha256,
    wasmBytes,
    wasmGzipBytes,
    bootMeta,
    files,
  };
}

export async function createReleaseReceipt(input: {
  readonly repository: string;
  readonly version: string;
  readonly tag?: string;
  readonly sourceSha: string;
  readonly workflowRunId: string;
  readonly releaseDir: string;
  readonly wasmDir: string;
  readonly serverImage: {
    readonly repository: string;
    readonly digest: string;
    readonly amd64Digest: string;
    readonly arm64Digest: string;
  };
  readonly createdAt?: string;
}): Promise<{
  readonly receipt: ReleaseReceipt;
  readonly receiptJson: string;
  readonly receiptSha256: string;
}> {
  const channel = classifyReleaseChannel(input.version);
  const tag = input.tag ?? `v${input.version}`;
  if (tag !== `v${input.version}`) {
    throw new ReleasePromotionError(
      "INVALID_INPUT",
      `Tag "${tag}" does not match version "${input.version}".`,
    );
  }
  if (!/^[\w.-]+\/[\w.-]+$/.test(input.repository)) {
    throw new ReleasePromotionError("INVALID_INPUT", `Invalid repository "${input.repository}".`);
  }
  if (!GIT_COMMIT_SHA.test(input.sourceSha)) {
    throw new ReleasePromotionError(
      "WRONG_SOURCE_SHA",
      `Source SHA "${input.sourceSha}" must be a 40-character lowercase hex commit SHA.`,
    );
  }
  if (!OCI_DIGEST.test(input.serverImage.digest)) {
    throw new ReleasePromotionError(
      "CHANGED_OCI_DIGEST",
      `Invalid OCI image digest "${input.serverImage.digest}".`,
    );
  }
  if (
    !OCI_DIGEST.test(input.serverImage.amd64Digest) ||
    !OCI_DIGEST.test(input.serverImage.arm64Digest) ||
    input.serverImage.amd64Digest === input.serverImage.arm64Digest
  ) {
    throw new ReleasePromotionError(
      "CHANGED_OCI_DIGEST",
      "Server OCI platform digests must be valid and distinct for amd64 and arm64.",
    );
  }

  const webWasm = await inspectWebWasmDir(input.wasmDir, {
    version: input.version,
    sourceSha: input.sourceSha,
  });
  const dirEntries = (await NodeFSP.readdir(input.releaseDir))
    .filter((entry) => entry !== RELEASE_RECEIPT_FILENAME)
    .sort();

  const assets: ReleaseAssetRecord[] = [];
  const assetMap = new Map<string, ReleaseAssetRecord>();
  const updaterManifests: UpdaterManifestRecord[] = [];
  let sha256SumsRaw: string | undefined;

  for (const name of dirEntries) {
    const fullPath = NodePath.join(input.releaseDir, name);
    const stat = await NodeFSP.stat(fullPath);
    if (!stat.isFile()) continue;
    const bytes = await NodeFSP.readFile(fullPath);
    const record: ReleaseAssetRecord = {
      name,
      kind: classifyReleaseAsset(name),
      sha256: sha256Hex(bytes),
      sha512: sha512Base64(bytes),
      size: bytes.byteLength,
    };
    assets.push(record);
    assetMap.set(name, record);
    if (name === "SHA256SUMS") {
      sha256SumsRaw = bytes.toString("utf8");
    } else if (record.kind === "updater-manifest") {
      updaterManifests.push(parseUpdaterManifest(name, bytes.toString("utf8")));
    }
  }

  if (sha256SumsRaw === undefined) {
    throw new ReleasePromotionError(
      "ASSET_MISMATCH",
      `Release directory ${input.releaseDir} is missing SHA256SUMS.`,
    );
  }

  const checksumMap = parseSha256Sums(sha256SumsRaw);
  for (const [assetName, expectedHash] of checksumMap) {
    const actual = assetMap.get(assetName);
    if (actual === undefined) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `SHA256SUMS references missing asset "${assetName}".`,
      );
    }
    if (actual.sha256 !== expectedHash) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `SHA256SUMS mismatch for "${assetName}": expected ${expectedHash}, got ${actual.sha256}.`,
      );
    }
  }

  for (const manifest of updaterManifests) {
    if (manifest.version !== input.version) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `Updater manifest "${manifest.name}" version "${manifest.version}" does not match "${input.version}".`,
      );
    }
    for (const fileEntry of manifest.files) {
      const targetName = NodePath.basename(fileEntry.url);
      const actual = assetMap.get(targetName);
      if (actual === undefined) {
        throw new ReleasePromotionError(
          "ASSET_MISMATCH",
          `Updater manifest "${manifest.name}" references missing asset "${targetName}".`,
        );
      }
      if (actual.sha512 !== fileEntry.sha512 || actual.size !== fileEntry.size) {
        throw new ReleasePromotionError(
          "ASSET_MISMATCH",
          `Updater manifest "${manifest.name}" hash/size mismatch for "${targetName}".`,
        );
      }
    }
  }

  const receipt: ReleaseReceipt = {
    schemaVersion: 1,
    repository: input.repository,
    version: input.version,
    tag,
    channel,
    sourceSha: input.sourceSha,
    workflowRunId: input.workflowRunId,
    createdAt: input.createdAt ?? new Date().toISOString(),
    serverImage: {
      repository: input.serverImage.repository,
      digest: input.serverImage.digest,
      platforms: {
        amd64: input.serverImage.amd64Digest,
        arm64: input.serverImage.arm64Digest,
      },
    },
    webWasm,
    assets,
    updaterManifests,
  };

  const receiptJson = `${JSON.stringify(receipt, null, 2)}\n`;
  const receiptSha256 = sha256Hex(receiptJson);
  return { receipt, receiptJson, receiptSha256 };
}

export interface VerifyReleasePromotionInput {
  readonly receiptRaw: string;
  readonly expectedReceiptSha256: string;
  readonly expectedRepository: string;
  readonly expectedVersion: string;
  readonly expectedSourceSha: string;
  readonly expectedWorkflowRunId?: string;
  readonly expectedServerImageRepository?: string;
  readonly releaseDir: string;
  readonly wasmDir?: string;
  readonly actualOciDigest: string;
  readonly actualPlatformDigests?: {
    readonly amd64: string;
    readonly arm64: string;
  };
  readonly existingTags: ReadonlyArray<string>;
  readonly existingReleases: ReadonlyArray<ExistingGitHubRelease>;
}

export interface PromotionVerificationSummary {
  readonly draftReleaseId: number | undefined;
  readonly tag: string;
  readonly version: string;
  readonly channel: ReleaseChannel;
  readonly sourceSha: string;
  readonly receiptSha256: string;
  readonly ociDigest: string;
  readonly assetCount: number;
  readonly wasmSha256: string;
}

export async function verifyReleasePromotion(
  input: VerifyReleasePromotionInput,
): Promise<PromotionVerificationSummary> {
  if (!SHA256_HEX.test(input.expectedReceiptSha256)) {
    throw new ReleasePromotionError(
      "STALE_RECEIPT",
      `Expected receipt SHA-256 "${input.expectedReceiptSha256}" is not a valid 64-char hex digest.`,
    );
  }
  if (!GIT_COMMIT_SHA.test(input.expectedSourceSha)) {
    throw new ReleasePromotionError(
      "WRONG_SOURCE_SHA",
      `Expected source SHA "${input.expectedSourceSha}" is not a valid 40-char commit SHA.`,
    );
  }

  const actualReceiptSha256 = sha256Hex(input.receiptRaw);
  if (actualReceiptSha256 !== input.expectedReceiptSha256) {
    throw new ReleasePromotionError(
      "STALE_RECEIPT",
      `Receipt digest mismatch: expected ${input.expectedReceiptSha256}, got ${actualReceiptSha256}.`,
    );
  }

  let receipt: ReleaseReceipt;
  try {
    receipt = JSON.parse(input.receiptRaw) as ReleaseReceipt;
  } catch {
    throw new ReleasePromotionError("STALE_RECEIPT", "Release receipt is not valid JSON.");
  }

  if (receipt.schemaVersion !== 1) {
    throw new ReleasePromotionError(
      "STALE_RECEIPT",
      `Unsupported release receipt schemaVersion "${String(receipt.schemaVersion)}".`,
    );
  }

  const expectedTag = `v${input.expectedVersion}`;
  if (
    receipt.repository !== input.expectedRepository ||
    receipt.version !== input.expectedVersion ||
    receipt.tag !== expectedTag
  ) {
    throw new ReleasePromotionError(
      "STALE_RECEIPT",
      `Receipt is for ${receipt.repository}@${receipt.tag} (${receipt.version}), expected ${input.expectedRepository}@${expectedTag}.`,
    );
  }

  if (
    input.expectedWorkflowRunId !== undefined &&
    receipt.workflowRunId !== input.expectedWorkflowRunId
  ) {
    throw new ReleasePromotionError(
      "STALE_RECEIPT",
      `Receipt workflowRunId "${receipt.workflowRunId}" does not match expected "${input.expectedWorkflowRunId}".`,
    );
  }

  if (receipt.sourceSha !== input.expectedSourceSha) {
    throw new ReleasePromotionError(
      "WRONG_SOURCE_SHA",
      `Receipt sourceSha "${receipt.sourceSha}" does not match expected "${input.expectedSourceSha}".`,
    );
  }

  if (
    receipt.webWasm?.bootMeta?.releaseVersion !== input.expectedVersion ||
    receipt.webWasm?.bootMeta?.sourceSha !== input.expectedSourceSha
  ) {
    throw new ReleasePromotionError(
      "WASM_MISMATCH",
      `Receipt webWasm.bootMeta (${JSON.stringify(receipt.webWasm?.bootMeta)}) does not match ${input.expectedVersion}@${input.expectedSourceSha}.`,
    );
  }

  // Verify the tag is still unused and the target release is an unpublished draft pinned to the exact commit.
  assertReleaseVersionAvailable({
    version: input.expectedVersion,
    tag: expectedTag,
    existingTags: input.existingTags,
    existingReleases: input.existingReleases,
    allowExistingDraft: true,
  });

  const draftRelease = input.existingReleases.find(
    (release) => release.tag_name === expectedTag && release.draft,
  );
  if (draftRelease === undefined) {
    throw new ReleasePromotionError(
      "STALE_RECEIPT",
      `No draft release found for "${expectedTag}"; receipt is stale or already promoted.`,
    );
  }
  if (
    draftRelease.target_commitish !== undefined &&
    draftRelease.target_commitish !== input.expectedSourceSha
  ) {
    throw new ReleasePromotionError(
      "WRONG_SOURCE_SHA",
      `Draft release "${expectedTag}" targets "${draftRelease.target_commitish}", expected "${input.expectedSourceSha}".`,
    );
  }

  // Verify live OCI repository and digest match the receipt byte-for-byte.
  if (
    input.expectedServerImageRepository !== undefined &&
    receipt.serverImage.repository !== input.expectedServerImageRepository
  ) {
    throw new ReleasePromotionError(
      "CHANGED_OCI_DIGEST",
      `OCI image repository mismatch: receipt recorded "${receipt.serverImage.repository}", expected "${input.expectedServerImageRepository}".`,
    );
  }
  if (
    !OCI_DIGEST.test(input.actualOciDigest) ||
    input.actualOciDigest !== receipt.serverImage.digest
  ) {
    throw new ReleasePromotionError(
      "CHANGED_OCI_DIGEST",
      `OCI image digest changed: receipt pinned ${receipt.serverImage.digest}, registry returned ${input.actualOciDigest}.`,
    );
  }
  if (input.actualPlatformDigests !== undefined) {
    if (
      input.actualPlatformDigests.amd64 !== receipt.serverImage.platforms.amd64 ||
      input.actualPlatformDigests.arm64 !== receipt.serverImage.platforms.arm64
    ) {
      throw new ReleasePromotionError(
        "CHANGED_OCI_DIGEST",
        "OCI platform digests do not match the receipt.",
      );
    }
  }

  // Verify exact asset set and byte hashes on disk (rejecting missing, modified, or extra/replaced files).
  const diskEntries = (await NodeFSP.readdir(input.releaseDir))
    .filter((entry) => entry !== RELEASE_RECEIPT_FILENAME)
    .sort();
  const expectedAssetNames = receipt.assets.map((asset) => asset.name).sort();
  if (
    diskEntries.length !== expectedAssetNames.length ||
    diskEntries.some((name, index) => name !== expectedAssetNames[index])
  ) {
    throw new ReleasePromotionError(
      "ASSET_MISMATCH",
      `Release asset list drifted from receipt. Expected [${expectedAssetNames.join(", ")}], found [${diskEntries.join(", ")}].`,
    );
  }

  const verifiedByName = new Map<string, ReleaseAssetRecord>();
  let sha256SumsRaw: string | undefined;
  for (const expectedAsset of receipt.assets) {
    if (!isSafeReleaseAssetName(expectedAsset.name)) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `Unsafe asset name in receipt: "${expectedAsset.name}".`,
      );
    }
    const fullPath = NodePath.join(input.releaseDir, expectedAsset.name);
    const bytes = await NodeFSP.readFile(fullPath);
    const actualSha256 = sha256Hex(bytes);
    const actualSha512 = sha512Base64(bytes);
    if (
      bytes.byteLength !== expectedAsset.size ||
      actualSha256 !== expectedAsset.sha256 ||
      actualSha512 !== expectedAsset.sha512
    ) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `Asset "${expectedAsset.name}" bytes do not match receipt.`,
      );
    }
    verifiedByName.set(expectedAsset.name, expectedAsset);
    if (expectedAsset.name === "SHA256SUMS") {
      sha256SumsRaw = bytes.toString("utf8");
    }
  }

  if (sha256SumsRaw === undefined) {
    throw new ReleasePromotionError("ASSET_MISMATCH", "Verified release is missing SHA256SUMS.");
  }
  const checksumMap = parseSha256Sums(sha256SumsRaw);
  for (const [assetName, expectedHash] of checksumMap) {
    const record = verifiedByName.get(assetName);
    if (!record || record.sha256 !== expectedHash) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `SHA256SUMS entry for "${assetName}" does not match verified release asset.`,
      );
    }
  }

  for (const expectedManifest of receipt.updaterManifests) {
    if (!isSafeReleaseAssetName(expectedManifest.name)) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `Unsafe updater manifest name in receipt: "${expectedManifest.name}".`,
      );
    }
    const raw = await NodeFSP.readFile(
      NodePath.join(input.releaseDir, expectedManifest.name),
      "utf8",
    );
    const parsed = parseUpdaterManifest(expectedManifest.name, raw);
    if (parsed.sha256 !== expectedManifest.sha256 || parsed.version !== input.expectedVersion) {
      throw new ReleasePromotionError(
        "ASSET_MISMATCH",
        `Updater manifest "${expectedManifest.name}" does not match receipt.`,
      );
    }
    for (const fileEntry of parsed.files) {
      const targetName = NodePath.basename(fileEntry.url);
      const record = verifiedByName.get(targetName);
      if (!record || record.sha512 !== fileEntry.sha512 || record.size !== fileEntry.size) {
        throw new ReleasePromotionError(
          "ASSET_MISMATCH",
          `Updater manifest "${expectedManifest.name}" sha512/size mismatch for "${targetName}".`,
        );
      }
    }
  }

  if (input.wasmDir !== undefined) {
    const actualWasm = await inspectWebWasmDir(input.wasmDir, {
      version: input.expectedVersion,
      sourceSha: input.expectedSourceSha,
    });
    if (
      actualWasm.wasmSha256 !== receipt.webWasm.wasmSha256 ||
      actualWasm.wasmBytes !== receipt.webWasm.wasmBytes ||
      JSON.stringify(actualWasm.files) !== JSON.stringify(receipt.webWasm.files)
    ) {
      throw new ReleasePromotionError(
        "WASM_MISMATCH",
        "Staged GPUI WASM files do not match the release receipt.",
      );
    }
  }

  return {
    draftReleaseId: draftRelease.id,
    tag: receipt.tag,
    version: receipt.version,
    channel: receipt.channel,
    sourceSha: receipt.sourceSha,
    receiptSha256: actualReceiptSha256,
    ociDigest: receipt.serverImage.digest,
    assetCount: receipt.assets.length,
    wasmSha256: receipt.webWasm.wasmSha256,
  };
}

function ghApiJson<T>(endpoint: string): T {
  const stdout = NodeChildProcess.execFileSync("gh", ["api", "--paginate", "--slurp", endpoint], {
    encoding: "utf8",
    maxBuffer: GH_API_MAX_BUFFER_BYTES,
    stdio: ["ignore", "pipe", "pipe"],
  });
  const trimmed = stdout.trim();
  if (trimmed.length === 0) return [] as unknown as T;
  const pages = JSON.parse(trimmed) as unknown;
  if (Array.isArray(pages)) {
    return pages.flat() as unknown as T;
  }
  return pages as T;
}

async function main() {
  const [subcommand, ...rest] = process.argv.slice(2);
  if (subcommand === "check-availability") {
    const { values } = NodeUtil.parseArgs({
      args: rest,
      options: {
        version: { type: "string" },
        repo: { type: "string" },
        "tags-file": { type: "string" },
        "releases-file": { type: "string" },
        "allow-existing-draft": { type: "boolean", default: false },
      },
    });
    if (!values.version) {
      throw new ReleasePromotionError("INVALID_INPUT", "--version is required.");
    }
    const existingTags: string[] = values["tags-file"]
      ? (JSON.parse(await NodeFSP.readFile(values["tags-file"], "utf8")) as string[])
      : values.repo
        ? ghApiJson<Array<{ ref: string }>>(`repos/${values.repo}/git/refs/tags?per_page=100`).map(
            (item) => item.ref,
          )
        : [];
    const existingReleases: ExistingGitHubRelease[] = values["releases-file"]
      ? (JSON.parse(
          await NodeFSP.readFile(values["releases-file"], "utf8"),
        ) as ExistingGitHubRelease[])
      : values.repo
        ? ghApiJson<ExistingGitHubRelease[]>(`repos/${values.repo}/releases?per_page=100`)
        : [];

    assertReleaseVersionAvailable({
      version: values.version,
      existingTags,
      existingReleases,
      allowExistingDraft: values["allow-existing-draft"],
    });
    process.stdout.write(`Release version ${values.version} (v${values.version}) is available.\n`);
    return;
  }

  if (subcommand === "generate-receipt") {
    const { values } = NodeUtil.parseArgs({
      args: rest,
      options: {
        repository: { type: "string" },
        version: { type: "string" },
        "source-sha": { type: "string" },
        "run-id": { type: "string" },
        "release-dir": { type: "string" },
        "wasm-dir": { type: "string" },
        "image-repo": { type: "string" },
        "image-digest": { type: "string" },
        "amd64-digest": { type: "string" },
        "arm64-digest": { type: "string" },
        output: { type: "string" },
        "github-output": { type: "string" },
      },
    });
    for (const required of [
      "repository",
      "version",
      "source-sha",
      "run-id",
      "release-dir",
      "wasm-dir",
      "image-repo",
      "image-digest",
      "amd64-digest",
      "arm64-digest",
    ] as const) {
      if (!values[required]) {
        throw new ReleasePromotionError("INVALID_INPUT", `--${required} is required.`);
      }
    }
    const result = await createReleaseReceipt({
      repository: values.repository!,
      version: values.version!,
      sourceSha: values["source-sha"]!,
      workflowRunId: values["run-id"]!,
      releaseDir: values["release-dir"]!,
      wasmDir: values["wasm-dir"]!,
      serverImage: {
        repository: values["image-repo"]!,
        digest: values["image-digest"]!,
        amd64Digest: values["amd64-digest"]!,
        arm64Digest: values["arm64-digest"]!,
      },
    });
    const outputPath =
      values.output ?? NodePath.join(values["release-dir"]!, RELEASE_RECEIPT_FILENAME);
    await NodeFSP.writeFile(outputPath, result.receiptJson, "utf8");
    if (values["github-output"]) {
      await NodeFSP.appendFile(
        values["github-output"],
        `receipt_sha256=${result.receiptSha256}\n`,
        "utf8",
      );
    }
    process.stdout.write(
      `Wrote ${outputPath} (sha256: ${result.receiptSha256}, assets: ${result.receipt.assets.length}).\n`,
    );
    return;
  }

  if (subcommand === "verify-promotion") {
    const { values } = NodeUtil.parseArgs({
      args: rest,
      options: {
        receipt: { type: "string" },
        "expected-receipt-sha256": { type: "string" },
        repository: { type: "string" },
        version: { type: "string" },
        "source-sha": { type: "string" },
        "run-id": { type: "string" },
        "image-repo": { type: "string" },
        "release-dir": { type: "string" },
        "wasm-dir": { type: "string" },
        "oci-digest": { type: "string" },
        "amd64-digest": { type: "string" },
        "arm64-digest": { type: "string" },
        "tags-file": { type: "string" },
        "releases-file": { type: "string" },
        repo: { type: "string" },
      },
    });
    for (const required of [
      "receipt",
      "expected-receipt-sha256",
      "repository",
      "version",
      "source-sha",
      "release-dir",
      "oci-digest",
    ] as const) {
      if (!values[required]) {
        throw new ReleasePromotionError("INVALID_INPUT", `--${required} is required.`);
      }
    }
    const receiptRaw = await NodeFSP.readFile(values.receipt!, "utf8");
    const existingTags: string[] = values["tags-file"]
      ? (JSON.parse(await NodeFSP.readFile(values["tags-file"], "utf8")) as string[])
      : values.repo
        ? ghApiJson<Array<{ ref: string }>>(`repos/${values.repo}/git/refs/tags?per_page=100`).map(
            (item) => item.ref,
          )
        : [];
    const existingReleases: ExistingGitHubRelease[] = values["releases-file"]
      ? (JSON.parse(
          await NodeFSP.readFile(values["releases-file"], "utf8"),
        ) as ExistingGitHubRelease[])
      : values.repo
        ? ghApiJson<ExistingGitHubRelease[]>(`repos/${values.repo}/releases?per_page=100`)
        : [];

    const summary = await verifyReleasePromotion({
      receiptRaw,
      expectedReceiptSha256: values["expected-receipt-sha256"]!,
      expectedRepository: values.repository!,
      expectedVersion: values.version!,
      expectedSourceSha: values["source-sha"]!,
      ...(values["run-id"] ? { expectedWorkflowRunId: values["run-id"] } : {}),
      ...(values["image-repo"] ? { expectedServerImageRepository: values["image-repo"] } : {}),
      releaseDir: values["release-dir"]!,
      ...(values["wasm-dir"] ? { wasmDir: values["wasm-dir"] } : {}),
      actualOciDigest: values["oci-digest"]!,
      ...(values["amd64-digest"] && values["arm64-digest"]
        ? {
            actualPlatformDigests: {
              amd64: values["amd64-digest"],
              arm64: values["arm64-digest"],
            },
          }
        : {}),
      existingTags,
      existingReleases,
    });
    process.stdout.write(`${JSON.stringify(summary)}\n`);
    return;
  }

  throw new ReleasePromotionError(
    "INVALID_INPUT",
    `Unknown subcommand "${subcommand ?? ""}". Expected check-availability, generate-receipt, or verify-promotion.`,
  );
}

if (import.meta.main) {
  main().catch((error: unknown) => {
    const message = error instanceof Error ? error.message : String(error);
    const code = error instanceof ReleasePromotionError ? error.code : "ERROR";
    process.stderr.write(`release-promotion [${code}]: ${message}\n`);
    process.exit(1);
  });
}
