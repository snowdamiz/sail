// @effect-diagnostics nodeBuiltinImport:off - Tests release qualification, receipt verification, and immutability guards against isolated fixture directories.
import * as NodeChildProcess from "node:child_process";
import * as NodeCrypto from "node:crypto";
import * as NodeFSP from "node:fs/promises";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeUtil from "node:util";
import { describe, expect, it } from "vite-plus/test";

import { buildDesktopInstallers, verifyReleaseChecksums } from "./build-desktop-installers.ts";
import {
  RELEASE_RECEIPT_FILENAME,
  ReleasePromotionError,
  assertNoAssetReplacement,
  assertReleaseVersionAvailable,
  createReleaseReceipt,
  sha512Base64,
  verifyReleasePromotion,
} from "./release-promotion.ts";

const execute = NodeUtil.promisify(NodeChildProcess.execFile);

const SOURCE_SHA = "a".repeat(40);
const OTHER_SOURCE_SHA = "b".repeat(40);
const INDEX_DIGEST = `sha256:${"1".repeat(64)}`;
const OTHER_INDEX_DIGEST = `sha256:${"2".repeat(64)}`;
const AMD64_DIGEST = `sha256:${"3".repeat(64)}`;
const ARM64_DIGEST = `sha256:${"4".repeat(64)}`;

async function createReleaseFixture(version = "0.1.19") {
  const root = await NodeFSP.mkdtemp(NodePath.join(NodeOS.tmpdir(), "sail-promo-fixture-"));
  const releaseDir = NodePath.join(root, "release");
  const wasmDir = NodePath.join(root, "wasm");
  await NodeFSP.mkdir(releaseDir, { recursive: true });
  await NodeFSP.mkdir(wasmDir, { recursive: true });

  const macArm64ZipName = `Sail-${version}-arm64.zip`;
  const macX64ZipName = `Sail-${version}-x64.zip`;
  const macArm64ZipBytes = Buffer.from(`mac-arm64-zip-${version}`);
  const macX64ZipBytes = Buffer.from(`mac-x64-zip-${version}`);
  const linuxX64AppImageBytes = Buffer.from(`linux-x64-appimage-${version}`);
  const linuxArm64AppImageBytes = Buffer.from(`linux-arm64-appimage-${version}`);
  const cliX64Bytes = Buffer.from(`cli-x64-${version}`);
  const cliArm64Bytes = Buffer.from(`cli-arm64-${version}`);

  await NodeFSP.writeFile(NodePath.join(releaseDir, macArm64ZipName), macArm64ZipBytes);
  await NodeFSP.writeFile(NodePath.join(releaseDir, macX64ZipName), macX64ZipBytes);
  await NodeFSP.writeFile(NodePath.join(releaseDir, "Sail-x86_64.AppImage"), linuxX64AppImageBytes);
  await NodeFSP.writeFile(
    NodePath.join(releaseDir, "Sail-arm64.AppImage"),
    linuxArm64AppImageBytes,
  );
  await NodeFSP.writeFile(NodePath.join(releaseDir, `t3-${version}-linux-x64.tar.gz`), cliX64Bytes);
  await NodeFSP.writeFile(
    NodePath.join(releaseDir, `t3-${version}-linux-arm64.tar.gz`),
    cliArm64Bytes,
  );
  await NodeFSP.writeFile(NodePath.join(releaseDir, "install.sh"), "#!/bin/sh\necho install\n");

  const macUpdaterYaml = [
    `version: ${version}`,
    "files:",
    `  - url: ${macArm64ZipName}`,
    `    sha512: ${sha512Base64(macArm64ZipBytes)}`,
    `    size: ${macArm64ZipBytes.byteLength}`,
    `  - url: ${macX64ZipName}`,
    `    sha512: ${sha512Base64(macX64ZipBytes)}`,
    `    size: ${macX64ZipBytes.byteLength}`,
    `path: ${macArm64ZipName}`,
    `sha512: ${sha512Base64(macArm64ZipBytes)}`,
    "releaseDate: '2026-11-28T00:00:00.000Z'",
    "",
  ].join("\n");
  await NodeFSP.writeFile(NodePath.join(releaseDir, "latest-mac.yml"), macUpdaterYaml, "utf8");

  await buildDesktopInstallers({
    version,
    repository: "snowdamiz/sail",
    outputDir: releaseDir,
    writeChecksums: true,
  });

  await NodeFSP.writeFile(NodePath.join(wasmDir, "index.html"), "<!doctype html><html></html>");
  await NodeFSP.writeFile(NodePath.join(wasmDir, "boot.js"), "console.log('boot');");
  await NodeFSP.writeFile(
    NodePath.join(wasmDir, "sail_client.js"),
    "export default async () => {};",
  );
  await NodeFSP.writeFile(
    NodePath.join(wasmDir, "sail_client_bg.wasm"),
    Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]),
  );

  const created = await createReleaseReceipt({
    repository: "snowdamiz/sail",
    version,
    sourceSha: SOURCE_SHA,
    workflowRunId: "123456789",
    releaseDir,
    wasmDir,
    serverImage: {
      repository: "ghcr.io/snowdamiz/sail-server",
      digest: INDEX_DIGEST,
      amd64Digest: AMD64_DIGEST,
      arm64Digest: ARM64_DIGEST,
    },
    createdAt: "2026-11-28T18:00:00.000Z",
  });
  await NodeFSP.writeFile(
    NodePath.join(releaseDir, RELEASE_RECEIPT_FILENAME),
    created.receiptJson,
    "utf8",
  );

  return {
    root,
    releaseDir,
    wasmDir,
    version,
    tag: `v${version}`,
    created,
    draftRelease: {
      id: 9001,
      tag_name: `v${version}`,
      draft: true,
      target_commitish: SOURCE_SHA,
    },
    async [Symbol.asyncDispose]() {
      await NodeFSP.rm(root, { recursive: true, force: true });
    },
  };
}

describe("release-promotion immutability and provenance guards", () => {
  it("rejects duplicate Git tags and duplicate draft releases for both stable and lane versions", () => {
    for (const version of ["0.1.19", "0.1.19-lane.p04"]) {
      const tag = `v${version}`;
      expect(() =>
        assertReleaseVersionAvailable({
          version,
          existingTags: [`refs/tags/${tag}`],
          existingReleases: [],
        }),
      ).toThrowError(
        expect.objectContaining({
          name: "ReleasePromotionError",
          code: "DUPLICATE_TAG",
        }),
      );

      expect(() =>
        assertReleaseVersionAvailable({
          version,
          existingTags: [],
          existingReleases: [{ id: 1, tag_name: tag, draft: true }],
        }),
      ).toThrowError(
        expect.objectContaining({
          name: "ReleasePromotionError",
          code: "DUPLICATE_DRAFT",
        }),
      );

      expect(() =>
        assertReleaseVersionAvailable({
          version,
          existingTags: [],
          existingReleases: [{ id: 2, tag_name: tag, draft: false }],
        }),
      ).toThrowError(
        expect.objectContaining({
          name: "ReleasePromotionError",
          code: "DUPLICATE_TAG",
        }),
      );
    }
  });

  it("rejects asset replacement on any existing release", () => {
    expect(() =>
      assertNoAssetReplacement({
        tag: "v0.1.19",
        existingAssetNames: ["SHA256SUMS", "Sail-0.1.19-arm64.zip"],
        candidateAssetNames: ["Sail-0.1.19-arm64.zip", "Sail-0.1.19-x64.zip"],
      }),
    ).toThrowError(
      expect.objectContaining({
        name: "ReleasePromotionError",
        code: "ASSET_REPLACEMENT",
      }),
    );
  });

  it("verifies a valid receipt, checksums, updater manifests, WASM bytes, and OCI digest", async () => {
    await using f = await createReleaseFixture("0.1.19");
    const verifiedChecksums = await verifyReleaseChecksums(f.releaseDir);
    expect(verifiedChecksums).toContain("Sail-0.1.19-arm64.zip");
    expect(verifiedChecksums).toContain("t3-0.1.19-linux-x64.tar.gz");

    const summary = await verifyReleasePromotion({
      receiptRaw: f.created.receiptJson,
      expectedReceiptSha256: f.created.receiptSha256,
      expectedRepository: "snowdamiz/sail",
      expectedVersion: f.version,
      expectedSourceSha: SOURCE_SHA,
      expectedWorkflowRunId: "123456789",
      releaseDir: f.releaseDir,
      wasmDir: f.wasmDir,
      actualOciDigest: INDEX_DIGEST,
      actualPlatformDigests: { amd64: AMD64_DIGEST, arm64: ARM64_DIGEST },
      existingTags: ["refs/tags/v0.1.18"],
      existingReleases: [{ id: 8000, tag_name: "v0.1.18", draft: false }, f.draftRelease],
    });
    expect(summary).toMatchObject({
      draftReleaseId: 9001,
      tag: "v0.1.19",
      version: "0.1.19",
      channel: "stable",
      sourceSha: SOURCE_SHA,
      ociDigest: INDEX_DIGEST,
    });
  });

  it("rejects a stale receipt (wrong digest, wrong run id, or already published draft)", async () => {
    await using f = await createReleaseFixture("0.1.19");

    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: "f".repeat(64),
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        releaseDir: f.releaseDir,
        actualOciDigest: INDEX_DIGEST,
        existingTags: [],
        existingReleases: [f.draftRelease],
      }),
    ).rejects.toMatchObject({ code: "STALE_RECEIPT" });

    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        expectedWorkflowRunId: "999999999",
        releaseDir: f.releaseDir,
        actualOciDigest: INDEX_DIGEST,
        existingTags: [],
        existingReleases: [f.draftRelease],
      }),
    ).rejects.toMatchObject({ code: "STALE_RECEIPT" });

    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        releaseDir: f.releaseDir,
        actualOciDigest: INDEX_DIGEST,
        existingTags: [],
        existingReleases: [],
      }),
    ).rejects.toMatchObject({ code: "STALE_RECEIPT" });
  });

  it("rejects a wrong source SHA in the receipt or draft target_commitish", async () => {
    await using f = await createReleaseFixture("0.1.19");

    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: OTHER_SOURCE_SHA,
        releaseDir: f.releaseDir,
        actualOciDigest: INDEX_DIGEST,
        existingTags: [],
        existingReleases: [f.draftRelease],
      }),
    ).rejects.toMatchObject({ code: "WRONG_SOURCE_SHA" });

    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        releaseDir: f.releaseDir,
        actualOciDigest: INDEX_DIGEST,
        existingTags: [],
        existingReleases: [{ ...f.draftRelease, target_commitish: OTHER_SOURCE_SHA }],
      }),
    ).rejects.toMatchObject({ code: "WRONG_SOURCE_SHA" });
  });

  it("rejects a changed OCI index or platform digest", async () => {
    await using f = await createReleaseFixture("0.1.19");

    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        releaseDir: f.releaseDir,
        actualOciDigest: OTHER_INDEX_DIGEST,
        existingTags: [],
        existingReleases: [f.draftRelease],
      }),
    ).rejects.toMatchObject({ code: "CHANGED_OCI_DIGEST" });

    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        releaseDir: f.releaseDir,
        actualOciDigest: INDEX_DIGEST,
        actualPlatformDigests: { amd64: OTHER_INDEX_DIGEST, arm64: ARM64_DIGEST },
        existingTags: [],
        existingReleases: [f.draftRelease],
      }),
    ).rejects.toMatchObject({ code: "CHANGED_OCI_DIGEST" });
  });

  it("rejects modified release assets, extra replaced assets, or drifted WASM bytes", async () => {
    await using f = await createReleaseFixture("0.1.19");

    // Mutate one asset byte after receipt generation.
    await NodeFSP.writeFile(
      NodePath.join(f.releaseDir, "Sail-0.1.19-arm64.zip"),
      Buffer.from("tampered-bytes"),
    );
    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        releaseDir: f.releaseDir,
        actualOciDigest: INDEX_DIGEST,
        existingTags: [],
        existingReleases: [f.draftRelease],
      }),
    ).rejects.toMatchObject({ code: "ASSET_MISMATCH" });

    // Restore original asset, mutate WASM bytes.
    await NodeFSP.writeFile(
      NodePath.join(f.releaseDir, "Sail-0.1.19-arm64.zip"),
      Buffer.from("mac-arm64-zip-0.1.19"),
    );
    await NodeFSP.writeFile(
      NodePath.join(f.wasmDir, "sail_client_bg.wasm"),
      Buffer.from([0x00, 0x61, 0x73, 0x6d, 0xff]),
    );
    await expect(
      verifyReleasePromotion({
        receiptRaw: f.created.receiptJson,
        expectedReceiptSha256: f.created.receiptSha256,
        expectedRepository: "snowdamiz/sail",
        expectedVersion: f.version,
        expectedSourceSha: SOURCE_SHA,
        releaseDir: f.releaseDir,
        wasmDir: f.wasmDir,
        actualOciDigest: INDEX_DIGEST,
        existingTags: [],
        existingReleases: [f.draftRelease],
      }),
    ).rejects.toMatchObject({ code: "WASM_MISMATCH" });
  });

  it("executes CLI check-availability and verify-promotion against fixture files", async () => {
    await using f = await createReleaseFixture("0.1.19-lane.p04");
    const tagsFile = NodePath.join(f.root, "tags.json");
    const releasesFile = NodePath.join(f.root, "releases.json");
    await NodeFSP.writeFile(tagsFile, JSON.stringify(["refs/tags/v0.1.18"]), "utf8");
    await NodeFSP.writeFile(releasesFile, JSON.stringify([f.draftRelease]), "utf8");

    const scriptPath = NodePath.join(import.meta.dirname, "release-promotion.ts");

    // Duplicate draft aborts check-availability with exit code 1.
    await expect(
      execute(process.execPath, [
        scriptPath,
        "check-availability",
        "--version",
        f.version,
        "--tags-file",
        tagsFile,
        "--releases-file",
        releasesFile,
      ]),
    ).rejects.toThrow("DUPLICATE_DRAFT");

    // Valid promotion receipt succeeds.
    const { stdout } = await execute(process.execPath, [
      scriptPath,
      "verify-promotion",
      "--receipt",
      NodePath.join(f.releaseDir, RELEASE_RECEIPT_FILENAME),
      "--expected-receipt-sha256",
      f.created.receiptSha256,
      "--repository",
      "snowdamiz/sail",
      "--version",
      f.version,
      "--source-sha",
      SOURCE_SHA,
      "--release-dir",
      f.releaseDir,
      "--wasm-dir",
      f.wasmDir,
      "--oci-digest",
      INDEX_DIGEST,
      "--tags-file",
      tagsFile,
      "--releases-file",
      releasesFile,
    ]);
    const parsed = JSON.parse(stdout) as { readonly tag: string; readonly receiptSha256: string };
    expect(parsed.tag).toBe(`v${f.version}`);
    expect(parsed.receiptSha256).toBe(f.created.receiptSha256);

    // Ensure ReleasePromotionError instance check works.
    expect(new ReleasePromotionError("STALE_RECEIPT", "stale")).toBeInstanceOf(Error);
    expect(NodeCrypto.createHash("sha256").update(f.created.receiptJson).digest("hex")).toBe(
      f.created.receiptSha256,
    );
  });
});
