// @effect-diagnostics nodeBuiltinImport:off -- utimesSync and createHash verify .git/index byte-for-byte immutability after mtime changes.
import * as NodeCrypto from "node:crypto";
import * as NodeFS from "node:fs";
import * as PlatformNodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { expect, it } from "@effect/vitest";
import * as HostProcess from "@t3tools/shared/HostProcess";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Path from "effect/Path";
import * as Result from "effect/Result";
import { describe } from "vite-plus/test";

import * as ServerConfig from "../config.ts";
import * as ProcessRunner from "../processRunner.ts";
import * as VcsProcess from "./VcsProcess.ts";
import * as WorkspaceBundle from "./WorkspaceBundle.ts";

const GIT_TEST_ENV: Readonly<Record<string, string>> = {
  GIT_AUTHOR_NAME: "Test Author",
  GIT_AUTHOR_EMAIL: "test@example.com",
  GIT_COMMITTER_NAME: "Test Author",
  GIT_COMMITTER_EMAIL: "test@example.com",
  GIT_CONFIG_NOSYSTEM: "1",
};

const makeTestLayer = () => {
  const basePlatform = Layer.mergeAll(NodeServices.layer, PlatformNodeCrypto.layer);
  const serverConfig = ServerConfig.layerTest(process.cwd(), {
    prefix: "t3-workspace-bundle-test-",
  }).pipe(Layer.provide(basePlatform));
  const processRunner = ProcessRunner.layer.pipe(Layer.provide(basePlatform));
  const vcsProcess = VcsProcess.layer.pipe(Layer.provide(Layer.merge(basePlatform, processRunner)));
  return WorkspaceBundle.layer.pipe(
    Layer.provideMerge(Layer.mergeAll(basePlatform, serverConfig, vcsProcess)),
  );
};

const git = (cwd: string, args: ReadonlyArray<string>) =>
  Effect.gen(function* () {
    const vcsProcess = yield* VcsProcess.VcsProcess;
    const output = yield* vcsProcess.run({
      operation: "WorkspaceBundle.test.git",
      command: "git",
      args,
      cwd,
      env: GIT_TEST_ENV,
      timeoutMs: 15_000,
    });
    return output.stdout;
  });

const listTransferRefs = (cwd: string) =>
  git(cwd, ["for-each-ref", "--format=%(refname)", "refs/t3-transfer"]).pipe(
    Effect.map((stdout) =>
      stdout
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => line.length > 0),
    ),
  );

describe("WorkspaceBundle", () => {
  it.effect(
    "round-trips unpushed commits, staged/unstaged/deleted/untracked files losslessly without remote",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-roundtrip-" });
        const srcRepo = path.join(root, "src-repo");
        const dstRepo = path.join(root, "dst-repo");
        const bundlePath = path.join(root, "transfer.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* fs.makeDirectory(dstRepo, { recursive: true });

        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, ".gitignore"), "ignored.log\n");
        yield* fs.writeFileString(path.join(srcRepo, "a.txt"), "base-a\n");
        yield* fs.writeFileString(path.join(srcRepo, "b.txt"), "base-b\n");
        yield* fs.writeFileString(path.join(srcRepo, "c.txt"), "base-c\n");
        yield* fs.writeFileString(path.join(srcRepo, "d.txt"), "base-d\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "initial commit"]);

        // Create an unpushed feature branch with an extra commit.
        yield* git(srcRepo, ["checkout", "-b", "feat/lossless-state"]);
        yield* fs.writeFileString(path.join(srcRepo, "committed.txt"), "unpushed commit content\n");
        yield* git(srcRepo, ["add", "committed.txt"]);
        yield* git(srcRepo, ["commit", "-m", "unpushed feature commit"]);

        // Stage changes: modify a.txt, delete c.txt, add staged-am.txt & staged-ad.txt.
        yield* fs.writeFileString(path.join(srcRepo, "a.txt"), "staged-a\n");
        yield* fs.remove(path.join(srcRepo, "c.txt"));
        yield* fs.writeFileString(path.join(srcRepo, "staged-am.txt"), "staged-am\n");
        yield* fs.writeFileString(path.join(srcRepo, "staged-ad.txt"), "staged-ad\n");
        yield* git(srcRepo, ["add", "-A"]);

        // Apply distinct unstaged changes on top of staged index.
        yield* fs.writeFileString(path.join(srcRepo, "a.txt"), "unstaged-a\n"); // MM
        yield* fs.writeFileString(path.join(srcRepo, "b.txt"), "unstaged-b\n"); //  M
        yield* fs.remove(path.join(srcRepo, "d.txt")); //  D
        yield* fs.writeFileString(path.join(srcRepo, "staged-am.txt"), "unstaged-am\n"); // AM
        yield* fs.remove(path.join(srcRepo, "staged-ad.txt")); // AD
        yield* fs.makeDirectory(path.join(srcRepo, "nested"), { recursive: true });
        yield* fs.writeFileString(
          path.join(srcRepo, "nested", "untracked.txt"),
          "hello untracked\n",
        ); // ??
        yield* fs.writeFileString(path.join(srcRepo, "ignored.log"), "should not be bundled\n");

        const srcStatusBefore = yield* git(srcRepo, ["status", "--porcelain=v1", "-uall"]);
        const srcStagedDiffBefore = yield* git(srcRepo, ["diff", "--cached"]);
        const srcUnstagedDiffBefore = yield* git(srcRepo, ["diff"]);
        const srcHeadSha = (yield* git(srcRepo, ["rev-parse", "HEAD"])).trim();

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-roundtrip-1",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        expect(exported.branch).toBe("feat/lossless-state");
        expect(exported.headSha).toBe(srcHeadSha);
        expect(exported.isDetachedHead).toBe(false);
        expect(exported.hasStagedChanges).toBe(true);
        expect(exported.hasUnstagedChanges).toBe(true);
        expect(exported.hasUntrackedFiles).toBe(true);
        expect(exported.incremental).toBe(false);
        expect(exported.bundleSizeBytes).toBeGreaterThan(0);
        expect(exported.bundleSha256).toMatch(/^[a-f0-9]{64}$/);

        // Source index & status must be completely untouched and temp refs deleted.
        expect(yield* git(srcRepo, ["status", "--porcelain=v1", "-uall"])).toBe(srcStatusBefore);
        expect(yield* git(srcRepo, ["diff", "--cached"])).toBe(srcStagedDiffBefore);
        expect(yield* listTransferRefs(srcRepo)).toEqual([]);

        // Destination is an empty initialized git repo with no remote.
        yield* git(dstRepo, ["init", "-b", "main"]);
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-roundtrip-1",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        expect(imported.branch).toBe("feat/lossless-state");
        expect(imported.createdBranch).toBe(true);
        expect(imported.branchRenamedFrom).toBeNull();
        expect(imported.headSha).toBe(srcHeadSha);
        expect(imported.warnings).toEqual([]);

        // Exact status, staged diff, unstaged diff, and untracked contents match on destination.
        expect(yield* git(imported.worktreePath, ["status", "--porcelain=v1", "-uall"])).toBe(
          srcStatusBefore,
        );
        expect(yield* git(imported.worktreePath, ["diff", "--cached"])).toBe(srcStagedDiffBefore);
        expect(yield* git(imported.worktreePath, ["diff"])).toBe(srcUnstagedDiffBefore);
        expect(
          yield* fs.readFileString(path.join(imported.worktreePath, "nested", "untracked.txt")),
        ).toBe("hello untracked\n");
        expect(yield* fs.exists(path.join(imported.worktreePath, "ignored.log"))).toBe(false);
        expect(yield* listTransferRefs(dstRepo)).toEqual([]);

        // Cleanup helper removes the created worktree cleanly while preserving the branch ref.
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
        });
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${imported.branch}`])).trim()).toBe(
          srcHeadSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "handles full bundles when sharedRemoteRefs is omitted (stale destination remote), dirty checkout at pushed HEAD, and strict-ancestor incremental bundles",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-incremental-" });
        const bareRemote = path.join(root, "remote.git");
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const staleDstRepo = path.join(root, "stale-dst");

        yield* fs.makeDirectory(bareRemote, { recursive: true });
        yield* git(bareRemote, ["init", "--bare", "-b", "main"]);

        // Populate remote with 1 initial commit and clone staleDstRepo BEFORE newer commits arrive.
        const seedRepo = path.join(root, "seed");
        yield* fs.makeDirectory(seedRepo, { recursive: true });
        yield* git(seedRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(seedRepo, "base.txt"), "v1\n");
        yield* git(seedRepo, ["add", "-A"]);
        yield* git(seedRepo, ["commit", "-m", "c1"]);
        yield* git(seedRepo, ["remote", "add", "origin", bareRemote]);
        yield* git(seedRepo, ["push", "-u", "origin", "main"]);

        // staleDstRepo only has c1 (its origin/main is behind srcRepo's origin/main).
        yield* git(root, ["clone", bareRemote, staleDstRepo]);

        // Advance remote with c2 and clone srcRepo & dstRepo from updated remote.
        yield* fs.writeFileString(path.join(seedRepo, "base.txt"), "v2\n");
        yield* git(seedRepo, ["add", "-A"]);
        yield* git(seedRepo, ["commit", "-m", "c2"]);
        yield* git(seedRepo, ["push", "origin", "main"]);

        yield* git(root, ["clone", bareRemote, srcRepo]);
        yield* git(root, ["clone", bareRemote, dstRepo]);

        // Case (b): Omitting sharedRemoteRefs exports a FULL bundle so stale destination remotes import cleanly.
        const staleBundle = path.join(root, "stale-full.bundle");
        const staleExport = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-stale-dst",
          cwd: srcRepo,
          outputPath: staleBundle,
        });
        expect(staleExport.incremental).toBe(false);
        expect(staleExport.baseRef).toBeNull();

        const staleImport = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-stale-dst",
          repoCwd: staleDstRepo,
          bundlePath: staleBundle,
          sourceBranch: staleExport.branch,
          targetLabel: "boat",
        });
        expect(staleImport.branch).toBe("main-boat");
        expect(staleImport.createdBranch).toBe(true);
        expect(staleImport.branchRenamedFrom).toBe("main");
        expect(staleImport.headSha).toBe(staleExport.headSha);
        expect(yield* fs.readFileString(path.join(staleImport.worktreePath, "base.txt"))).toBe(
          "v2\n",
        );

        // Collision fallback: second transfer from `main` collides with `main-boat` -> `main-transfer-<shortId>`.
        const secondBundle = path.join(root, "clean-2.bundle");
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-abcd1234",
          cwd: srcRepo,
          outputPath: secondBundle,
        });
        const secondImport = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-abcd1234",
          repoCwd: staleDstRepo,
          bundlePath: secondBundle,
          sourceBranch: "main",
          targetLabel: "boat",
        });
        expect(secondImport.branch).toBe("main-transfer-xferabcd");
        expect(secondImport.createdBranch).toBe(true);
        expect(secondImport.branchRenamedFrom).toBe("main");

        // Case (a): Dirty checkout at pushed HEAD (HEAD == origin/main) WITH sharedRemoteRefs: ["refs/remotes/origin/main"].
        // Filtering out HEAD from excludeRefs ensures refs/t3-transfer/<id>/head is STILL bundled and imports cleanly.
        yield* fs.writeFileString(path.join(srcRepo, "base.txt"), "v2-staged\n");
        yield* git(srcRepo, ["add", "base.txt"]);
        yield* fs.writeFileString(path.join(srcRepo, "base.txt"), "v2-unstaged\n");
        yield* fs.writeFileString(path.join(srcRepo, "untracked-at-head.txt"), "hello-dirty\n");

        const dirtyAtHeadBundle = path.join(root, "dirty-at-head.bundle");
        const dirtyAtHeadExport = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-dirty-pushed-head",
          cwd: srcRepo,
          outputPath: dirtyAtHeadBundle,
          sharedRemoteRefs: ["refs/remotes/origin/main"],
        });
        expect(dirtyAtHeadExport.incremental).toBe(false);
        expect(dirtyAtHeadExport.baseRef).toBeNull();
        expect(dirtyAtHeadExport.hasStagedChanges).toBe(true);
        expect(dirtyAtHeadExport.hasUnstagedChanges).toBe(true);
        expect(dirtyAtHeadExport.hasUntrackedFiles).toBe(true);

        const dirtyAtHeadImport = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-dirty-pushed-head",
          repoCwd: dstRepo,
          bundlePath: dirtyAtHeadBundle,
          sourceBranch: dirtyAtHeadExport.branch,
          targetLabel: "boat",
        });
        expect(dirtyAtHeadImport.headSha).toBe(dirtyAtHeadExport.headSha);
        expect((yield* git(dirtyAtHeadImport.worktreePath, ["show", ":base.txt"])).trim()).toBe(
          "v2-staged",
        );
        expect(
          yield* fs.readFileString(path.join(dirtyAtHeadImport.worktreePath, "base.txt")),
        ).toBe("v2-unstaged\n");
        expect(
          yield* fs.readFileString(
            path.join(dirtyAtHeadImport.worktreePath, "untracked-at-head.txt"),
          ),
        ).toBe("hello-dirty\n");

        // Clean working tree before Case (c).
        yield* git(srcRepo, ["reset", "--hard", "HEAD"]);
        yield* fs.remove(path.join(srcRepo, "untracked-at-head.txt"));

        // Case (c): Valid incremental bundle where sharedRemoteRefs contains a strict ancestor present on destination.
        yield* git(srcRepo, ["checkout", "-b", "feat/ahead"]);
        yield* fs.writeFileString(path.join(srcRepo, "ahead.txt"), "ahead\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "ahead commit"]);
        yield* fs.writeFileString(path.join(srcRepo, "ahead.txt"), "ahead dirty\n");

        const aheadBundle = path.join(root, "ahead.bundle");
        const aheadExport = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-ahead-inc",
          cwd: srcRepo,
          outputPath: aheadBundle,
          sharedRemoteRefs: ["refs/remotes/origin/main", "HEAD"],
        });
        expect(aheadExport.incremental).toBe(true);
        expect(aheadExport.baseRef).toBe("refs/remotes/origin/main");

        const aheadImport = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-ahead-inc",
          repoCwd: dstRepo,
          bundlePath: aheadBundle,
          sourceBranch: aheadExport.branch,
          targetLabel: "boat",
        });
        expect(aheadImport.branch).toBe("feat/ahead");
        expect(aheadImport.createdBranch).toBe(true);
        expect(yield* fs.readFileString(path.join(aheadImport.worktreePath, "ahead.txt"))).toBe(
          "ahead dirty\n",
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "reports createdBranch: false when reusing an idle pre-existing branch at the same SHA",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-reuse-branch-" });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "reuse.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "v1\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(srcRepo, ["checkout", "-b", "feat/existing"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "v2\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feat"]);

        // Clone to destination and switch destination back to main so feat/existing exists locally but is idle.
        yield* git(root, ["clone", srcRepo, dstRepo]);
        yield* git(dstRepo, ["checkout", "-b", "main", "origin/main"]);

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-reuse-branch",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-reuse-branch",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        expect(imported.branch).toBe("feat/existing");
        expect(imported.createdBranch).toBe(false);

        // Removing the worktree without passing branch preserves the pre-existing branch.
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
        });
        const branchRef = (yield* git(dstRepo, [
          "rev-parse",
          "--verify",
          "refs/heads/feat/existing",
        ])).trim();
        expect(branchRef).toBe(exported.headSha);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "does not modify .git/index bytes even when a tracked file mtime changes without content edits",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-index-immutable-" });
        const repo = path.join(root, "repo");
        const bundlePath = path.join(root, "index-check.bundle");

        yield* fs.makeDirectory(repo, { recursive: true });
        yield* git(repo, ["init", "-b", "main"]);
        const trackedFile = path.join(repo, "tracked.txt");
        yield* fs.writeFileString(trackedFile, "immutable content\n");
        yield* git(repo, ["add", "-A"]);
        yield* git(repo, ["commit", "-m", "initial"]);

        // Bump tracked file mtime without changing contents (would normally trigger git status stat-cache refresh).
        const futureSec = Math.floor(NodeFS.statSync(trackedFile).mtimeMs / 1000) + 120;
        NodeFS.utimesSync(trackedFile, futureSec, futureSec);

        const indexPath = path.join(repo, ".git", "index");
        const indexBefore = NodeFS.readFileSync(indexPath);
        const shaBefore = NodeCrypto.createHash("sha256").update(indexBefore).digest("hex");

        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-index-immutable",
          cwd: repo,
          outputPath: bundlePath,
        });

        const indexAfter = NodeFS.readFileSync(indexPath);
        const shaAfter = NodeCrypto.createHash("sha256").update(indexAfter).digest("hex");
        expect(shaAfter).toBe(shaBefore);
        expect(indexAfter.equals(indexBefore)).toBe(true);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "handles detached HEAD and runs beforeApplyDirtyLayers hook before restoring dirty edits",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-detached-" });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "detached.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "app.txt"), "clean-head\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);

        // Detach HEAD and make dirty changes.
        const headSha = (yield* git(srcRepo, ["rev-parse", "HEAD"])).trim();
        yield* git(srcRepo, ["checkout", "--detach", headSha]);
        yield* fs.writeFileString(path.join(srcRepo, "app.txt"), "dirty-after-setup\n");
        yield* fs.writeFileString(path.join(srcRepo, "notes.txt"), "untracked-note\n");

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-det999",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        expect(exported.branch).toBeNull();
        expect(exported.isDetachedHead).toBe(true);

        yield* git(dstRepo, ["init", "-b", "main"]);
        let appContentDuringHook = "";
        let notesExistedDuringHook = true;
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-det999",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: null,
          targetLabel: "local",
          beforeApplyDirtyLayers: (worktreePath) =>
            Effect.gen(function* () {
              appContentDuringHook = yield* fs.readFileString(path.join(worktreePath, "app.txt"));
              notesExistedDuringHook = yield* fs.exists(path.join(worktreePath, "notes.txt"));
              yield* fs.writeFileString(
                path.join(worktreePath, "setup-marker.txt"),
                "from-setup\n",
              );
            }).pipe(Effect.orDie),
        });

        expect(imported.branch).toBe("local-transfer-xferdet9");
        expect(imported.createdBranch).toBe(true);
        expect(imported.warnings[0]).toContain("detached HEAD");
        // Hook saw clean HEAD before dirty layers were applied.
        expect(appContentDuringHook).toBe("clean-head\n");
        expect(notesExistedDuringHook).toBe(false);
        // Dirty layers were applied after the hook, while preserving non-colliding setup output.
        expect(yield* fs.readFileString(path.join(imported.worktreePath, "app.txt"))).toBe(
          "dirty-after-setup\n",
        );
        expect(yield* fs.readFileString(path.join(imported.worktreePath, "notes.txt"))).toBe(
          "untracked-note\n",
        );
        expect(yield* fs.readFileString(path.join(imported.worktreePath, "setup-marker.txt"))).toBe(
          "from-setup\n",
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "enforces bundle ceiling with top offending paths and detects LFS / dirty submodule warnings",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-limits-" });
        const subRepo = path.join(root, "sub-origin");
        const repo = path.join(root, "repo");
        const bundlePath = path.join(root, "out.bundle");

        yield* fs.makeDirectory(subRepo, { recursive: true });
        yield* git(subRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(subRepo, "sub.txt"), "v1\n");
        yield* git(subRepo, ["add", "-A"]);
        yield* git(subRepo, ["commit", "-m", "sub init"]);

        yield* fs.makeDirectory(repo, { recursive: true });
        yield* git(repo, ["init", "-b", "main"]);
        yield* fs.writeFileString(
          path.join(repo, ".gitattributes"),
          "*.bin filter=lfs diff=lfs merge=lfs -text\n",
        );
        yield* fs.writeFileString(path.join(repo, "readme.md"), "hello\n");
        yield* git(repo, ["add", "-A"]);
        yield* git(repo, ["commit", "-m", "init"]);
        yield* git(repo, [
          "-c",
          "protocol.file.allow=always",
          "submodule",
          "add",
          subRepo,
          "vendor/sub",
        ]);
        yield* git(repo, ["commit", "-m", "add submodule"]);

        // Advance submodule commit without committing parent gitlink -> dirty/shifted submodule.
        const subWorktree = path.join(repo, "vendor", "sub");
        yield* fs.writeFileString(path.join(subWorktree, "sub.txt"), "v2\n");
        yield* git(subWorktree, ["add", "-A"]);
        yield* git(subWorktree, ["commit", "-m", "sub advance"]);

        // Create oversized untracked files exceeding a 2 KiB cap.
        yield* fs.writeFileString(path.join(repo, "huge.bin"), "x".repeat(4096));
        yield* fs.writeFileString(path.join(repo, "medium.bin"), "y".repeat(512));

        const tooLarge = yield* Effect.result(
          bundleService.exportWorkspaceBundle({
            transferId: "xfer-too-large",
            cwd: repo,
            outputPath: bundlePath,
            maxBundleBytes: 2048,
          }),
        );
        expect(Result.isFailure(tooLarge)).toBe(true);
        if (Result.isFailure(tooLarge)) {
          expect(tooLarge.failure.code).toBe("bundle_too_large");
          expect(tooLarge.failure.offendingPaths?.[0]?.path).toBe("huge.bin");
          expect(tooLarge.failure.offendingPaths?.[0]?.sizeBytes).toBe(4096);
        }
        expect(yield* fs.exists(bundlePath)).toBe(false);

        // Remove huge file, verify both LFS and dirty submodule warnings are emitted.
        yield* fs.remove(path.join(repo, "huge.bin"));
        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-lfs-warn",
          cwd: repo,
          outputPath: bundlePath,
        });
        expect(exported.warnings.some((w) => w.includes("Git LFS"))).toBe(true);
        expect(exported.warnings.some((w) => w.includes("vendor/sub"))).toBe(true);

        // Non-git directory fails with not_git_repo.
        const nonGit = path.join(root, "not-a-repo");
        yield* fs.makeDirectory(nonGit, { recursive: true });
        const notGitResult = yield* Effect.result(
          bundleService.exportWorkspaceBundle({
            transferId: "xfer-non-git",
            cwd: nonGit,
            outputPath: path.join(root, "nongit.bundle"),
          }),
        );
        expect(Result.isFailure(notGitResult)).toBe(true);
        if (Result.isFailure(notGitResult)) {
          expect(notGitResult.failure.code).toBe("not_git_repo");
        }
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "passes validated strict-ancestor commit SHAs (not moving ref names) to git bundle create --not",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-sha-not-" });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "sha-not.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "c1\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "c1"]);
        const c1Sha = (yield* git(srcRepo, ["rev-parse", "HEAD"])).trim();

        // Clone destination at c1 only.
        yield* git(root, ["clone", srcRepo, dstRepo]);

        // Set refs/remotes/origin/main to c1 in srcRepo, then create c2 ahead of it.
        yield* git(srcRepo, ["update-ref", "refs/remotes/origin/main", c1Sha]);
        yield* git(srcRepo, ["checkout", "-b", "feat/sha-race"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "c2\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "c2"]);
        const c2Sha = (yield* git(srcRepo, ["rev-parse", "HEAD"])).trim();
        expect(c2Sha).not.toBe(c1Sha);

        // Wrap VcsProcess to advance refs/remotes/origin/main -> c2 (HEAD) right after
        // checkBaseRef validates c1, simulating a concurrent `git fetch` racing bundle creation.
        const recordedBundleArgs: Array<ReadonlyArray<string>> = [];
        let advancedRef = false;
        const racingVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            Effect.gen(function* () {
              if (runInput.operation === "WorkspaceBundle.createIncrementalBundle") {
                recordedBundleArgs.push(runInput.args);
              }
              const result = yield* baseVcsProcess.run(runInput);
              if (runInput.operation === "WorkspaceBundle.checkBaseRef" && !advancedRef) {
                advancedRef = true;
                yield* baseVcsProcess.run({
                  operation: "WorkspaceBundle.test.raceAdvanceRef",
                  command: "git",
                  args: ["update-ref", "refs/remotes/origin/main", c2Sha],
                  cwd: srcRepo,
                  env: GIT_TEST_ENV,
                  timeoutMs: 15_000,
                });
              }
              return result;
            }),
        });

        const racingBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(racingVcsLayer),
        );

        const exported = yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          return yield* svc.exportWorkspaceBundle({
            transferId: "xfer-sha-race",
            cwd: srcRepo,
            outputPath: bundlePath,
            sharedRemoteRefs: ["refs/remotes/origin/main"],
          });
        }).pipe(Effect.provide(racingBundleLayer));

        expect(advancedRef).toBe(true);
        expect(exported.incremental).toBe(true);
        expect(exported.baseRef).toBe("refs/remotes/origin/main");
        expect(exported.headSha).toBe(c2Sha);

        // Verify git bundle create received the immutable validated commit SHA, not the moving ref name.
        expect(recordedBundleArgs).toHaveLength(1);
        const args = recordedBundleArgs[0]!;
        const notIdx = args.indexOf("--not");
        expect(notIdx).toBeGreaterThan(-1);
        expect(args.slice(notIdx + 1)).toEqual([c1Sha]);
        expect(args).not.toContain("refs/remotes/origin/main");

        // Destination (at c1) imports the bundle cleanly and checks out c2.
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-sha-race",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });
        expect(imported.headSha).toBe(c2Sha);
        expect(yield* fs.readFileString(path.join(imported.worktreePath, "file.txt"))).toBe("c2\n");
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "propagates worktree removal and branch deletion errors instead of silently succeeding, and recovers cleanly on retry",
    () =>
      Effect.gen(function* () {
        const baseFs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* baseFs.makeTempDirectoryScoped({ prefix: "t3-wb-remove-err-" });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "remove-err.bundle");

        yield* baseFs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/remove-err"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-remove-err",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-remove-err",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        expect(imported.branch).toBe("feat/remove-err");
        expect(imported.createdBranch).toBe(true);
        expect(yield* baseFs.exists(imported.worktreePath)).toBe(true);

        let blockWorktreeRemoval = true;
        const fsRemoveCalls: Array<string> = [];
        const wrappedFsLayer = Layer.succeed(FileSystem.FileSystem, {
          ...baseFs,
          remove: (targetPath, removeOptions) =>
            Effect.sync(() => {
              fsRemoveCalls.push(targetPath);
            }).pipe(Effect.andThen(baseFs.remove(targetPath, removeOptions))),
        });
        const wrappedVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            blockWorktreeRemoval && runInput.operation === "WorkspaceBundle.removeWorktree"
              ? Effect.succeed({
                  exitCode: 128 as VcsProcess.VcsProcessOutput["exitCode"],
                  stdout: "",
                  stderr: "error: failed to delete worktree: Permission denied",
                  stdoutTruncated: false,
                  stderrTruncated: false,
                })
              : baseVcsProcess.run(runInput),
        });
        const faultBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(Layer.merge(wrappedFsLayer, wrappedVcsLayer)),
        );

        // 1. Worktree removal failure while directory still exists must fail with git_error and
        //    NEVER fall back to recursive fileSystem.remove!
        const worktreeFail = yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          return yield* Effect.result(
            svc.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
            }),
          );
        }).pipe(Effect.provide(faultBundleLayer));
        expect(Result.isFailure(worktreeFail)).toBe(true);
        if (Result.isFailure(worktreeFail)) {
          expect(worktreeFail.failure.code).toBe("git_error");
        }
        expect(fsRemoveCalls).toEqual([]);
        expect(yield* baseFs.exists(imported.worktreePath)).toBe(true);

        // 2. Unblock worktree removal: removes worktreePath cleanly while preserving
        //    refs/heads/feat/remove-err (so a retry import can cleanly reuse the branch).
        blockWorktreeRemoval = false;
        yield* baseBundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
        });
        expect(fsRemoveCalls).toEqual([]);
        expect(yield* baseFs.exists(imported.worktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/feat/remove-err"])).trim()).toBe(
          imported.branchHeadSha,
        );

        // 3. Subsequent call when worktree is already gone succeeds idempotently and preserves branch.
        yield* baseBundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
        });
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/feat/remove-err"])).trim()).toBe(
          imported.branchHeadSha,
        );

        // 4. Retrying the same transfer cleanly reuses the preserved unused branch.
        const retried = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-remove-err",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });
        expect(retried.branch).toBe("feat/remove-err");
        expect(retried.createdBranch).toBe(false);
        yield* baseBundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: retried.gitCommonDir,
          expectedGitCommonDirIdentity: retried.gitCommonDirIdentity,
          worktreePath: retried.worktreePath,
          expectedBranch: retried.branch,
          expectedHeadSha: retried.branchHeadSha,
        });
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "refuses to delete a locked worktree directory, fails with git_error while keeping registration, and removes cleanly after unlock",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-locked-wt-" });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "locked-wt.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/locked-wt"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-locked-wt",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-locked-wt",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        expect(imported.branch).toBe("feat/locked-wt");
        expect(imported.createdBranch).toBe(true);
        expect(yield* fs.exists(imported.worktreePath)).toBe(true);

        yield* git(dstRepo, ["worktree", "lock", "--reason", "in use", imported.worktreePath]);
        let unlocked = false;
        try {
          const lockedResult = yield* Effect.result(
            bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
              expectedBranch: imported.branch,
              expectedHeadSha: imported.branchHeadSha,
            }),
          );
          expect(Result.isFailure(lockedResult)).toBe(true);
          if (Result.isFailure(lockedResult)) {
            expect(lockedResult.failure.code).toBe("git_error");
          }

          // Locked worktree directory must NOT be rm -rf'd and must remain registered with its branch.
          expect(yield* fs.exists(imported.worktreePath)).toBe(true);
          expect(yield* fs.readFileString(path.join(imported.worktreePath, "file.txt"))).toBe(
            "feature\n",
          );
          const lockedPorcelain = yield* git(dstRepo, ["worktree", "list", "--porcelain"]);
          const realWorktreePath = yield* fs.realPath(imported.worktreePath);
          expect(lockedPorcelain).toContain(`worktree ${realWorktreePath}`);
          expect(lockedPorcelain).toContain("locked in use");
          expect((yield* git(dstRepo, ["branch", "--list", "feat/locked-wt"])).trim()).not.toBe("");

          // Unlock and retry: must delete worktree and unregister it while preserving branch.
          yield* git(dstRepo, ["worktree", "unlock", imported.worktreePath]);
          unlocked = true;

          yield* bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
          });
          expect(yield* fs.exists(imported.worktreePath)).toBe(false);
          const afterPorcelain = yield* git(dstRepo, ["worktree", "list", "--porcelain"]);
          expect(afterPorcelain).not.toContain(realWorktreePath);
          expect((yield* git(dstRepo, ["rev-parse", "refs/heads/feat/locked-wt"])).trim()).toBe(
            imported.branchHeadSha,
          );
        } finally {
          if (!unlocked) {
            yield* git(dstRepo, ["worktree", "unlock", imported.worktreePath]).pipe(Effect.ignore);
          }
        }
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect.skipIf(HostProcess.Platform.defaultValue() === "win32")(
    "detects a locked worktree whose path contains a literal newline via --porcelain -z and removes cleanly after unlock",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;

        const root = yield* fs.makeTempDirectoryScoped({ prefix: "t3-wb-newline-wt-" });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "newline-wt.bundle");
        const newlineWorktreePath = path.join(root, "wt-with-newline\nlocked-dir");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/newline-locked-wt"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-newline-locked-wt",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-newline-locked-wt",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
          worktreePath: newlineWorktreePath,
        });

        expect(imported.worktreePath).toBe(newlineWorktreePath);
        expect(imported.branch).toBe("feat/newline-locked-wt");
        expect(yield* fs.exists(imported.worktreePath)).toBe(true);

        yield* git(dstRepo, [
          "worktree",
          "lock",
          "--reason",
          "newline path lock",
          imported.worktreePath,
        ]);
        let unlocked = false;
        try {
          const lockedResult = yield* Effect.result(
            bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
              expectedBranch: imported.branch,
              expectedHeadSha: imported.branchHeadSha,
            }),
          );
          expect(Result.isFailure(lockedResult)).toBe(true);
          if (Result.isFailure(lockedResult)) {
            expect(lockedResult.failure.code).toBe("git_error");
            expect(lockedResult.failure.message).toContain("newline path lock");
          }

          // Locked worktree directory must NOT be recursively deleted and must stay registered.
          expect(yield* fs.exists(imported.worktreePath)).toBe(true);
          expect(yield* fs.readFileString(path.join(imported.worktreePath, "file.txt"))).toBe(
            "feature\n",
          );
          const lockedPorcelainZ = yield* git(dstRepo, ["worktree", "list", "--porcelain", "-z"]);
          const realWorktreePath = yield* fs.realPath(imported.worktreePath);
          expect(lockedPorcelainZ).toContain(`worktree ${realWorktreePath}\0`);
          expect(lockedPorcelainZ).toContain("locked newline path lock\0");
          expect(
            (yield* git(dstRepo, ["branch", "--list", "feat/newline-locked-wt"])).trim(),
          ).not.toBe("");

          // Unlock and retry: must remove directory and unregister worktree while preserving branch.
          yield* git(dstRepo, ["worktree", "unlock", imported.worktreePath]);
          unlocked = true;

          yield* bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
          });
          expect(yield* fs.exists(imported.worktreePath)).toBe(false);
          const afterPorcelainZ = yield* git(dstRepo, ["worktree", "list", "--porcelain", "-z"]);
          expect(afterPorcelainZ).not.toContain(`worktree ${realWorktreePath}\0`);
          expect(
            (yield* git(dstRepo, ["rev-parse", "refs/heads/feat/newline-locked-wt"])).trim(),
          ).toBe(imported.branchHeadSha);
        } finally {
          if (!unlocked) {
            yield* git(dstRepo, ["worktree", "unlock", imported.worktreePath]).pipe(Effect.ignore);
          }
        }
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "fails with WorkspaceBundleError without deleting the worktree directory when git worktree list stdout is truncated",
    () =>
      Effect.gen(function* () {
        const baseFs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* baseFs.makeTempDirectoryScoped({ prefix: "t3-wb-truncated-wt-" });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "truncated-wt.bundle");

        yield* baseFs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/truncated-wt"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-truncated-wt",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-truncated-wt",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        expect(yield* baseFs.exists(imported.worktreePath)).toBe(true);

        const observedListCalls: Array<{
          readonly args: ReadonlyArray<string>;
          readonly outputMode: VcsProcess.VcsProcessInput["outputMode"];
        }> = [];
        const truncatedVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.listWorktrees") {
              observedListCalls.push({
                args: runInput.args,
                outputMode: runInput.outputMode,
              });
              return Effect.succeed({
                exitCode: 0 as VcsProcess.VcsProcessOutput["exitCode"],
                stdout: `worktree ${dstRepo}\0HEAD 0000000000000000000000000000000000000000\0`,
                stderr: "",
                stdoutTruncated: true,
                stderrTruncated: false,
              });
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const truncatedBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(truncatedVcsLayer),
        );

        const truncatedResult = yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          return yield* Effect.result(
            svc.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
              expectedBranch: imported.branch,
              expectedHeadSha: imported.branchHeadSha,
            }),
          );
        }).pipe(Effect.provide(truncatedBundleLayer));

        expect(observedListCalls).toEqual([
          {
            args: ["worktree", "list", "--porcelain", "-z"],
            outputMode: "error",
          },
        ]);
        expect(Result.isFailure(truncatedResult)).toBe(true);
        if (Result.isFailure(truncatedResult)) {
          expect(truncatedResult.failure.code).toBe("git_error");
          expect(truncatedResult.failure.message).toContain("truncated");
        }

        // Worktree directory and files must remain intact on disk.
        expect(yield* baseFs.exists(imported.worktreePath)).toBe(true);
        expect(yield* baseFs.readFileString(path.join(imported.worktreePath, "file.txt"))).toBe(
          "feature\n",
        );
        expect((yield* git(dstRepo, ["branch", "--list", "feat/truncated-wt"])).trim()).not.toBe(
          "",
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );
  it.effect(
    "never deletes an externally created branch when interrupted after onWorktreeAllocated (both before and during git worktree add) and invokes onWorktreeCreated inside the lock",
    () =>
      Effect.gen(function* () {
        const baseFs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* baseFs.makeTempDirectoryScoped({
          prefix: "t3-wb-interrupt-ext-branch-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "interrupt-ext.bundle");

        yield* baseFs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/ext-branch-interrupt"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-ext-branch-interrupt",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        // Part 1: Interrupt while paused in onWorktreeAllocated (gitWorktreeAddInvoked === false)
        // after someone independently creates the requested branch in dstRepo.
        const allocPaused = yield* Deferred.make<void>();
        let allocatedBranchName = "";
        let allocatedWorktreePath = "";
        let clearedCount = 0;

        const fiber1 = yield* Effect.forkChild(
          baseBundleService.importWorkspaceBundle({
            transferId: "xfer-ext-branch-interrupt",
            repoCwd: dstRepo,
            bundlePath,
            sourceBranch: exported.branch,
            targetLabel: "boat",
            onWorktreeAllocated: (allocation) =>
              Effect.gen(function* () {
                allocatedBranchName = allocation.branch;
                allocatedWorktreePath = allocation.worktreePath;
                yield* Deferred.succeed(allocPaused, undefined);
                return yield* Effect.never;
              }),
            onWorktreeAllocationCleared: () =>
              Effect.sync(() => {
                clearedCount += 1;
              }),
          }),
        );
        yield* Deferred.await(allocPaused);
        expect(allocatedBranchName).toBe("feat/ext-branch-interrupt");

        // Independently create the branch in dstRepo before interrupting the transfer.
        yield* git(dstRepo, ["branch", allocatedBranchName]);
        const extBranchSha1 = (yield* git(dstRepo, [
          "rev-parse",
          `refs/heads/${allocatedBranchName}`,
        ])).trim();
        yield* Fiber.interrupt(fiber1);

        expect(clearedCount).toBe(1);
        expect(
          (yield* git(dstRepo, ["rev-parse", `refs/heads/${allocatedBranchName}`])).trim(),
        ).toBe(extBranchSha1);
        expect(yield* baseFs.exists(allocatedWorktreePath)).toBe(false);

        // Remove the external branch to run Part 2 on the same branch name.
        yield* git(dstRepo, ["branch", "-D", allocatedBranchName]);

        // Part 2: Pause right at VcsProcess.run("WorkspaceBundle.attachWorktreeBranch")
        // (after detached worktree creation, before atomic branch creation + attach),
        // independently create the branch in dstRepo, then interrupt.
        const addPaused = yield* Deferred.make<void>();
        let pauseAdd = true;
        let clearedCount2 = 0;
        let createdCallbackInsideLock = false;
        let lockHeld = false;

        const pausedVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.attachWorktreeBranch" && pauseAdd) {
              pauseAdd = false;
              return Deferred.succeed(addPaused, undefined).pipe(Effect.andThen(Effect.never));
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const pausedBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(pausedVcsLayer),
        );

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          let allocatedPath2 = "";
          const fiber2 = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-ext-branch-interrupt",
              repoCwd: dstRepo,
              bundlePath,
              sourceBranch: exported.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedPath2 = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCount2 += 1;
                }),
            }),
          );
          yield* Deferred.await(addPaused);
          yield* git(dstRepo, ["branch", "feat/ext-branch-interrupt"]);
          const extBranchSha2 = (yield* git(dstRepo, [
            "rev-parse",
            "refs/heads/feat/ext-branch-interrupt",
          ])).trim();
          yield* Fiber.interrupt(fiber2);

          expect(clearedCount2).toBe(1);
          expect(
            (yield* git(dstRepo, ["rev-parse", "refs/heads/feat/ext-branch-interrupt"])).trim(),
          ).toBe(extBranchSha2);
          expect(yield* baseFs.exists(allocatedPath2)).toBe(false);

          // Part 3: Normal import invokes onWorktreeCreated while still holding withWorktreeAllocationLock.
          const imported = yield* svc.importWorkspaceBundle({
            transferId: "xfer-ext-branch-interrupt",
            repoCwd: dstRepo,
            bundlePath,
            sourceBranch: exported.branch,
            targetLabel: "boat",
            withWorktreeAllocationLock: (effect) =>
              Effect.acquireUseRelease(
                Effect.sync(() => {
                  lockHeld = true;
                }),
                () => effect,
                () =>
                  Effect.sync(() => {
                    lockHeld = false;
                  }),
              ),
            onWorktreeCreated: () =>
              Effect.sync(() => {
                createdCallbackInsideLock = lockHeld;
              }),
          });
          expect(createdCallbackInsideLock).toBe(true);
          expect(imported.branch).not.toBe("feat/ext-branch-interrupt");
          expect(
            (yield* git(dstRepo, ["rev-parse", "refs/heads/feat/ext-branch-interrupt"])).trim(),
          ).toBe(extBranchSha2);
        }).pipe(Effect.provide(pausedBundleLayer));
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "never recursively deletes an unregistered directory or a worktree on a different branch when interrupted during add, and guards removeWorktree unregistered fallbacks",
    () =>
      Effect.gen(function* () {
        const baseFs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* baseFs.makeTempDirectoryScoped({
          prefix: "t3-wb-unregistered-dir-guard-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const otherRepo = path.join(root, "other");
        const bundlePath = path.join(root, "unreg-guard.bundle");

        yield* baseFs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);
        yield* git(root, ["clone", srcRepo, otherRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/unreg-dir-guard"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-unreg-dir-guard",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        // Probe 1 (Finding 2 exact probe): Pause add right after its final path check (inside
        // WorkspaceBundle.addWorktree before git spawns), independently create a directory + file
        // at worktreePath, then interrupt -> directory + file MUST survive untouched and ownership
        // MUST be cleared!
        const addPaused1 = yield* Deferred.make<void>();
        let pauseAdd1 = true;
        const pausedVcsLayer1 = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.addWorktree" && pauseAdd1) {
              pauseAdd1 = false;
              return Deferred.succeed(addPaused1, undefined).pipe(Effect.andThen(Effect.never));
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const pausedBundleLayer1 = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(pausedVcsLayer1),
        );

        let clearedCount1 = 0;
        let allocatedPath1 = "";
        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          const fiber = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-unreg-dir-guard",
              repoCwd: dstRepo,
              bundlePath,
              sourceBranch: exported.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedPath1 = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCount1 += 1;
                }),
            }),
          );
          yield* Deferred.await(addPaused1);

          // Independently create a non-worktree directory + user file at the allocated path.
          yield* baseFs.makeDirectory(allocatedPath1, { recursive: true });
          const userFilePath = path.join(allocatedPath1, "user-important.txt");
          yield* baseFs.writeFileString(userFilePath, "do not delete me\n");

          yield* Fiber.interrupt(fiber);

          expect(clearedCount1).toBe(1);
          expect(yield* baseFs.exists(allocatedPath1)).toBe(true);
          expect(yield* baseFs.readFileString(userFilePath)).toBe("do not delete me\n");
        }).pipe(Effect.provide(pausedBundleLayer1));

        // Probe 2 (Finding 1 in cleanupIncompleteAdd): Pause add right after its final path check,
        // independently register a Git worktree at allocatedWorktreePath on a DIFFERENT branch
        // with an uncommitted file, then interrupt -> worktree, uncommitted file, and branch MUST
        // ALL survive untouched while ownership is cleared!
        const addPaused2 = yield* Deferred.make<void>();
        let pauseAdd2 = true;
        const pausedVcsLayer2 = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.addWorktree" && pauseAdd2) {
              pauseAdd2 = false;
              return Deferred.succeed(addPaused2, undefined).pipe(Effect.andThen(Effect.never));
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const pausedBundleLayer2 = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(pausedVcsLayer2),
        );

        let clearedCount2 = 0;
        let allocatedPath2 = "";
        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          const fiber = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-unreg-dir-guard",
              repoCwd: dstRepo,
              bundlePath,
              sourceBranch: exported.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedPath2 = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCount2 += 1;
                }),
            }),
          );
          yield* Deferred.await(addPaused2);

          // Independently register a worktree at allocatedPath2 on a DIFFERENT branch.
          const otherBranch = "feat/independent-wt-branch";
          yield* git(dstRepo, ["worktree", "add", "-b", otherBranch, allocatedPath2, "HEAD"]);
          const dirtyFile = path.join(allocatedPath2, "wip.txt");
          yield* baseFs.writeFileString(dirtyFile, "uncommitted work\n");

          yield* Fiber.interrupt(fiber);

          expect(clearedCount2).toBe(1);
          expect(yield* baseFs.exists(allocatedPath2)).toBe(true);
          expect(yield* baseFs.readFileString(dirtyFile)).toBe("uncommitted work\n");
          expect((yield* git(dstRepo, ["branch", "--list", otherBranch])).trim()).not.toBe("");

          // Probe 3: removeWorktree with expectedBranch mismatch MUST refuse to force-remove
          // the worktree and leave its directory, file, and branch untouched!
          const dstRepoInfo = (yield* baseBundleService.resolveGitCommonDirIdentity(dstRepo))!;
          const otherBranchSha = (yield* git(dstRepo, [
            "rev-parse",
            `refs/heads/${otherBranch}`,
          ])).trim();
          const wrongBranchRemove = yield* Effect.result(
            baseBundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: dstRepoInfo.gitCommonDir,
              expectedGitCommonDirIdentity: dstRepoInfo.identity,
              worktreePath: allocatedPath2,
              expectedBranch: "feat/unreg-dir-guard",
              expectedHeadSha: otherBranchSha,
            }),
          );
          expect(Result.isFailure(wrongBranchRemove)).toBe(true);
          if (Result.isFailure(wrongBranchRemove)) {
            expect(wrongBranchRemove.failure.code).toBe("git_error");
          }
          expect(yield* baseFs.exists(allocatedPath2)).toBe(true);
          expect(yield* baseFs.readFileString(dirtyFile)).toBe("uncommitted work\n");
          expect((yield* git(dstRepo, ["branch", "--list", otherBranch])).trim()).not.toBe("");
        }).pipe(Effect.provide(pausedBundleLayer2));

        const dstRepoInfo = (yield* baseBundleService.resolveGitCommonDirIdentity(dstRepo))!;

        // Probe 4: removeWorktree on unregistered directories NEVER calls recursive fs.remove:
        // (a) Plain directory without `.git` -> refuses with git_error, leaves untouched.
        const plainDir = path.join(root, "plain-user-dir");
        yield* baseFs.makeDirectory(plainDir, { recursive: true });
        yield* baseFs.writeFileString(path.join(plainDir, "keep.txt"), "precious\n");
        const plainFail = yield* Effect.result(
          baseBundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: dstRepoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: dstRepoInfo.identity,
            worktreePath: plainDir,
          }),
        );
        expect(Result.isFailure(plainFail)).toBe(true);
        if (Result.isFailure(plainFail)) {
          expect(plainFail.failure.code).toBe("git_error");
        }
        expect(yield* baseFs.readFileString(path.join(plainDir, "keep.txt"))).toBe("precious\n");

        // (b) Directory with `.git` gitfile pointing to a DIFFERENT repo's worktrees dir -> refuses!
        const foreignDir = path.join(root, "foreign-wt-dir");
        yield* baseFs.makeDirectory(foreignDir, { recursive: true });
        yield* baseFs.writeFileString(
          path.join(foreignDir, ".git"),
          `gitdir: ${path.join(otherRepo, ".git", "worktrees", "foreign")}\n`,
        );
        yield* baseFs.writeFileString(path.join(foreignDir, "foreign.txt"), "other repo\n");
        const foreignFail = yield* Effect.result(
          baseBundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: dstRepoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: dstRepoInfo.identity,
            worktreePath: foreignDir,
          }),
        );
        expect(Result.isFailure(foreignFail)).toBe(true);
        if (Result.isFailure(foreignFail)) {
          expect(foreignFail.failure.code).toBe("git_error");
        }
        expect(yield* baseFs.readFileString(path.join(foreignDir, "foreign.txt"))).toBe(
          "other repo\n",
        );

        // (c) Even an unregistered directory with a bidirectional `<adminDir>/gitdir` backlink
        //     is ALWAYS refused with git_error (zero recursive fs.remove fallback!).
        const orphanDir = path.join(root, "orphan-wt-dir");
        const orphanAdminDir = path.join(dstRepo, ".git", "worktrees", "orphan-wt");
        yield* baseFs.makeDirectory(orphanDir, { recursive: true });
        yield* baseFs.writeFileString(path.join(orphanDir, ".git"), `gitdir: ${orphanAdminDir}\n`);
        yield* baseFs.writeFileString(path.join(orphanDir, "orphan.txt"), "stale\n");
        yield* baseFs.makeDirectory(orphanAdminDir, { recursive: true });
        yield* baseFs.writeFileString(
          path.join(orphanAdminDir, "gitdir"),
          `${path.join(orphanDir, ".git")}\n`,
        );

        const refusedOrphan = yield* Effect.result(
          baseBundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: dstRepoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: dstRepoInfo.identity,
            worktreePath: orphanDir,
          }),
        );
        expect(Result.isFailure(refusedOrphan)).toBe(true);
        if (Result.isFailure(refusedOrphan)) {
          expect(refusedOrphan.failure.code).toBe("git_error");
        }
        expect(yield* baseFs.exists(orphanDir)).toBe(true);
        expect(yield* baseFs.readFileString(path.join(orphanDir, "orphan.txt"))).toBe("stale\n");

        // (d) Stale registered worktree whose directory is already ENOENT on disk: cleanly prunes
        //     its Git admin registration while preserving refs/heads/<staleBranch>!
        const staleWtPath = path.join(root, "stale-enoent-wt");
        const staleBranch = "feat/stale-enoent-prune";
        yield* git(dstRepo, ["worktree", "add", "-b", staleBranch, staleWtPath, "HEAD"]);
        const staleBranchSha = (yield* git(dstRepo, [
          "rev-parse",
          `refs/heads/${staleBranch}`,
        ])).trim();
        NodeFS.rmSync(staleWtPath, { recursive: true, force: true });
        expect(
          yield* baseBundleService.findRegisteredWorktree(dstRepo, staleWtPath),
        ).not.toBeNull();

        yield* baseBundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: dstRepoInfo.gitCommonDir,
          expectedGitCommonDirIdentity: dstRepoInfo.identity,
          worktreePath: staleWtPath,
          expectedBranch: staleBranch,
          expectedHeadSha: staleBranchSha,
        });
        expect(yield* baseBundleService.findRegisteredWorktree(dstRepo, staleWtPath)).toBeNull();
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${staleBranch}`])).trim()).toBe(
          staleBranchSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "never calls recursive fs.remove on worktreePath after git worktree remove succeeds or fails, or on unregistered directories/symlinks",
    () =>
      Effect.gen(function* () {
        const baseFs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* baseFs.makeTempDirectoryScoped({
          prefix: "t3-wb-never-fs-rm-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "never-fs-rm.bundle");

        yield* baseFs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/never-fs-rm"]);
        yield* baseFs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-never-fs-rm",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-never-fs-rm",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });
        expect(yield* baseFs.exists(imported.worktreePath)).toBe(true);

        const fsRemoveTargets: Array<string> = [];
        let failNextGitRemove = true;
        const wrappedFsLayer = Layer.succeed(FileSystem.FileSystem, {
          ...baseFs,
          remove: (targetPath, removeOptions) =>
            Effect.sync(() => {
              fsRemoveTargets.push(targetPath);
            }).pipe(Effect.andThen(baseFs.remove(targetPath, removeOptions))),
        });
        const wrappedVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.removeWorktree") {
              if (failNextGitRemove) {
                failNextGitRemove = false;
                return Effect.succeed({
                  exitCode: 128 as VcsProcess.VcsProcessOutput["exitCode"],
                  stdout: "",
                  stderr: "fatal: simulated git worktree remove failure",
                  stdoutTruncated: false,
                  stderrTruncated: false,
                });
              }
              return baseVcsProcess.run(runInput).pipe(
                Effect.tap((output) =>
                  output.exitCode === 0
                    ? Effect.sync(() => {
                        // Simulate a new unrelated directory being created at worktreePath
                        // immediately after `git worktree remove --force` succeeds.
                        NodeFS.mkdirSync(imported.worktreePath, { recursive: true });
                        NodeFS.writeFileSync(
                          path.join(imported.worktreePath, "fresh-independent.txt"),
                          "recreated-after-remove\n",
                        );
                      })
                    : Effect.void,
                ),
              );
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const spyBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(Layer.merge(wrappedFsLayer, wrappedVcsLayer)),
        );

        // Case 1: git worktree remove fails while directory still exists -> fails with git_error,
        // NEVER invokes fs.remove, preserves BOTH worktreePath AND refs/heads/<branch>.
        const failRes = yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          return yield* Effect.result(
            svc.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
              expectedBranch: imported.branch,
              expectedHeadSha: imported.branchHeadSha,
            }),
          );
        }).pipe(Effect.provide(spyBundleLayer));
        expect(Result.isFailure(failRes)).toBe(true);
        if (Result.isFailure(failRes)) {
          expect(failRes.failure.code).toBe("git_error");
        }
        expect(fsRemoveTargets).toEqual([]);
        expect(yield* baseFs.exists(imported.worktreePath)).toBe(true);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${imported.branch}`])).trim()).toBe(
          imported.branchHeadSha,
        );

        // Case 2: Retry succeeds -> NEVER invokes fs.remove even if an unrelated dir appears
        // immediately at worktreePath, unregisters worktree cleanly, and preserves branch.
        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          yield* svc.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
          });
        }).pipe(Effect.provide(spyBundleLayer));

        expect(fsRemoveTargets).toEqual([]);
        expect(yield* baseFs.exists(imported.worktreePath)).toBe(true);
        expect(
          yield* baseFs.readFileString(path.join(imported.worktreePath, "fresh-independent.txt")),
        ).toBe("recreated-after-remove\n");
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${imported.branch}`])).trim()).toBe(
          imported.branchHeadSha,
        );

        // Case 3: Calling removeWorktree again on the now-unregistered directory refuses with
        // git_error and NEVER calls fs.remove!
        const unregRes = yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          return yield* Effect.result(
            svc.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
            }),
          );
        }).pipe(Effect.provide(spyBundleLayer));
        expect(Result.isFailure(unregRes)).toBe(true);
        if (Result.isFailure(unregRes)) {
          expect(unregRes.failure.code).toBe("git_error");
        }
        expect(fsRemoveTargets).toEqual([]);
        expect(
          yield* baseFs.readFileString(path.join(imported.worktreePath, "fresh-independent.txt")),
        ).toBe("recreated-after-remove\n");
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "enforces expectedHeadSha, expectedBranch, gitCommonDir, and GitCommonDirIdentity guards while never deleting refs/heads/*",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-cas-and-identity-",
        });
        const repoPath = path.join(root, "repo");
        const otherRepoPath = path.join(root, "other-repo");

        yield* fs.makeDirectory(repoPath, { recursive: true });
        yield* git(repoPath, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(repoPath, "file.txt"), "base\n");
        yield* git(repoPath, ["add", "-A"]);
        yield* git(repoPath, ["commit", "-m", "init"]);

        yield* git(root, ["clone", repoPath, otherRepoPath]);

        const repoInfo = (yield* bundleService.resolveGitCommonDirIdentity(repoPath))!;
        const otherRepoInfo = (yield* bundleService.resolveGitCommonDirIdentity(otherRepoPath))!;

        const casBranch = "feat/cas-delete-test";
        const casWt = path.join(root, "cas-wt");
        const originalSha = (yield* git(repoPath, ["rev-parse", "HEAD"])).trim();
        yield* git(repoPath, ["worktree", "add", "-b", casBranch, casWt, originalSha]);

        // Create a second commit on main so we have a distinct valid commit SHA.
        yield* fs.writeFileString(path.join(repoPath, "file.txt"), "v2\n");
        yield* git(repoPath, ["add", "-A"]);
        yield* git(repoPath, ["commit", "-m", "second"]);
        const secondSha = (yield* git(repoPath, ["rev-parse", "HEAD"])).trim();
        expect(secondSha).not.toBe(originalSha);

        // Guard 1: Empty expectedGitCommonDir fails closed without touching branch or worktree.
        const emptyCommonDir = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: "   ",
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: casWt,
            expectedBranch: casBranch,
            expectedHeadSha: originalSha,
          }),
        );
        expect(Result.isFailure(emptyCommonDir)).toBe(true);
        if (Result.isFailure(emptyCommonDir)) {
          expect(emptyCommonDir.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(casWt)).toBe(true);
        expect((yield* git(repoPath, ["rev-parse", `refs/heads/${casBranch}`])).trim()).toBe(
          originalSha,
        );

        // Guard 2: Mismatched expectedGitCommonDir fails closed without touching branch or worktree.
        const wrongCommonDir = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: otherRepoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: casWt,
            expectedBranch: casBranch,
            expectedHeadSha: originalSha,
          }),
        );
        expect(Result.isFailure(wrongCommonDir)).toBe(true);
        if (Result.isFailure(wrongCommonDir)) {
          expect(wrongCommonDir.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(casWt)).toBe(true);

        // Guard 3: Mismatched expectedGitCommonDirIdentity fails closed without touching branch or worktree.
        const wrongIdentity = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: repoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: otherRepoInfo.identity,
            worktreePath: casWt,
            expectedBranch: casBranch,
            expectedHeadSha: originalSha,
          }),
        );
        expect(Result.isFailure(wrongIdentity)).toBe(true);
        if (Result.isFailure(wrongIdentity)) {
          expect(wrongIdentity.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(casWt)).toBe(true);

        // Guard 4: Empty expectedHeadSha fails closed without touching worktree or branch.
        const emptySha = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: repoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: casWt,
            expectedBranch: casBranch,
            expectedHeadSha: "   ",
          }),
        );
        expect(Result.isFailure(emptySha)).toBe(true);
        if (Result.isFailure(emptySha)) {
          expect(emptySha.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(casWt)).toBe(true);

        // Guard 5: Worktree HEAD moved to a different commit SHA -> refuses with git_error without
        // touching the moved branch or worktree!
        yield* git(casWt, ["reset", "--hard", secondSha]);
        const movedTipRes = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: repoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: casWt,
            expectedBranch: casBranch,
            expectedHeadSha: originalSha,
          }),
        );
        expect(Result.isFailure(movedTipRes)).toBe(true);
        if (Result.isFailure(movedTipRes)) {
          expect(movedTipRes.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(casWt)).toBe(true);
        expect((yield* git(repoPath, ["rev-parse", `refs/heads/${casBranch}`])).trim()).toBe(
          secondSha,
        );

        // Guard 6: Matching expectedBranch & expectedHeadSha -> removes ONLY the worktree and
        // preserves refs/heads/<casBranch> even if another worktree also references it!
        const siblingWt = path.join(root, "sibling-checked-out-wt");
        yield* git(repoPath, ["worktree", "add", "--force", siblingWt, casBranch]);
        try {
          yield* bundleService.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: repoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: casWt,
            expectedBranch: casBranch,
            expectedHeadSha: secondSha,
          });
          expect(yield* fs.exists(casWt)).toBe(false);
          expect((yield* git(repoPath, ["rev-parse", `refs/heads/${casBranch}`])).trim()).toBe(
            secondSha,
          );
          expect((yield* git(siblingWt, ["symbolic-ref", "HEAD"])).trim()).toBe(
            `refs/heads/${casBranch}`,
          );
          expect((yield* git(siblingWt, ["status", "--porcelain"])).trim()).toBe("");
        } finally {
          yield* git(repoPath, ["worktree", "remove", "--force", siblingWt]).pipe(Effect.ignore);
        }

        // Guard 7: Already absent worktree -> succeeds idempotently and preserves branch!
        yield* bundleService.removeWorktree({
          repoCwd: repoPath,
          expectedGitCommonDir: repoInfo.gitCommonDir,
          expectedGitCommonDirIdentity: repoInfo.identity,
          worktreePath: casWt,
          expectedBranch: casBranch,
          expectedHeadSha: secondSha,
        });
        expect((yield* git(repoPath, ["rev-parse", `refs/heads/${casBranch}`])).trim()).toBe(
          secondSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "never deletes symbolic or direct branch refs and verifies worktree HEAD SHA before removal",
    () =>
      Effect.gen(function* () {
        const baseFs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* baseFs.makeTempDirectoryScoped({
          prefix: "t3-wb-symref-and-head-cas-",
        });
        const repoPath = path.join(root, "repo");
        yield* baseFs.makeDirectory(repoPath, { recursive: true });
        yield* git(repoPath, ["init", "-b", "main"]);
        yield* baseFs.writeFileString(path.join(repoPath, "file.txt"), "base\n");
        yield* git(repoPath, ["add", "-A"]);
        yield* git(repoPath, ["commit", "-m", "init"]);

        const repoInfo = (yield* bundleService.resolveGitCommonDirIdentity(repoPath))!;
        const baseSha = (yield* git(repoPath, ["rev-parse", "HEAD"])).trim();

        // 1. Symbolic branch ref pointing to refs/heads/other-branch: removeWorktree never
        //    dereferences or deletes EITHER refs/heads/other-branch OR refs/heads/<branch>!
        const targetBranch = "other-branch";
        const symrefBranch = "feat/symref-branch";
        yield* git(repoPath, ["branch", targetBranch, baseSha]);
        yield* git(repoPath, [
          "symbolic-ref",
          `refs/heads/${symrefBranch}`,
          `refs/heads/${targetBranch}`,
        ]);

        const symrefWt = path.join(root, "symref-wt");
        yield* git(repoPath, ["worktree", "add", "--detach", symrefWt, baseSha]);
        yield* git(symrefWt, ["symbolic-ref", "HEAD", `refs/heads/${symrefBranch}`]);
        yield* bundleService.removeWorktree({
          repoCwd: repoPath,
          expectedGitCommonDir: repoInfo.gitCommonDir,
          expectedGitCommonDirIdentity: repoInfo.identity,
          worktreePath: symrefWt,
          expectedHeadSha: baseSha,
        });
        expect(yield* baseFs.exists(symrefWt)).toBe(false);
        expect((yield* git(repoPath, ["rev-parse", `refs/heads/${targetBranch}`])).trim()).toBe(
          baseSha,
        );
        expect((yield* git(repoPath, ["symbolic-ref", `refs/heads/${symrefBranch}`])).trim()).toBe(
          `refs/heads/${targetBranch}`,
        );

        // 2. Registered worktree whose HEAD moved to a newer commit than expectedHeadSha:
        //    removeWorktree MUST refuse with git_error and preserve BOTH worktree and branch!
        const userCommitBranch = "feat/user-commit-in-wt";
        const userCommitWt = path.join(root, "user-commit-wt");
        yield* git(repoPath, ["worktree", "add", "-b", userCommitBranch, userCommitWt, baseSha]);
        yield* baseFs.writeFileString(path.join(userCommitWt, "user.txt"), "user commit\n");
        yield* git(userCommitWt, ["add", "user.txt"]);
        yield* git(userCommitWt, ["commit", "-m", "user work inside worktree"]);
        const userNewSha = (yield* git(userCommitWt, ["rev-parse", "HEAD"])).trim();
        expect(userNewSha).not.toBe(baseSha);

        const refusedWorktreeRes = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: repoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: userCommitWt,
            expectedBranch: userCommitBranch,
            expectedHeadSha: baseSha,
          }),
        );
        expect(Result.isFailure(refusedWorktreeRes)).toBe(true);
        if (Result.isFailure(refusedWorktreeRes)) {
          expect(refusedWorktreeRes.failure.code).toBe("git_error");
        }
        expect(yield* baseFs.exists(userCommitWt)).toBe(true);
        expect(yield* baseFs.readFileString(path.join(userCommitWt, "user.txt"))).toBe(
          "user commit\n",
        );
        expect((yield* git(repoPath, ["rev-parse", `refs/heads/${userCommitBranch}`])).trim()).toBe(
          userNewSha,
        );

        // 3. Matching expectedHeadSha removes ONLY userCommitWt, never calls update-ref / branch -D,
        //    and preserves refs/heads/<userCommitBranch>!
        const observedMutatingRefCalls: Array<ReadonlyArray<string>> = [];
        const spyVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.args.includes("update-ref") || runInput.args.includes("-D")) {
              observedMutatingRefCalls.push(runInput.args);
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const spyBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(Layer.provide(spyVcsLayer));

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          yield* svc.removeWorktree({
            repoCwd: repoPath,
            expectedGitCommonDir: repoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: userCommitWt,
            expectedBranch: userCommitBranch,
            expectedHeadSha: userNewSha,
          });
        }).pipe(Effect.provide(spyBundleLayer));
        expect(yield* baseFs.exists(userCommitWt)).toBe(false);
        expect(observedMutatingRefCalls).toEqual([]);
        expect((yield* git(repoPath, ["rev-parse", `refs/heads/${userCommitBranch}`])).trim()).toBe(
          userNewSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "never reuses symbolic branch refs (pointing to checked-out branch or dangling) during destination branch allocation",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-symref-branch-alloc-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bundlePath = path.join(root, "alias.bundle");

        // Destination main worktree is checked out on `other`, with symbolic ref `alias -> other`.
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "other"]);
        yield* fs.writeFileString(path.join(dstRepo, "shared.txt"), "base\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "base commit"]);
        const baseSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();
        yield* git(dstRepo, ["symbolic-ref", "refs/heads/alias", "refs/heads/other"]);

        // Export a bundle from a repo at the same commit SHA on branch `alias`.
        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", "alias", baseSha]);
        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-symref-alloc-1",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        expect(exported.branch).toBe("alias");
        expect(exported.headSha).toBe(baseSha);

        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-symref-alloc-1",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: "alias",
          targetLabel: "boat",
        });

        // Must allocate a distinct non-symbolic branch — never `alias` and never `other`.
        expect(imported.branch).not.toBe("alias");
        expect(imported.branch).not.toBe("other");
        expect(imported.branch).toBe("alias-boat");
        expect(imported.createdBranch).toBe(true);
        expect(imported.branchRenamedFrom).toBe("alias");

        // Symbolic ref `alias -> other` and main worktree checkout `other` remain intact.
        expect((yield* git(dstRepo, ["symbolic-ref", "refs/heads/alias"])).trim()).toBe(
          "refs/heads/other",
        );
        expect((yield* git(dstRepo, ["symbolic-ref", "--short", "HEAD"])).trim()).toBe("other");
        expect(
          (yield* git(imported.worktreePath, ["symbolic-ref", "--short", "HEAD"])).trim(),
        ).toBe(imported.branch);

        // Committing in the imported worktree must NOT advance `other`.
        yield* fs.writeFileString(path.join(imported.worktreePath, "imported.txt"), "new work\n");
        yield* git(imported.worktreePath, ["add", "imported.txt"]);
        yield* git(imported.worktreePath, ["commit", "-m", "commit in imported worktree"]);
        const importedCommitSha = (yield* git(imported.worktreePath, ["rev-parse", "HEAD"])).trim();
        expect(importedCommitSha).not.toBe(baseSha);
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/other"])).trim()).toBe(baseSha);

        // Cleanup removes the imported worktree cleanly while preserving the branch ref (leaving `other` and `alias` untouched).
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: importedCommitSha,
        });
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${imported.branch}`])).trim()).toBe(
          importedCommitSha,
        );
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/other"])).trim()).toBe(baseSha);
        expect((yield* git(dstRepo, ["symbolic-ref", "refs/heads/alias"])).trim()).toBe(
          "refs/heads/other",
        );

        // Also verify a dangling symbolic ref (omitted by git for-each-ref) is never dereferenced.
        yield* git(dstRepo, [
          "symbolic-ref",
          "refs/heads/dangling-alias",
          "refs/heads/dangling-target",
        ]);
        const danglingBundlePath = path.join(root, "dangling.bundle");
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-symref-dangling-1",
          cwd: srcRepo,
          outputPath: danglingBundlePath,
        });
        const danglingImported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-symref-dangling-1",
          repoCwd: dstRepo,
          bundlePath: danglingBundlePath,
          sourceBranch: "dangling-alias",
          targetLabel: "boat",
        });
        expect(danglingImported.branch).toBe("dangling-alias-boat");
        expect(danglingImported.createdBranch).toBe(true);
        expect(danglingImported.branchRenamedFrom).toBe("dangling-alias");
        expect((yield* git(dstRepo, ["branch", "--list", "dangling-target"])).trim()).toBe("");
        expect((yield* git(dstRepo, ["symbolic-ref", "refs/heads/dangling-alias"])).trim()).toBe(
          "refs/heads/dangling-target",
        );

        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: danglingImported.gitCommonDir,
          expectedGitCommonDirIdentity: danglingImported.gitCommonDirIdentity,
          worktreePath: danglingImported.worktreePath,
          expectedBranch: danglingImported.branch,
          expectedHeadSha: danglingImported.branchHeadSha,
        });
        expect(yield* fs.exists(danglingImported.worktreePath)).toBe(false);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "refuses to delete or reuse a branch held by an active rebase or bisect in another worktree",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-rebase-bisect-guard-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const rebaseWt = path.join(root, "rebase-wt");
        const bisectWt = path.join(root, "bisect-wt");
        const bundlePath = path.join(root, "transfer.bundle");

        // Initialize destination repo with a base commit on `main`.
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "base\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "base commit"]);
        const baseSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        // Create source repo from destination, make a conflicting commit on `feat/rebase-target`.
        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", "feat/rebase-target"]);
        yield* fs.writeFileString(path.join(srcRepo, "conflict.txt"), "feature change\n");
        yield* git(srcRepo, ["add", "conflict.txt"]);
        yield* git(srcRepo, ["commit", "-m", "feature commit"]);
        const featureSha = (yield* git(srcRepo, ["rev-parse", "HEAD"])).trim();

        // Advance `main` in dstRepo with a conflicting edit so rebasing `feat/rebase-target` onto `main` pauses on conflict.
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "main change\n");
        yield* git(dstRepo, ["add", "conflict.txt"]);
        yield* git(dstRepo, ["commit", "-m", "main conflicting commit"]);

        // Export and import `feat/rebase-target` into dstRepo to create the transfer branch + worktree.
        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-rebase-probe-1",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-rebase-probe-1",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });
        expect(imported.branch).toBe("feat/rebase-target");
        expect(imported.branchHeadSha).toBe(featureSha);

        // Remove the imported worktree while leaving the branch `feat/rebase-target` at `featureSha`.
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
        });
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/feat/rebase-target"])).trim()).toBe(
          featureSha,
        );

        // Check out `feat/rebase-target` in another worktree and start a rebase onto `main` that pauses on conflict.
        yield* git(dstRepo, ["worktree", "add", rebaseWt, "feat/rebase-target"]);
        const vcsProcess = yield* VcsProcess.VcsProcess;
        const rebaseStart = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.startConflictingRebase",
          command: "git",
          args: ["rebase", "main"],
          cwd: rebaseWt,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(rebaseStart.exitCode).not.toBe(0);

        // Confirm `git worktree list --porcelain` reports detached HEAD (no `branch` line) for `rebaseWt`.
        const porcelain = yield* git(dstRepo, ["worktree", "list", "--porcelain"]);
        const rebaseWtBlock = porcelain
          .split("\n\n")
          .find((block) => block.includes(path.basename(rebaseWt)));
        expect(rebaseWtBlock).toBeDefined();
        expect(rebaseWtBlock).toContain("detached");
        expect(rebaseWtBlock).not.toContain("branch refs/heads/feat/rebase-target");

        // 1. removeWorktree on the active-rebase worktree MUST refuse with `git_error`, preserving worktree and ref.
        const removeDuringRebase = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: rebaseWt,
          }),
        );
        expect(Result.isFailure(removeDuringRebase)).toBe(true);
        if (Result.isFailure(removeDuringRebase)) {
          expect(removeDuringRebase.failure.code).toBe("git_error");
        }
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/feat/rebase-target"])).trim()).toBe(
          featureSha,
        );

        // 2. importWorkspaceBundle (allocateDestinationBranch) MUST refuse to reuse `feat/rebase-target`
        //    while it is paused in an active rebase, allocating a distinct branch instead!
        const bundlePath2 = path.join(root, "transfer-2.bundle");
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-rebase-probe-2",
          cwd: srcRepo,
          outputPath: bundlePath2,
        });
        const importDuringRebase = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-rebase-probe-2",
          repoCwd: dstRepo,
          bundlePath: bundlePath2,
          sourceBranch: "feat/rebase-target",
          targetLabel: "boat",
        });
        expect(importDuringRebase.branch).not.toBe("feat/rebase-target");
        expect(importDuringRebase.branch).toBe("feat/rebase-target-boat");
        expect(importDuringRebase.createdBranch).toBe(true);
        expect(importDuringRebase.branchRenamedFrom).toBe("feat/rebase-target");

        // Clean up the second imported worktree (branch is preserved).
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: importDuringRebase.gitCommonDir,
          expectedGitCommonDirIdentity: importDuringRebase.gitCommonDirIdentity,
          worktreePath: importDuringRebase.worktreePath,
          expectedBranch: importDuringRebase.branch,
          expectedHeadSha: importDuringRebase.branchHeadSha,
        });

        // 3. Resolving the conflict and running `git rebase --continue` MUST succeed and update `feat/rebase-target`!
        yield* fs.writeFileString(path.join(rebaseWt, "conflict.txt"), "resolved change\n");
        yield* git(rebaseWt, ["add", "conflict.txt"]);
        yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.continueRebase",
          command: "git",
          args: ["rebase", "--continue"],
          cwd: rebaseWt,
          env: { ...GIT_TEST_ENV, GIT_EDITOR: "true" },
          timeoutMs: 15_000,
        });
        expect((yield* git(rebaseWt, ["symbolic-ref", "--short", "HEAD"])).trim()).toBe(
          "feat/rebase-target",
        );
        const rebasedSha = (yield* git(dstRepo, [
          "rev-parse",
          "refs/heads/feat/rebase-target",
        ])).trim();
        expect(rebasedSha).not.toBe(featureSha);

        // Clean up rebaseWt before testing active bisect guard.
        yield* git(dstRepo, ["worktree", "remove", "--force", rebaseWt]);

        // 4. Active bisect in another worktree (`BISECT_START`) MUST prevent worktree removal and reuse.
        yield* git(dstRepo, ["worktree", "add", bisectWt, "feat/rebase-target"]);
        yield* git(bisectWt, ["bisect", "start", "HEAD", baseSha]);
        try {
          const removeDuringBisect = yield* Effect.result(
            bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: bisectWt,
            }),
          );
          expect(Result.isFailure(removeDuringBisect)).toBe(true);
          if (Result.isFailure(removeDuringBisect)) {
            expect(removeDuringBisect.failure.code).toBe("git_error");
          }
          expect((yield* git(dstRepo, ["rev-parse", "refs/heads/feat/rebase-target"])).trim()).toBe(
            rebasedSha,
          );
        } finally {
          yield* git(bisectWt, ["bisect", "reset"]).pipe(Effect.ignore);
          yield* git(dstRepo, ["worktree", "remove", "--force", bisectWt]).pipe(Effect.ignore);
        }
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "fails with git_error and never attaches or creates target when destination branch becomes a symbolic ref during onWorktreeAllocated or git worktree add",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-symref-race-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bundleExisting = path.join(root, "existing.bundle");
        const bundleDangling = path.join(root, "dangling.bundle");
        const bundlePostAdd = path.join(root, "post-add.bundle");

        // Destination main worktree is checked out on `other`.
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "other"]);
        yield* fs.writeFileString(path.join(dstRepo, "shared.txt"), "base\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "base commit"]);
        const baseSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        // Create an eligible direct branch `eligible-branch` at `baseSha` in dstRepo.
        yield* git(dstRepo, ["branch", "eligible-branch", baseSha]);

        // Export bundle from srcRepo on `eligible-branch` at `baseSha`.
        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", "eligible-branch", baseSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-symref-race-existing",
          cwd: srcRepo,
          outputPath: bundleExisting,
        });

        // Case 1: Mutate `eligible-branch` into a symbolic ref pointing to checked-out `other`
        // inside `onWorktreeAllocated`.
        const clearedExisting: Array<string> = [];
        let allocatedPathExisting: string | null = null;
        const existingRaceResult = yield* Effect.result(
          bundleService.importWorkspaceBundle({
            transferId: "xfer-symref-race-existing",
            repoCwd: dstRepo,
            bundlePath: bundleExisting,
            sourceBranch: "eligible-branch",
            targetLabel: "boat",
            onWorktreeAllocated: (allocation) =>
              Effect.gen(function* () {
                allocatedPathExisting = allocation.worktreePath;
                expect(allocation.branch).toBe("eligible-branch");
                yield* baseVcsProcess
                  .run({
                    operation: "WorkspaceBundle.test.mutateExistingToSymref",
                    command: "git",
                    args: ["symbolic-ref", "refs/heads/eligible-branch", "refs/heads/other"],
                    cwd: dstRepo,
                    env: GIT_TEST_ENV,
                    timeoutMs: 15_000,
                  })
                  .pipe(Effect.asVoid, Effect.orDie);
              }),
            onWorktreeAllocationCleared: (allocation) =>
              Effect.sync(() => {
                clearedExisting.push(allocation.worktreePath);
              }),
          }),
        );
        expect(Result.isFailure(existingRaceResult)).toBe(true);
        if (Result.isFailure(existingRaceResult)) {
          expect(existingRaceResult.failure.code).toBe("git_error");
        }
        expect(allocatedPathExisting).not.toBeNull();
        expect(clearedExisting).toEqual([allocatedPathExisting]);
        expect(yield* fs.exists(allocatedPathExisting!)).toBe(false);
        expect(
          (yield* git(dstRepo, ["worktree", "list", "--porcelain"])).split("worktree ").length - 1,
        ).toBe(1);
        expect((yield* git(dstRepo, ["symbolic-ref", "refs/heads/eligible-branch"])).trim()).toBe(
          "refs/heads/other",
        );
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/other"])).trim()).toBe(baseSha);

        // Case 2: Create a dangling symbolic ref for a new destination branch inside `onWorktreeAllocated`.
        yield* git(srcRepo, ["checkout", "-b", "dangling-race", baseSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-symref-race-dangling",
          cwd: srcRepo,
          outputPath: bundleDangling,
        });
        const clearedDangling: Array<string> = [];
        let allocatedPathDangling: string | null = null;
        const danglingRaceResult = yield* Effect.result(
          bundleService.importWorkspaceBundle({
            transferId: "xfer-symref-race-dangling",
            repoCwd: dstRepo,
            bundlePath: bundleDangling,
            sourceBranch: "dangling-race",
            targetLabel: "boat",
            onWorktreeAllocated: (allocation) =>
              Effect.gen(function* () {
                allocatedPathDangling = allocation.worktreePath;
                expect(allocation.branch).toBe("dangling-race");
                yield* baseVcsProcess
                  .run({
                    operation: "WorkspaceBundle.test.mutateDanglingToSymref",
                    command: "git",
                    args: [
                      "symbolic-ref",
                      "refs/heads/dangling-race",
                      "refs/heads/dangling-target",
                    ],
                    cwd: dstRepo,
                    env: GIT_TEST_ENV,
                    timeoutMs: 15_000,
                  })
                  .pipe(Effect.asVoid, Effect.orDie);
              }),
            onWorktreeAllocationCleared: (allocation) =>
              Effect.sync(() => {
                clearedDangling.push(allocation.worktreePath);
              }),
          }),
        );
        expect(Result.isFailure(danglingRaceResult)).toBe(true);
        if (Result.isFailure(danglingRaceResult)) {
          expect(danglingRaceResult.failure.code).toBe("git_error");
        }
        expect(allocatedPathDangling).not.toBeNull();
        expect(clearedDangling).toEqual([allocatedPathDangling]);
        expect(yield* fs.exists(allocatedPathDangling!)).toBe(false);
        expect((yield* git(dstRepo, ["branch", "--list", "dangling-target"])).trim()).toBe("");
        expect(
          (yield* git(dstRepo, ["worktree", "list", "--porcelain"])).split("worktree ").length - 1,
        ).toBe(1);

        // Case 3: Simulate TOCTOU symref mutation right before `git worktree add` targeting
        // `foreign-target`; verify post-add verification removes only the new worktree, leaves
        // `foreign-target` intact, clears ownership, and fails with `git_error`.
        yield* git(dstRepo, ["branch", "foreign-target", baseSha]);
        yield* git(dstRepo, ["branch", "post-add-race", baseSha]);
        yield* git(srcRepo, ["checkout", "-b", "post-add-race", baseSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-symref-race-post-add",
          cwd: srcRepo,
          outputPath: bundlePostAdd,
        });

        let mutatedBeforeAdd = false;
        const spyVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            Effect.gen(function* () {
              if (runInput.operation === "WorkspaceBundle.addWorktree" && !mutatedBeforeAdd) {
                mutatedBeforeAdd = true;
                yield* baseVcsProcess.run({
                  operation: "WorkspaceBundle.test.mutateToSymrefBeforeAdd",
                  command: "git",
                  args: ["symbolic-ref", "refs/heads/post-add-race", "refs/heads/foreign-target"],
                  cwd: dstRepo,
                  env: GIT_TEST_ENV,
                  timeoutMs: 15_000,
                });
              }
              return yield* baseVcsProcess.run(runInput);
            }),
        });
        const spyBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(Layer.provide(spyVcsLayer));

        const clearedPostAdd: Array<string> = [];
        let allocatedPathPostAdd: string | null = null;
        const postAddRaceResult = yield* Effect.result(
          Effect.gen(function* () {
            const svc = yield* WorkspaceBundle.WorkspaceBundle;
            return yield* svc.importWorkspaceBundle({
              transferId: "xfer-symref-race-post-add",
              repoCwd: dstRepo,
              bundlePath: bundlePostAdd,
              sourceBranch: "post-add-race",
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedPathPostAdd = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: (allocation) =>
                Effect.sync(() => {
                  clearedPostAdd.push(allocation.worktreePath);
                }),
            });
          }).pipe(Effect.provide(spyBundleLayer)),
        );
        expect(mutatedBeforeAdd).toBe(true);
        expect(Result.isFailure(postAddRaceResult)).toBe(true);
        if (Result.isFailure(postAddRaceResult)) {
          expect(postAddRaceResult.failure.code).toBe("git_error");
        }
        expect(allocatedPathPostAdd).not.toBeNull();
        expect(clearedPostAdd).toEqual([allocatedPathPostAdd]);
        expect(yield* fs.exists(allocatedPathPostAdd!)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/foreign-target"])).trim()).toBe(
          baseSha,
        );
        expect(
          (yield* git(dstRepo, ["worktree", "list", "--porcelain"])).split("worktree ").length - 1,
        ).toBe(1);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "refuses removeWorktree when the imported worktree has an active --no-checkout bisect (keeping worktree, BISECT_START, and branch intact)",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-bisect-no-checkout-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bundlePath = path.join(root, "transfer.bundle");

        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "v1\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "v1"]);

        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", "feat/bisect-no-checkout"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "v2\n");
        yield* git(srcRepo, ["add", "file.txt"]);
        yield* git(srcRepo, ["commit", "-m", "v2"]);

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-bisect-no-checkout-1",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-bisect-no-checkout-1",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        const wtGitDir = (yield* git(imported.worktreePath, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const bisectStartPath = path.join(wtGitDir, "BISECT_START");

        // Start a --no-checkout bisect inside the imported worktree: HEAD remains attached
        // to the transfer branch at the exact expected commit SHA!
        yield* git(imported.worktreePath, ["bisect", "start", "--no-checkout"]);
        try {
          expect(
            (yield* git(imported.worktreePath, ["symbolic-ref", "--short", "HEAD"])).trim(),
          ).toBe(imported.branch);
          expect((yield* git(imported.worktreePath, ["rev-parse", "HEAD"])).trim()).toBe(
            imported.branchHeadSha,
          );
          expect(yield* fs.exists(bisectStartPath)).toBe(true);

          const removeResult = yield* Effect.result(
            bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
              expectedBranch: imported.branch,
              expectedHeadSha: imported.branchHeadSha,
            }),
          );
          expect(Result.isFailure(removeResult)).toBe(true);
          if (Result.isFailure(removeResult)) {
            expect(removeResult.failure.code).toBe("git_error");
            expect(removeResult.failure.message.toLowerCase()).toContain("active git operation");
          }

          // Worktree, BISECT_START, and branch must all remain untouched!
          expect(yield* fs.exists(imported.worktreePath)).toBe(true);
          expect(yield* fs.exists(bisectStartPath)).toBe(true);
          expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${imported.branch}`])).trim()).toBe(
            imported.branchHeadSha,
          );
        } finally {
          yield* git(imported.worktreePath, ["bisect", "reset"]).pipe(Effect.ignore);
        }

        // Once bisect is reset, normal cleanup removes the worktree cleanly while preserving branch.
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
        });
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${imported.branch}`])).trim()).toBe(
          imported.branchHeadSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "protects secondary stacked branches held by git rebase --update-refs (both in update-refs/done and queued in git-rebase-todo) from reuse and deletion",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-rebase-update-refs-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const rebaseWt = path.join(root, "rebase-wt");
        const stackedBundle = path.join(root, "stacked.bundle");
        const lateStackedBundle = path.join(root, "late-stacked.bundle");

        // Build stacked history in dstRepo:
        // main (c1 -> m2 conflicting with base1 on base.txt AND top1 on top.txt)
        // base (c1 -> base1) -> stacked (base1 -> stacked1) -> top (stacked1 -> top1)
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "base.txt"), "v1\n");
        yield* fs.writeFileString(path.join(dstRepo, "top.txt"), "v1\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "c1"]);

        yield* git(dstRepo, ["checkout", "-b", "base"]);
        yield* fs.writeFileString(path.join(dstRepo, "base.txt"), "base change\n");
        yield* git(dstRepo, ["add", "base.txt"]);
        yield* git(dstRepo, ["commit", "-m", "base1"]);

        yield* git(dstRepo, ["checkout", "-b", "stacked"]);
        yield* fs.writeFileString(path.join(dstRepo, "stacked.txt"), "stacked change\n");
        yield* git(dstRepo, ["add", "stacked.txt"]);
        yield* git(dstRepo, ["commit", "-m", "stacked1"]);
        const stackedSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(dstRepo, ["checkout", "-b", "top"]);
        yield* fs.writeFileString(path.join(dstRepo, "top.txt"), "top change\n");
        yield* git(dstRepo, ["add", "top.txt"]);
        yield* git(dstRepo, ["commit", "-m", "top1"]);

        // Advance main with edits conflicting with BOTH `base1` and `top1`.
        yield* git(dstRepo, ["checkout", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "base.txt"), "main base change\n");
        yield* fs.writeFileString(path.join(dstRepo, "top.txt"), "main top change\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "main conflicting"]);

        const repoInfo = yield* bundleService.resolveGitCommonDirIdentity(dstRepo);
        expect(repoInfo).not.toBeNull();

        // Export bundles from srcRepo at `stackedSha` on `stacked` and `queued-only`.
        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", "stacked", stackedSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-update-refs-1",
          cwd: srcRepo,
          outputPath: stackedBundle,
        });
        yield* git(srcRepo, ["checkout", "-b", "queued-only", stackedSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-update-refs-queued",
          cwd: srcRepo,
          outputPath: lateStackedBundle,
        });

        // Start `git rebase --update-refs main` on `top` in another worktree; it pauses at `base1`.
        yield* git(dstRepo, ["worktree", "add", rebaseWt, "top"]);
        const rebaseWtGitDir = (yield* git(rebaseWt, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const rebaseStart = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.startUpdateRefsRebase",
          command: "git",
          args: ["rebase", "--update-refs", "main"],
          cwd: rebaseWt,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(rebaseStart.exitCode).not.toBe(0);

        try {
          // Phase A: Paused at `base1` — `update-ref refs/heads/stacked` is still queued in
          // `rebase-merge/git-rebase-todo` (and present in `rebase-merge/update-refs`).
          // Also append `update-ref refs/heads/queued-only` to `git-rebase-todo` only (NOT in
          // `update-refs`) to verify todo-only parsing protects queued branches independently.
          const todoPath = path.join(rebaseWtGitDir, "rebase-merge", "git-rebase-todo");
          const updateRefsPath = path.join(rebaseWtGitDir, "rebase-merge", "update-refs");
          // Create `queued-only` at `stackedSha` AFTER rebase started so it is NOT in
          // `rebase-merge/update-refs`, and queue it only in `rebase-merge/git-rebase-todo`.
          yield* git(dstRepo, ["branch", "queued-only", stackedSha]);
          const todoBefore = yield* fs.readFileString(todoPath);
          expect(todoBefore).toContain("update-ref refs/heads/stacked");
          expect(yield* fs.readFileString(updateRefsPath)).toContain("refs/heads/stacked");
          expect(yield* fs.readFileString(updateRefsPath)).not.toContain("refs/heads/queued-only");
          yield* fs.writeFileString(
            todoPath,
            `${todoBefore.trimEnd()}\nupdate-ref refs/heads/queued-only\n`,
          );

          // Neither `stacked` nor `queued-only` may be reused or deleted!
          for (const [branchName, bundleFile, xferId] of [
            ["stacked", stackedBundle, "xfer-update-refs-1"],
            ["queued-only", lateStackedBundle, "xfer-update-refs-queued"],
          ] as const) {
            const importResult = yield* bundleService.importWorkspaceBundle({
              transferId: xferId,
              repoCwd: dstRepo,
              bundlePath: bundleFile,
              sourceBranch: branchName,
              targetLabel: "boat",
            });
            expect(importResult.branch).not.toBe(branchName);
            expect(importResult.branch).toBe(`${branchName}-boat`);
            expect(importResult.createdBranch).toBe(true);
            expect(importResult.branchRenamedFrom).toBe(branchName);
            yield* bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: importResult.gitCommonDir,
              expectedGitCommonDirIdentity: importResult.gitCommonDirIdentity,
              worktreePath: importResult.worktreePath,
              expectedBranch: importResult.branch,
              expectedHeadSha: importResult.branchHeadSha,
            });
            expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
              stackedSha,
            );
          }

          // Phase B: Resolve `base1` conflict and continue so Git applies `stacked1` and runs
          // `update-ref refs/heads/stacked`, then pauses on `top1` conflict. Now `stacked` is
          // NO LONGER in `git-rebase-todo`, only in `rebase-merge/update-refs` and `done`!
          yield* fs.writeFileString(path.join(rebaseWt, "base.txt"), "resolved base\n");
          yield* git(rebaseWt, ["add", "base.txt"]);
          const continueToTop = yield* vcsProcess.run({
            operation: "WorkspaceBundle.test.continueToTopConflict",
            command: "git",
            args: ["rebase", "--continue"],
            cwd: rebaseWt,
            env: { ...GIT_TEST_ENV, GIT_EDITOR: "true" },
            allowNonZeroExit: true,
            timeoutMs: 15_000,
          });
          expect(continueToTop.exitCode).not.toBe(0);

          const todoAtTop = yield* fs.readFileString(todoPath);
          const doneAtTop = yield* fs.readFileString(
            path.join(rebaseWtGitDir, "rebase-merge", "done"),
          );
          expect(todoAtTop).not.toContain("update-ref refs/heads/stacked");
          expect(doneAtTop).toContain("update-ref refs/heads/stacked");
          expect(yield* fs.readFileString(updateRefsPath)).toContain("refs/heads/stacked");

          const importPhaseB = yield* bundleService.importWorkspaceBundle({
            transferId: "xfer-update-refs-1",
            repoCwd: dstRepo,
            bundlePath: stackedBundle,
            sourceBranch: "stacked",
            targetLabel: "boat",
          });
          expect(importPhaseB.branch).not.toBe("stacked");
          expect(importPhaseB.branch).toMatch(/^stacked-/);
          expect(importPhaseB.createdBranch).toBe(true);
          expect(importPhaseB.branchRenamedFrom).toBe("stacked");
          yield* bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: importPhaseB.gitCommonDir,
            expectedGitCommonDirIdentity: importPhaseB.gitCommonDirIdentity,
            worktreePath: importPhaseB.worktreePath,
            expectedBranch: importPhaseB.branch,
            expectedHeadSha: importPhaseB.branchHeadSha,
          });
          expect((yield* git(dstRepo, ["rev-parse", "refs/heads/stacked"])).trim()).toBe(
            stackedSha,
          );

          // Resolve `top1` conflict and verify `git rebase --continue` succeeds cleanly and
          // updates `stacked` (and `queued-only`).
          yield* fs.writeFileString(path.join(rebaseWt, "top.txt"), "resolved top\n");
          yield* git(rebaseWt, ["add", "top.txt"]);
          yield* vcsProcess.run({
            operation: "WorkspaceBundle.test.finishUpdateRefsRebase",
            command: "git",
            args: ["rebase", "--continue"],
            cwd: rebaseWt,
            env: { ...GIT_TEST_ENV, GIT_EDITOR: "true" },
            timeoutMs: 15_000,
          });
          expect((yield* git(rebaseWt, ["symbolic-ref", "--short", "HEAD"])).trim()).toBe("top");
          const updatedStackedSha = (yield* git(dstRepo, [
            "rev-parse",
            "refs/heads/stacked",
          ])).trim();
          expect(updatedStackedSha).not.toBe(stackedSha);
        } finally {
          yield* git(rebaseWt, ["rebase", "--abort"]).pipe(Effect.ignore);
          yield* git(dstRepo, ["worktree", "remove", "--force", rebaseWt]).pipe(Effect.ignore);
        }
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "preserves literal refs/heads/ prefix in BISECT_START so a branch literally named refs/heads/bisect-topic is neither deleted nor reused during bisect",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-bisect-literal-prefix-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bisectWt = path.join(root, "bisect-wt");
        const bundlePath = path.join(root, "bisect-topic.bundle");
        const literalBranch = "refs/heads/bisect-topic";

        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "c1\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "c1"]);
        const baseSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "c2\n");
        yield* git(dstRepo, ["add", "file.txt"]);
        yield* git(dstRepo, ["commit", "-m", "c2"]);
        const tipSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        // Create branch whose literal short name is `refs/heads/bisect-topic`
        // (full ref `refs/heads/refs/heads/bisect-topic`).
        yield* git(dstRepo, ["branch", literalBranch, tipSha]);

        const repoInfo = yield* bundleService.resolveGitCommonDirIdentity(dstRepo);
        expect(repoInfo).not.toBeNull();

        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", literalBranch, tipSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-bisect-literal-prefix",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        // Start a bisect on `refs/heads/bisect-topic` in another worktree (which detaches HEAD
        // and records `refs/heads/bisect-topic` verbatim in BISECT_START).
        yield* git(dstRepo, ["worktree", "add", bisectWt, literalBranch]);
        yield* git(bisectWt, ["bisect", "start", "HEAD", baseSha]);
        try {
          const wtGitDir = (yield* git(bisectWt, [
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
          ])).trim();
          expect((yield* fs.readFileString(path.join(wtGitDir, "BISECT_START"))).trim()).toBe(
            literalBranch,
          );

          // 1. removeWorktree MUST refuse removing `bisectWt` during active bisect.
          const removeResult = yield* Effect.result(
            bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: repoInfo!.gitCommonDir,
              expectedGitCommonDirIdentity: repoInfo!.identity,
              worktreePath: bisectWt,
            }),
          );
          expect(Result.isFailure(removeResult)).toBe(true);
          if (Result.isFailure(removeResult)) {
            expect(removeResult.failure.code).toBe("git_error");
          }
          expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${literalBranch}`])).trim()).toBe(
            tipSha,
          );

          // 2. importWorkspaceBundle MUST refuse reusing `refs/heads/bisect-topic` and allocate
          //    a distinct branch instead.
          const imported = yield* bundleService.importWorkspaceBundle({
            transferId: "xfer-bisect-literal-prefix",
            repoCwd: dstRepo,
            bundlePath,
            sourceBranch: literalBranch,
            targetLabel: "boat",
          });
          expect(imported.branch).not.toBe(literalBranch);
          expect(imported.branch).toBe(`${literalBranch}-boat`);
          expect(imported.createdBranch).toBe(true);
          expect(imported.branchRenamedFrom).toBe(literalBranch);

          yield* bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
          });
        } finally {
          yield* git(bisectWt, ["bisect", "reset"]).pipe(Effect.ignore);
          yield* git(dstRepo, ["worktree", "remove", "--force", bisectWt]).pipe(Effect.ignore);
        }
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "fails with git_error, removes only the newly added worktree, preserves the moved branch, and clears ownership when an eligible existing branch moves during onWorktreeAllocated",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-moved-branch-race-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bundlePath = path.join(root, "transfer.bundle");

        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "v1\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "c1"]);
        const baseSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "v2\n");
        yield* git(dstRepo, ["add", "file.txt"]);
        yield* git(dstRepo, ["commit", "-m", "c2"]);
        const movedSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        // Create eligible idle branch at baseSha matching the bundle HEAD.
        yield* git(dstRepo, ["branch", "eligible-moved", baseSha]);

        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", "eligible-moved", baseSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-moved-branch-race",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        let allocatedPath: string | null = null;
        const clearedPaths: Array<string> = [];
        const importResult = yield* Effect.result(
          bundleService.importWorkspaceBundle({
            transferId: "xfer-moved-branch-race",
            repoCwd: dstRepo,
            bundlePath,
            sourceBranch: "eligible-moved",
            targetLabel: "boat",
            onWorktreeAllocated: (allocation) =>
              Effect.gen(function* () {
                allocatedPath = allocation.worktreePath;
                expect(allocation.branch).toBe("eligible-moved");
                expect(allocation.createdBranch).toBe(false);
                // Move eligible-moved to movedSha right before git worktree add runs.
                yield* vcsProcess
                  .run({
                    operation: "WorkspaceBundle.test.moveEligibleBranch",
                    command: "git",
                    args: ["update-ref", "refs/heads/eligible-moved", movedSha],
                    cwd: dstRepo,
                    env: GIT_TEST_ENV,
                    timeoutMs: 15_000,
                  })
                  .pipe(
                    Effect.mapError(
                      (cause) =>
                        new WorkspaceBundle.WorkspaceBundleError({
                          code: "git_error",
                          message: cause.message,
                          cause,
                        }),
                    ),
                  );
              }),
            onWorktreeAllocationCleared: (allocation) =>
              Effect.sync(() => {
                clearedPaths.push(allocation.worktreePath);
              }),
          }),
        );

        expect(Result.isFailure(importResult)).toBe(true);
        if (Result.isFailure(importResult)) {
          expect(importResult.failure.code).toBe("git_error");
        }
        expect(allocatedPath).not.toBeNull();
        expect(clearedPaths).toEqual([allocatedPath]);
        expect(yield* fs.exists(allocatedPath!)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", "refs/heads/eligible-moved"])).trim()).toBe(
          movedSha,
        );
        expect(
          (yield* git(dstRepo, ["worktree", "list", "--porcelain"])).split("worktree ").length - 1,
        ).toBe(1);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "never creates a foreign branch when a dangling symref races with atomic branch ref creation or git worktree add",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-dangling-symref-atomic-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bundleA = path.join(root, "a.bundle");
        const bundleB = path.join(root, "b.bundle");
        const bundleC = path.join(root, "c.bundle");

        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "v1\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "init"]);
        const baseSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(root, ["clone", dstRepo, srcRepo]);

        // Case A: Dangling symref introduced inside onWorktreeAllocated.
        yield* git(srcRepo, ["checkout", "-b", "dang-hook", baseSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-dang-hook",
          cwd: srcRepo,
          outputPath: bundleA,
        });
        let allocA: string | null = null;
        const clearedA: Array<string> = [];
        const resA = yield* Effect.result(
          bundleService.importWorkspaceBundle({
            transferId: "xfer-dang-hook",
            repoCwd: dstRepo,
            bundlePath: bundleA,
            sourceBranch: "dang-hook",
            targetLabel: "boat",
            onWorktreeAllocated: (allocation) =>
              Effect.gen(function* () {
                allocA = allocation.worktreePath;
                yield* baseVcsProcess
                  .run({
                    operation: "WorkspaceBundle.test.createDanglingSymrefHook",
                    command: "git",
                    args: ["symbolic-ref", "refs/heads/dang-hook", "refs/heads/foreign-hook"],
                    cwd: dstRepo,
                    env: GIT_TEST_ENV,
                    timeoutMs: 15_000,
                  })
                  .pipe(
                    Effect.mapError(
                      (cause) =>
                        new WorkspaceBundle.WorkspaceBundleError({
                          code: "git_error",
                          message: cause.message,
                          cause,
                        }),
                    ),
                  );
              }),
            onWorktreeAllocationCleared: (allocation) =>
              Effect.sync(() => {
                clearedA.push(allocation.worktreePath);
              }),
          }),
        );
        expect(Result.isFailure(resA)).toBe(true);
        if (Result.isFailure(resA)) {
          expect(resA.failure.code).toBe("git_error");
        }
        expect(allocA).not.toBeNull();
        expect(clearedA).toEqual([allocA]);
        expect(yield* fs.exists(allocA!)).toBe(false);
        expect((yield* git(dstRepo, ["branch", "--list", "foreign-hook"])).trim()).toBe("");
        expect((yield* git(dstRepo, ["symbolic-ref", "refs/heads/dang-hook"])).trim()).toBe(
          "refs/heads/foreign-hook",
        );

        // Case B: TOCTOU dangling symref introduced AFTER detached git worktree add and right
        // BEFORE WorkspaceBundle.attachWorktreeBranch (atomic update-ref --no-deref --stdin -z).
        yield* git(srcRepo, ["checkout", "-b", "dang-update-ref", baseSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-dang-update-ref",
          cwd: srcRepo,
          outputPath: bundleB,
        });
        let injectedBeforeAttachRef = false;
        const spyVcsLayerB = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            Effect.gen(function* () {
              if (
                runInput.operation === "WorkspaceBundle.attachWorktreeBranch" &&
                !injectedBeforeAttachRef
              ) {
                injectedBeforeAttachRef = true;
                yield* baseVcsProcess.run({
                  operation: "WorkspaceBundle.test.injectDanglingBeforeAttachRef",
                  command: "git",
                  args: [
                    "symbolic-ref",
                    "refs/heads/dang-update-ref",
                    "refs/heads/foreign-update-ref",
                  ],
                  cwd: dstRepo,
                  env: GIT_TEST_ENV,
                  timeoutMs: 15_000,
                });
              }
              return yield* baseVcsProcess.run(runInput);
            }),
        });
        const spyBundleLayerB = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(spyVcsLayerB),
        );
        let allocB: string | null = null;
        const clearedB: Array<string> = [];
        const resB = yield* Effect.result(
          Effect.gen(function* () {
            const svc = yield* WorkspaceBundle.WorkspaceBundle;
            return yield* svc.importWorkspaceBundle({
              transferId: "xfer-dang-update-ref",
              repoCwd: dstRepo,
              bundlePath: bundleB,
              sourceBranch: "dang-update-ref",
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocB = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: (allocation) =>
                Effect.sync(() => {
                  clearedB.push(allocation.worktreePath);
                }),
            });
          }).pipe(Effect.provide(spyBundleLayerB)),
        );
        expect(injectedBeforeAttachRef).toBe(true);
        expect(Result.isFailure(resB)).toBe(true);
        if (Result.isFailure(resB)) {
          expect(resB.failure.code).toBe("git_error");
        }
        expect(allocB).not.toBeNull();
        expect(clearedB).toEqual([allocB]);
        expect(yield* fs.exists(allocB!)).toBe(false);
        expect((yield* git(dstRepo, ["branch", "--list", "foreign-update-ref"])).trim()).toBe("");
        expect((yield* git(dstRepo, ["symbolic-ref", "refs/heads/dang-update-ref"])).trim()).toBe(
          "refs/heads/foreign-update-ref",
        );
        expect(
          (yield* git(dstRepo, ["worktree", "list", "--porcelain"])).split("worktree ").length - 1,
        ).toBe(1);

        // Case C: TOCTOU dangling symref introduced right BEFORE detached git worktree add;
        // detached worktree add ignores it and atomic attachWorktreeBranch rejects it cleanly
        // without creating foreign-worktree-add, then cleans up the detached worktree.
        yield* git(srcRepo, ["checkout", "-b", "dang-worktree-add", baseSha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-dang-worktree-add",
          cwd: srcRepo,
          outputPath: bundleC,
        });
        let injectedBeforeAdd = false;
        const spyVcsLayerC = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            Effect.gen(function* () {
              if (runInput.operation === "WorkspaceBundle.addWorktree" && !injectedBeforeAdd) {
                injectedBeforeAdd = true;
                expect(runInput.args).toContain("--detach");
                expect(runInput.args).not.toContain("-b");
                yield* baseVcsProcess.run({
                  operation: "WorkspaceBundle.test.swapToDanglingBeforeAdd",
                  command: "git",
                  args: [
                    "symbolic-ref",
                    "refs/heads/dang-worktree-add",
                    "refs/heads/foreign-worktree-add",
                  ],
                  cwd: dstRepo,
                  env: GIT_TEST_ENV,
                  timeoutMs: 15_000,
                });
              }
              return yield* baseVcsProcess.run(runInput);
            }),
        });
        const spyBundleLayerC = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(spyVcsLayerC),
        );
        let allocC: string | null = null;
        const clearedC: Array<string> = [];
        const resC = yield* Effect.result(
          Effect.gen(function* () {
            const svc = yield* WorkspaceBundle.WorkspaceBundle;
            return yield* svc.importWorkspaceBundle({
              transferId: "xfer-dang-worktree-add",
              repoCwd: dstRepo,
              bundlePath: bundleC,
              sourceBranch: "dang-worktree-add",
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocC = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: (allocation) =>
                Effect.sync(() => {
                  clearedC.push(allocation.worktreePath);
                }),
            });
          }).pipe(Effect.provide(spyBundleLayerC)),
        );
        expect(injectedBeforeAdd).toBe(true);
        expect(Result.isFailure(resC)).toBe(true);
        if (Result.isFailure(resC)) {
          expect(resC.failure.code).toBe("git_error");
        }
        expect(allocC).not.toBeNull();
        expect(clearedC).toEqual([allocC]);
        expect(yield* fs.exists(allocC!)).toBe(false);
        expect((yield* git(dstRepo, ["branch", "--list", "foreign-worktree-add"])).trim()).toBe("");
        expect((yield* git(dstRepo, ["symbolic-ref", "refs/heads/dang-worktree-add"])).trim()).toBe(
          "refs/heads/foreign-worktree-add",
        );
        expect(
          (yield* git(dstRepo, ["worktree", "list", "--porcelain"])).split("worktree ").length - 1,
        ).toBe(1);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "refuses removeWorktree when the imported worktree has a conflicted multi-commit or single-commit cherry-pick --no-commit (protecting sequencer/todo, conflict state, and branch)",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-cherry-pick-no-commit-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bundleMulti = path.join(root, "multi.bundle");
        const bundleSingle = path.join(root, "single.bundle");

        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "base\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "base"]);

        // Create two commits on a side branch that conflict with main2.
        yield* git(dstRepo, ["checkout", "-b", "side"]);
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "side1\n");
        yield* git(dstRepo, ["add", "conflict.txt"]);
        yield* git(dstRepo, ["commit", "-m", "side1"]);
        const side1Sha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "side2\n");
        yield* git(dstRepo, ["add", "conflict.txt"]);
        yield* git(dstRepo, ["commit", "-m", "side2"]);
        const side2Sha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(dstRepo, ["checkout", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "main2\n");
        yield* git(dstRepo, ["add", "conflict.txt"]);
        yield* git(dstRepo, ["commit", "-m", "main2"]);
        const main2Sha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(root, ["clone", dstRepo, srcRepo]);

        // Case 1: Multi-commit `git cherry-pick --no-commit <side1> <side2>` leaves sequencer/todo
        // while CHERRY_PICK_HEAD is absent and branch HEAD stays at main2Sha.
        yield* git(srcRepo, ["checkout", "-b", "feat/cp-multi", main2Sha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-cp-multi",
          cwd: srcRepo,
          outputPath: bundleMulti,
        });
        const importedMulti = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-cp-multi",
          repoCwd: dstRepo,
          bundlePath: bundleMulti,
          sourceBranch: "feat/cp-multi",
          targetLabel: "boat",
        });

        const multiCp = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.cherryPickNoCommitMulti",
          command: "git",
          args: ["cherry-pick", "--no-commit", side1Sha, side2Sha],
          cwd: importedMulti.worktreePath,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(multiCp.exitCode).not.toBe(0);

        const multiWtGitDir = (yield* git(importedMulti.worktreePath, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        expect(yield* fs.exists(path.join(multiWtGitDir, "sequencer", "todo"))).toBe(true);
        expect(yield* fs.exists(path.join(multiWtGitDir, "CHERRY_PICK_HEAD"))).toBe(false);
        expect((yield* git(importedMulti.worktreePath, ["rev-parse", "HEAD"])).trim()).toBe(
          importedMulti.branchHeadSha,
        );

        const removeMultiResult = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: importedMulti.gitCommonDir,
            expectedGitCommonDirIdentity: importedMulti.gitCommonDirIdentity,
            worktreePath: importedMulti.worktreePath,
            expectedBranch: importedMulti.branch,
            expectedHeadSha: importedMulti.branchHeadSha,
          }),
        );
        expect(Result.isFailure(removeMultiResult)).toBe(true);
        if (Result.isFailure(removeMultiResult)) {
          expect(removeMultiResult.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(importedMulti.worktreePath)).toBe(true);
        expect(yield* fs.exists(path.join(multiWtGitDir, "sequencer", "todo"))).toBe(true);
        expect(
          (yield* git(importedMulti.worktreePath, ["ls-files", "--unmerged"])).trim().length,
        ).toBeGreaterThan(0);
        expect(
          (yield* git(dstRepo, ["rev-parse", `refs/heads/${importedMulti.branch}`])).trim(),
        ).toBe(importedMulti.branchHeadSha);

        yield* git(importedMulti.worktreePath, ["cherry-pick", "--abort"]);
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: importedMulti.gitCommonDir,
          expectedGitCommonDirIdentity: importedMulti.gitCommonDirIdentity,
          worktreePath: importedMulti.worktreePath,
          expectedBranch: importedMulti.branch,
          expectedHeadSha: importedMulti.branchHeadSha,
        });
        expect(yield* fs.exists(importedMulti.worktreePath)).toBe(false);

        // Case 2: Single-commit `git cherry-pick --no-commit <side1>` leaves neither
        // CHERRY_PICK_HEAD nor sequencer, only unmerged index entries while HEAD stays at main2Sha.
        yield* git(srcRepo, ["checkout", "-b", "feat/cp-single", main2Sha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-cp-single",
          cwd: srcRepo,
          outputPath: bundleSingle,
        });
        const importedSingle = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-cp-single",
          repoCwd: dstRepo,
          bundlePath: bundleSingle,
          sourceBranch: "feat/cp-single",
          targetLabel: "boat",
        });

        const singleCp = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.cherryPickNoCommitSingle",
          command: "git",
          args: ["cherry-pick", "--no-commit", side1Sha],
          cwd: importedSingle.worktreePath,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(singleCp.exitCode).not.toBe(0);

        const singleWtGitDir = (yield* git(importedSingle.worktreePath, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        expect(yield* fs.exists(path.join(singleWtGitDir, "CHERRY_PICK_HEAD"))).toBe(false);
        expect(yield* fs.exists(path.join(singleWtGitDir, "sequencer"))).toBe(false);
        expect(
          (yield* git(importedSingle.worktreePath, ["ls-files", "--unmerged"])).trim().length,
        ).toBeGreaterThan(0);

        const removeSingleResult = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: importedSingle.gitCommonDir,
            expectedGitCommonDirIdentity: importedSingle.gitCommonDirIdentity,
            worktreePath: importedSingle.worktreePath,
            expectedBranch: importedSingle.branch,
            expectedHeadSha: importedSingle.branchHeadSha,
          }),
        );
        expect(Result.isFailure(removeSingleResult)).toBe(true);
        if (Result.isFailure(removeSingleResult)) {
          expect(removeSingleResult.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(importedSingle.worktreePath)).toBe(true);
        expect(
          (yield* git(importedSingle.worktreePath, ["ls-files", "--unmerged"])).trim().length,
        ).toBeGreaterThan(0);
        expect(
          (yield* git(dstRepo, ["rev-parse", `refs/heads/${importedSingle.branch}`])).trim(),
        ).toBe(importedSingle.branchHeadSha);

        yield* git(importedSingle.worktreePath, ["reset", "--hard"]);
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: importedSingle.gitCommonDir,
          expectedGitCommonDirIdentity: importedSingle.gitCommonDirIdentity,
          worktreePath: importedSingle.worktreePath,
          expectedBranch: importedSingle.branch,
          expectedHeadSha: importedSingle.branchHeadSha,
        });
        expect(yield* fs.exists(importedSingle.worktreePath)).toBe(false);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "preserves Unicode whitespace (U+00A0 NBSP) in stacked rebase --update-refs branch names and BISECT_START without stripping or splitting",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-unicode-nbsp-branches-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const rebaseWt = path.join(root, "rebase-wt");
        const bisectWt = path.join(root, "bisect-wt");

        const stackedNbsp = "stacked\u00a0branch";
        const queuedTrailingNbsp = "queued-nbsp\u00a0";
        const bisectTrailingNbsp = "bisect-nbsp\u00a0";

        // Build stacked history + 3-commit history for bisect:
        // c1 -> base1 -> stacked1 (stacked\u00a0branch) -> top1 (top)
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "base.txt"), "v1\n");
        yield* fs.writeFileString(path.join(dstRepo, "top.txt"), "v1\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "c1"]);
        const c1Sha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(dstRepo, ["checkout", "-b", "base"]);
        yield* fs.writeFileString(path.join(dstRepo, "base.txt"), "base change\n");
        yield* git(dstRepo, ["add", "base.txt"]);
        yield* git(dstRepo, ["commit", "-m", "base1"]);

        yield* git(dstRepo, ["checkout", "-b", stackedNbsp]);
        yield* fs.writeFileString(path.join(dstRepo, "stacked.txt"), "stacked change\n");
        yield* git(dstRepo, ["add", "stacked.txt"]);
        yield* git(dstRepo, ["commit", "-m", "stacked1"]);
        const stackedSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(dstRepo, ["checkout", "-b", "top"]);
        yield* fs.writeFileString(path.join(dstRepo, "top.txt"), "top change\n");
        yield* git(dstRepo, ["add", "top.txt"]);
        yield* git(dstRepo, ["commit", "-m", "top1"]);
        const topSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        // Advance main with edits conflicting with base1 and top1.
        yield* git(dstRepo, ["checkout", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "base.txt"), "main base\n");
        yield* fs.writeFileString(path.join(dstRepo, "top.txt"), "main top\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "main conflict"]);

        // Create 3-commit branch ending with U+00A0 for bisect test.
        yield* git(dstRepo, ["branch", bisectTrailingNbsp, topSha]);

        const repoInfo = yield* bundleService.resolveGitCommonDirIdentity(dstRepo);
        expect(repoInfo).not.toBeNull();

        yield* git(root, ["clone", dstRepo, srcRepo]);

        const stackedBundle = path.join(root, "stacked-nbsp.bundle");
        yield* git(srcRepo, ["checkout", "-b", stackedNbsp, stackedSha]);
        const exportedStacked = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-nbsp-stacked",
          cwd: srcRepo,
          outputPath: stackedBundle,
        });
        expect(exportedStacked.branch).toBe(stackedNbsp);

        const queuedBundle = path.join(root, "queued-nbsp.bundle");
        yield* git(srcRepo, ["checkout", "-b", queuedTrailingNbsp, stackedSha]);
        const exportedQueued = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-nbsp-queued",
          cwd: srcRepo,
          outputPath: queuedBundle,
        });
        expect(exportedQueued.branch).toBe(queuedTrailingNbsp);

        const bisectBundle = path.join(root, "bisect-nbsp.bundle");
        yield* git(srcRepo, ["checkout", "-b", bisectTrailingNbsp, topSha]);
        const exportedBisect = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-nbsp-bisect",
          cwd: srcRepo,
          outputPath: bisectBundle,
        });
        expect(exportedBisect.branch).toBe(bisectTrailingNbsp);

        // Part 1: Active `git rebase --update-refs` with U+00A0 branch names in todo/done/update-refs.
        yield* git(dstRepo, ["worktree", "add", rebaseWt, "top"]);
        const rebaseWtGitDir = (yield* git(rebaseWt, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const rebaseStart = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.startNbspRebase",
          command: "git",
          args: ["rebase", "--update-refs", "main"],
          cwd: rebaseWt,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(rebaseStart.exitCode).not.toBe(0);

        try {
          // Queue `queued-nbsp\u00a0` ONLY in git-rebase-todo (not in update-refs) so we directly
          // exercise parseRebaseTodoUpdateRefBranches on both middle and trailing U+00A0!
          const todoPath = path.join(rebaseWtGitDir, "rebase-merge", "git-rebase-todo");
          const updateRefsPath = path.join(rebaseWtGitDir, "rebase-merge", "update-refs");
          yield* git(dstRepo, ["branch", queuedTrailingNbsp, stackedSha]);
          const todoBefore = yield* fs.readFileString(todoPath);
          expect(todoBefore).toContain(`update-ref refs/heads/${stackedNbsp}`);
          expect(yield* fs.readFileString(updateRefsPath)).not.toContain(queuedTrailingNbsp);
          yield* fs.writeFileString(
            todoPath,
            `${todoBefore.replace(/[\r\n]+$/, "")}\nupdate-ref refs/heads/${queuedTrailingNbsp}\n`,
          );

          for (const [branchName, bundleFile, xferId] of [
            [stackedNbsp, stackedBundle, "xfer-nbsp-stacked"],
            [queuedTrailingNbsp, queuedBundle, "xfer-nbsp-queued"],
          ] as const) {
            const imported = yield* bundleService.importWorkspaceBundle({
              transferId: xferId,
              repoCwd: dstRepo,
              bundlePath: bundleFile,
              sourceBranch: branchName,
              targetLabel: "boat",
            });
            expect(imported.branch).toBe(`${branchName}-boat`);
            expect(imported.createdBranch).toBe(true);
            expect(imported.branchRenamedFrom).toBe(branchName);
            yield* bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
              expectedBranch: imported.branch,
              expectedHeadSha: imported.branchHeadSha,
            });
            expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
              stackedSha,
            );
          }

          // Advance past base1 so `stacked\u00a0branch` moves into `done` + `update-refs`.
          yield* fs.writeFileString(path.join(rebaseWt, "base.txt"), "resolved base\n");
          yield* git(rebaseWt, ["add", "base.txt"]);
          const continueRes = yield* vcsProcess.run({
            operation: "WorkspaceBundle.test.continueNbspRebase",
            command: "git",
            args: ["rebase", "--continue"],
            cwd: rebaseWt,
            env: { ...GIT_TEST_ENV, GIT_EDITOR: "true" },
            allowNonZeroExit: true,
            timeoutMs: 15_000,
          });
          expect(continueRes.exitCode).not.toBe(0);
          expect(
            yield* fs.readFileString(path.join(rebaseWtGitDir, "rebase-merge", "done")),
          ).toContain(`update-ref refs/heads/${stackedNbsp}`);

          const importPhaseB = yield* bundleService.importWorkspaceBundle({
            transferId: "xfer-nbsp-stacked",
            repoCwd: dstRepo,
            bundlePath: stackedBundle,
            sourceBranch: stackedNbsp,
            targetLabel: "boat",
          });
          expect(importPhaseB.branch).not.toBe(stackedNbsp);
          expect(importPhaseB.branch.startsWith(`${stackedNbsp}-`)).toBe(true);
          expect(importPhaseB.branchRenamedFrom).toBe(stackedNbsp);
          yield* bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: importPhaseB.gitCommonDir,
            expectedGitCommonDirIdentity: importPhaseB.gitCommonDirIdentity,
            worktreePath: importPhaseB.worktreePath,
            expectedBranch: importPhaseB.branch,
            expectedHeadSha: importPhaseB.branchHeadSha,
          });
        } finally {
          yield* git(rebaseWt, ["rebase", "--abort"]).pipe(Effect.ignore);
          yield* git(dstRepo, ["worktree", "remove", "--force", rebaseWt]).pipe(Effect.ignore);
        }

        // Part 2: 3-commit active bisect started on `bisect-nbsp\u00a0` (trailing U+00A0 in BISECT_START).
        yield* git(dstRepo, ["worktree", "add", bisectWt, bisectTrailingNbsp]);
        yield* git(bisectWt, ["bisect", "start", "HEAD", c1Sha]);
        try {
          const bisectWtGitDir = (yield* git(bisectWt, [
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
          ])).trim();
          const bisectStartContent = yield* fs.readFileString(
            path.join(bisectWtGitDir, "BISECT_START"),
          );
          expect(bisectStartContent.replace(/[\r\n]+$/, "")).toBe(bisectTrailingNbsp);

          const importedBisect = yield* bundleService.importWorkspaceBundle({
            transferId: "xfer-nbsp-bisect",
            repoCwd: dstRepo,
            bundlePath: bisectBundle,
            sourceBranch: bisectTrailingNbsp,
            targetLabel: "boat",
          });
          expect(importedBisect.branch).toBe(`${bisectTrailingNbsp}-boat`);
          expect(importedBisect.createdBranch).toBe(true);
          expect(importedBisect.branchRenamedFrom).toBe(bisectTrailingNbsp);

          yield* bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: importedBisect.gitCommonDir,
            expectedGitCommonDirIdentity: importedBisect.gitCommonDirIdentity,
            worktreePath: importedBisect.worktreePath,
            expectedBranch: importedBisect.branch,
            expectedHeadSha: importedBisect.branchHeadSha,
          });
          expect(
            (yield* git(dstRepo, ["rev-parse", `refs/heads/${bisectTrailingNbsp}`])).trim(),
          ).toBe(topSha);
        } finally {
          yield* git(bisectWt, ["bisect", "reset"]).pipe(Effect.ignore);
          yield* git(dstRepo, ["worktree", "remove", "--force", bisectWt]).pipe(Effect.ignore);
        }
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "refuses removeWorktree when a single-commit cherry-pick --no-commit conflicted worktree directory has moved away (preserving administrative index and branch)",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-moved-conflict-index-",
        });
        const dstRepo = path.join(root, "dst");
        const srcRepo = path.join(root, "src");
        const bundlePath = path.join(root, "single-moved.bundle");

        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "base\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "base"]);

        yield* git(dstRepo, ["checkout", "-b", "side"]);
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "side1\n");
        yield* git(dstRepo, ["add", "conflict.txt"]);
        yield* git(dstRepo, ["commit", "-m", "side1"]);
        const side1Sha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(dstRepo, ["checkout", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "conflict.txt"), "main2\n");
        yield* git(dstRepo, ["add", "conflict.txt"]);
        yield* git(dstRepo, ["commit", "-m", "main2"]);
        const main2Sha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        yield* git(root, ["clone", dstRepo, srcRepo]);
        yield* git(srcRepo, ["checkout", "-b", "feat/cp-single-moved", main2Sha]);
        yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-cp-single-moved",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-cp-single-moved",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: "feat/cp-single-moved",
          targetLabel: "boat",
        });

        const singleCp = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.cherryPickNoCommitMoved",
          command: "git",
          args: ["cherry-pick", "--no-commit", side1Sha],
          cwd: imported.worktreePath,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(singleCp.exitCode).not.toBe(0);

        const wtGitDir = (yield* git(imported.worktreePath, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const wtIndexPath = path.join(wtGitDir, "index");
        expect(yield* fs.exists(path.join(wtGitDir, "CHERRY_PICK_HEAD"))).toBe(false);
        expect(yield* fs.exists(path.join(wtGitDir, "sequencer"))).toBe(false);
        expect(
          (yield* git(imported.worktreePath, ["ls-files", "--unmerged"])).trim().length,
        ).toBeGreaterThan(0);

        // Move the worktree directory away so imported.worktreePath is ENOENT on disk.
        const movedPath = `${imported.worktreePath}-moved`;
        yield* fs.rename(imported.worktreePath, movedPath);
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect(yield* fs.exists(movedPath)).toBe(true);

        const removeResult = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
          }),
        );
        expect(Result.isFailure(removeResult)).toBe(true);
        if (Result.isFailure(removeResult)) {
          expect(removeResult.failure.code).toBe("git_error");
        }

        // Administrative <wtGitDir>/index (still containing unmerged entries) and branch must remain intact.
        expect(yield* fs.exists(wtIndexPath)).toBe(true);
        const unmergedAfter = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.verifyMovedUnmergedIndex",
          command: "git",
          args: ["--git-dir", wtGitDir, "--work-tree", wtGitDir, "ls-files", "--unmerged"],
          cwd: wtGitDir,
          env: { ...GIT_TEST_ENV, GIT_INDEX_FILE: wtIndexPath },
          timeoutMs: 15_000,
        });
        expect(unmergedAfter.stdout.trim().length).toBeGreaterThan(0);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${imported.branch}`])).trim()).toBe(
          imported.branchHeadSha,
        );

        // Move the worktree back, clear the conflict, and confirm cleanup succeeds afterward (preserving branch).
        yield* fs.rename(movedPath, imported.worktreePath);
        yield* git(imported.worktreePath, ["reset", "--hard"]);
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
        });
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "removes clean worktree and clears ownership while preserving branch when interrupted after attachWorktreeBranch succeeds before result delivery",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-interrupt-after-ref-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "interrupt-after-ref.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "init"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        yield* git(srcRepo, ["checkout", "-b", "feat/interrupt-after-ref"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-interrupt-after-ref",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        // Part 1: Run the real update-ref, pause delivery of its successful result to the importer,
        // and interrupt the import fiber. Verify the clean worktree is removed before
        // onWorktreeAllocationCleared runs, while refs/heads/feat/interrupt-after-ref is preserved.
        const refCreatedPaused = yield* Deferred.make<void>();
        let clearedCount = 0;
        let allocatedWorktreePath = "";
        let worktreeRemovedBeforeClear = false;
        let createRefExitCode: number | null = null;

        const pausedAfterRefVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.attachWorktreeBranch") {
              return Effect.gen(function* () {
                const result = yield* baseVcsProcess.run(runInput);
                createRefExitCode = result.exitCode;
                yield* Deferred.succeed(refCreatedPaused, undefined);
                return yield* Effect.never;
              });
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const pausedAfterRefBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(pausedAfterRefVcsLayer),
        );

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          const fiber = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-interrupt-after-ref",
              repoCwd: dstRepo,
              bundlePath,
              sourceBranch: exported.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedWorktreePath = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.gen(function* () {
                  worktreeRemovedBeforeClear = !(yield* fs
                    .exists(allocatedWorktreePath)
                    .pipe(Effect.orDie));
                  clearedCount += 1;
                }),
            }),
          );
          yield* Deferred.await(refCreatedPaused);
          expect(createRefExitCode).toBe(0);
          expect(
            (yield* git(dstRepo, ["rev-parse", "refs/heads/feat/interrupt-after-ref"])).trim(),
          ).toBe(exported.headSha);

          yield* Fiber.interrupt(fiber);
        }).pipe(Effect.provide(pausedAfterRefBundleLayer));

        expect(clearedCount).toBe(1);
        expect(worktreeRemovedBeforeClear).toBe(true);
        expect(yield* fs.exists(allocatedWorktreePath)).toBe(false);
        expect(
          (yield* git(dstRepo, ["rev-parse", "refs/heads/feat/interrupt-after-ref"])).trim(),
        ).toBe(exported.headSha);
        yield* git(dstRepo, ["branch", "-D", "feat/interrupt-after-ref"]);

        // Part 2: When interrupted BEFORE update-ref runs and an external caller creates the
        // destination branch at the exact same headSha, the external branch must NOT be deleted.
        const preCreatePaused = yield* Deferred.make<void>();
        let clearedCount2 = 0;
        let allocatedWorktreePath2 = "";
        const pausedBeforeRefVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.attachWorktreeBranch") {
              return Deferred.succeed(preCreatePaused, undefined).pipe(
                Effect.andThen(Effect.never),
              );
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const pausedBeforeRefBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(pausedBeforeRefVcsLayer),
        );

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          const fiber2 = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-interrupt-after-ref",
              repoCwd: dstRepo,
              bundlePath,
              sourceBranch: exported.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedWorktreePath2 = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCount2 += 1;
                }),
            }),
          );
          yield* Deferred.await(preCreatePaused);
          // Externally create the branch at the exact same headSha (which was already unbundled).
          yield* git(dstRepo, ["branch", "feat/interrupt-after-ref", exported.headSha]);
          yield* Fiber.interrupt(fiber2);
        }).pipe(Effect.provide(pausedBeforeRefBundleLayer));

        expect(clearedCount2).toBe(1);
        expect(yield* fs.exists(allocatedWorktreePath2)).toBe(false);
        expect(
          (yield* git(dstRepo, ["rev-parse", "refs/heads/feat/interrupt-after-ref"])).trim(),
        ).toBe(exported.headSha);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "preserves branch name on export and import when a tag shares the exact same name as the checked-out branch",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-same-name-tag-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "same-name-tag.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        const baseSha = (yield* git(srcRepo, ["rev-parse", "HEAD"])).trim();
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const branchName = "feat/same-name-tag";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);
        yield* git(srcRepo, ["tag", branchName, "HEAD"]);

        // Sanity-check that git symbolic-ref --short really produces the ambiguous heads/ prefix.
        expect((yield* git(srcRepo, ["symbolic-ref", "--short", "HEAD"])).trim()).toBe(
          `heads/${branchName}`,
        );

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-same-name-tag",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        expect(exported.branch).toBe(branchName);
        expect(exported.isDetachedHead).toBe(false);

        // Also place a same-named tag on dstRepo to ensure destination checkout stays on refs/heads/<branch>.
        yield* git(dstRepo, ["tag", branchName, baseSha]);

        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-same-name-tag",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });
        expect(imported.branch).toBe(branchName);
        expect(imported.branchRenamedFrom).toBeNull();
        expect(imported.createdBranch).toBe(true);
        expect((yield* git(imported.worktreePath, ["symbolic-ref", "-q", "HEAD"])).trim()).toBe(
          `refs/heads/${branchName}`,
        );
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          exported.headSha,
        );
        const wrongBranchCheck = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.checkNoHeadsPrefixBranch",
          command: "git",
          args: ["rev-parse", "--verify", "--quiet", `refs/heads/heads/${branchName}`],
          cwd: dstRepo,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(wrongBranchCheck.exitCode).toBe(1);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "never deletes refs/heads/<branch> or touches sibling worktrees during removeWorktree, and preserves branch across retries and external worktree removal",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r19-non-destructive-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundleA = path.join(root, "a.bundle");
        const bundleB = path.join(root, "b.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const otherLinkedWt = path.join(root, "other-linked-wt");
        yield* git(dstRepo, [
          "worktree",
          "add",
          "-b",
          "other-linked-branch",
          "--",
          otherLinkedWt,
          "main",
        ]);
        const otherLinkedWtGitDir = (yield* git(otherLinkedWt, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const siblingHeadLockPath = path.join(otherLinkedWtGitDir, "HEAD.lock");

        const targetBranchA = "feat/r19-preserve-branch";
        yield* git(srcRepo, ["checkout", "-b", targetBranchA]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "race-a\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "race-a"]);
        const exportedA = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-r19-race-a",
          cwd: srcRepo,
          outputPath: bundleA,
        });
        const importedA = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-r19-race-a",
          repoCwd: dstRepo,
          bundlePath: bundleA,
          sourceBranch: exportedA.branch,
          targetLabel: "boat",
        });

        let siblingHeadLockSeen = false;
        let sawBranchDeletionCmd = false;
        const spyVcsLayerA = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            Effect.gen(function* () {
              if (runInput.args.includes("update-ref") || runInput.args.includes("-D")) {
                sawBranchDeletionCmd = true;
              }
              if (yield* fs.exists(siblingHeadLockPath).pipe(Effect.orDie)) {
                siblingHeadLockSeen = true;
              }
              const res = yield* baseVcsProcess.run(runInput);
              if (yield* fs.exists(siblingHeadLockPath).pipe(Effect.orDie)) {
                siblingHeadLockSeen = true;
              }
              return res;
            }),
        });
        const spyBundleLayerA = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(spyVcsLayerA),
        );

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          yield* svc.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: importedA.gitCommonDir,
            expectedGitCommonDirIdentity: importedA.gitCommonDirIdentity,
            worktreePath: importedA.worktreePath,
            expectedBranch: importedA.branch,
            expectedHeadSha: importedA.branchHeadSha,
          });
        }).pipe(Effect.provide(spyBundleLayerA));

        expect(sawBranchDeletionCmd).toBe(false);
        expect(siblingHeadLockSeen).toBe(false);
        expect(yield* fs.exists(siblingHeadLockPath)).toBe(false);
        expect(yield* fs.exists(importedA.worktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${targetBranchA}`])).trim()).toBe(
          exportedA.headSha,
        );
        expect((yield* git(dstRepo, ["symbolic-ref", "HEAD"])).trim()).toBe("refs/heads/main");
        expect((yield* git(dstRepo, ["status", "--porcelain"])).trim()).toBe("");
        expect((yield* git(otherLinkedWt, ["symbolic-ref", "HEAD"])).trim()).toBe(
          "refs/heads/other-linked-branch",
        );
        expect((yield* git(otherLinkedWt, ["status", "--porcelain"])).trim()).toBe("");

        // Retrying the transfer cleanly reuses targetBranchA automatically!
        const retriedA = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-r19-race-a",
          repoCwd: dstRepo,
          bundlePath: bundleA,
          sourceBranch: exportedA.branch,
          targetLabel: "boat",
        });
        expect(retriedA.branch).toBe(targetBranchA);
        expect(retriedA.createdBranch).toBe(false);
        yield* baseBundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: retriedA.gitCommonDir,
          expectedGitCommonDirIdentity: retriedA.gitCommonDirIdentity,
          worktreePath: retriedA.worktreePath,
          expectedBranch: retriedA.branch,
          expectedHeadSha: retriedA.branchHeadSha,
        });

        // Sub-case B: When worktreePath was already externally removed before removeWorktree,
        // removeWorktree succeeds idempotently on ENOENT and preserves refs/heads/<targetBranchB>.
        const targetBranchB = "feat/r19-external-unregistered-preserve-branch";
        yield* git(srcRepo, ["checkout", "-b", targetBranchB]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "race-b\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "race-b"]);
        const exportedB = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-r19-race-b",
          cwd: srcRepo,
          outputPath: bundleB,
        });
        const importedB = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-r19-race-b",
          repoCwd: dstRepo,
          bundlePath: bundleB,
          sourceBranch: exportedB.branch,
          targetLabel: "boat",
        });

        yield* git(dstRepo, ["worktree", "remove", "--force", importedB.worktreePath]);
        expect(yield* fs.exists(importedB.worktreePath)).toBe(false);

        yield* baseBundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: importedB.gitCommonDir,
          expectedGitCommonDirIdentity: importedB.gitCommonDirIdentity,
          worktreePath: importedB.worktreePath,
          expectedBranch: importedB.branch,
          expectedHeadSha: importedB.branchHeadSha,
        });

        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${targetBranchB}`])).trim()).toBe(
          exportedB.headSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "preserves externally switched branch and untracked files when interrupted before attachWorktreeBranch executes (Finding 2)",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r19-pre-attach-external-work-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundleA = path.join(root, "a.bundle");
        const bundleB = path.join(root, "b.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        // Sub-case 2A: Pause before attachWorktreeBranch spawns; external user runs
        // `git switch -c` + writes untracked file, then import is interrupted -> worktree,
        // untracked file, and branch must all survive and onWorktreeAllocationCleared stays false.
        const branchA = "feat/r19-external-switch-before-attach";
        yield* git(srcRepo, ["checkout", "-b", branchA]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "branch-a\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "branch-a"]);
        const exportedA = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-r19-f2-a",
          cwd: srcRepo,
          outputPath: bundleA,
        });

        const pausedBeforeAttachA = yield* Deferred.make<void>();
        let allocatedPathA = "";
        let allocatedBranchA = "";
        let clearedCountA = 0;
        const vcsLayerA = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.attachWorktreeBranch") {
              return Deferred.succeed(pausedBeforeAttachA, undefined).pipe(
                Effect.andThen(Effect.never),
              );
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const bundleLayerA = Layer.fresh(WorkspaceBundle.layer).pipe(Layer.provide(vcsLayerA));

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          const fiberA = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-r19-f2-a",
              repoCwd: dstRepo,
              bundlePath: bundleA,
              sourceBranch: exportedA.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedPathA = allocation.worktreePath;
                  allocatedBranchA = allocation.branch;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCountA += 1;
                }),
            }),
          );
          yield* Deferred.await(pausedBeforeAttachA);

          // External user switches to the allocated branch name and writes an untracked file!
          yield* git(allocatedPathA, ["switch", "-c", allocatedBranchA]);
          yield* fs.writeFileString(
            path.join(allocatedPathA, "external-notes.txt"),
            "important external work\n",
          );

          yield* Fiber.interrupt(fiberA);
        }).pipe(Effect.provide(bundleLayerA));

        expect(clearedCountA).toBe(0);
        expect(yield* fs.exists(allocatedPathA)).toBe(true);
        expect(yield* fs.readFileString(path.join(allocatedPathA, "external-notes.txt"))).toBe(
          "important external work\n",
        );
        expect((yield* git(allocatedPathA, ["symbolic-ref", "HEAD"])).trim()).toBe(
          `refs/heads/${allocatedBranchA}`,
        );
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${allocatedBranchA}`])).trim()).toBe(
          exportedA.headSha,
        );

        // Sub-case 2B: Pause right before attachWorktreeBranch spawns; an external user writes an
        // untracked file inside the STILL-DETACHED worktree (without switching branch), then
        // importWorkspaceBundle is interrupted -> worktree and untracked file MUST survive intact
        // and onWorktreeAllocationCleared MUST NOT be called!
        const branchB = "feat/r19-untracked-in-detached";
        yield* git(srcRepo, ["checkout", "-b", branchB]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "branch-b\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "branch-b"]);
        const exportedB = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-r19-f2-b",
          cwd: srcRepo,
          outputPath: bundleB,
        });

        const pausedBeforeAttachB = yield* Deferred.make<void>();
        let allocatedPathB = "";
        let clearedCountB = 0;
        const vcsLayerB = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.attachWorktreeBranch") {
              return Deferred.succeed(pausedBeforeAttachB, undefined).pipe(
                Effect.andThen(Effect.never),
              );
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const bundleLayerB = Layer.fresh(WorkspaceBundle.layer).pipe(Layer.provide(vcsLayerB));

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          const fiberB = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-r19-f2-b",
              repoCwd: dstRepo,
              bundlePath: bundleB,
              sourceBranch: exportedB.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedPathB = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCountB += 1;
                }),
            }),
          );
          yield* Deferred.await(pausedBeforeAttachB);

          // Write an untracked file inside the still-detached worktree.
          yield* fs.writeFileString(
            path.join(allocatedPathB, "detached-wip.txt"),
            "do not lose this\n",
          );

          yield* Fiber.interrupt(fiberB);
        }).pipe(Effect.provide(bundleLayerB));

        expect(clearedCountB).toBe(0);
        expect(yield* fs.exists(allocatedPathB)).toBe(true);
        expect(yield* fs.readFileString(path.join(allocatedPathB, "detached-wip.txt"))).toBe(
          "do not lose this\n",
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "cleans up worktree and clears ownership (while preserving branch) on interrupted attachWorktreeBranch even when destination repo sets i18n.logOutputEncoding=UTF-16LE",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r18-utf16le-encoding-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "utf16le.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        // Configure UTF-16LE log output encoding in destination repo (previously broke reflog nonce parsing).
        yield* git(dstRepo, ["config", "i18n.logOutputEncoding", "UTF-16LE"]);

        const branchName = "feat/r18-utf16le-interrupt";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "utf16le\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "utf16le"]);

        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-r18-utf16le",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        const attachPaused = yield* Deferred.make<void>();
        let clearedCount = 0;
        let allocatedWorktreePath = "";
        const pausedAfterAttachVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) => {
            if (runInput.operation === "WorkspaceBundle.attachWorktreeBranch") {
              return Effect.gen(function* () {
                const res = yield* baseVcsProcess.run(runInput);
                expect(res.exitCode).toBe(0);
                yield* Deferred.succeed(attachPaused, undefined);
                return yield* Effect.never;
              });
            }
            return baseVcsProcess.run(runInput);
          },
        });
        const pausedAfterAttachBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(pausedAfterAttachVcsLayer),
        );

        yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          const fiber = yield* Effect.forkChild(
            svc.importWorkspaceBundle({
              transferId: "xfer-r18-utf16le",
              repoCwd: dstRepo,
              bundlePath,
              sourceBranch: exported.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedWorktreePath = allocation.worktreePath;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCount += 1;
                }),
            }),
          );
          yield* Deferred.await(attachPaused);
          yield* Fiber.interrupt(fiber);
        }).pipe(Effect.provide(pausedAfterAttachBundleLayer));

        expect(clearedCount).toBe(1);
        expect(yield* fs.exists(allocatedWorktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          exported.headSha,
        );
        expect(
          (yield* git(dstRepo, ["worktree", "list", "--porcelain"])).split("worktree ").length - 1,
        ).toBe(1);
      }).pipe(Effect.provide(makeTestLayer())),
  );
  it.effect(
    "Round 20 Finding 2: preserves externally created branch, worktree, and ownership when git switch -c <allocated-branch> races ahead of attachWorktreeBranch and causes attach to fail",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r20-f2-failed-attach-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "f2.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const branchName = "feat/r20-f2-race";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-r20-f2",
          cwd: srcRepo,
          outputPath: bundlePath,
        });

        let allocatedPath = "";
        let allocatedBranch = "";
        let clearedCount = 0;
        let injectedSwitch = false;

        const racingVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            Effect.gen(function* () {
              if (
                runInput.operation === "WorkspaceBundle.attachWorktreeBranch" &&
                !injectedSwitch
              ) {
                injectedSwitch = true;
                // External user runs `git switch -c <allocated-branch>` inside the detached worktree
                // right before real attachWorktreeBranch spawns, causing attach's `create` to fail.
                yield* baseVcsProcess.run({
                  operation: "WorkspaceBundle.test.r20f2ExternalSwitch",
                  command: "git",
                  args: ["switch", "-c", allocatedBranch],
                  cwd: allocatedPath,
                  env: GIT_TEST_ENV,
                  timeoutMs: 15_000,
                });
              }
              return yield* baseVcsProcess.run(runInput);
            }),
        });
        const racingBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(racingVcsLayer),
        );

        const importRes = yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          return yield* Effect.result(
            svc.importWorkspaceBundle({
              transferId: "xfer-r20-f2",
              repoCwd: dstRepo,
              bundlePath,
              sourceBranch: exported.branch,
              targetLabel: "boat",
              onWorktreeAllocated: (allocation) =>
                Effect.sync(() => {
                  allocatedPath = allocation.worktreePath;
                  allocatedBranch = allocation.branch;
                }),
              onWorktreeAllocationCleared: () =>
                Effect.sync(() => {
                  clearedCount += 1;
                }),
            }),
          );
        }).pipe(Effect.provide(racingBundleLayer));

        expect(injectedSwitch).toBe(true);
        expect(Result.isFailure(importRes)).toBe(true);
        if (Result.isFailure(importRes)) {
          expect(importRes.failure.code).toBe("git_error");
        }
        // Cleanup MUST refuse to remove the externally switched worktree, preserve the branch,
        // and NOT clear ownership!
        expect(clearedCount).toBe(0);
        expect(yield* fs.exists(allocatedPath)).toBe(true);
        expect((yield* git(allocatedPath, ["symbolic-ref", "HEAD"])).trim()).toBe(
          `refs/heads/${allocatedBranch}`,
        );
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${allocatedBranch}`])).trim()).toBe(
          exported.headSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "Round 20 Finding 3: never deletes a branch switched onto a sibling worktree and refuses to remove a detached dirty transfer worktree",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r20-f3-sibling-switch-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "f3.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const siblingWt = path.join(root, "sibling-wt");
        yield* git(dstRepo, ["worktree", "add", "-b", "sibling-base", "--", siblingWt, "main"]);

        const branchName = "feat/r20-f3-branch";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-r20-f3",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-r20-f3",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        // Detach the transfer worktree, switch siblingWt onto the released branch, and write
        // an untracked file inside the transfer worktree.
        yield* git(imported.worktreePath, ["switch", "--detach", "HEAD"]);
        yield* git(siblingWt, ["switch", branchName]);
        const userFile = path.join(imported.worktreePath, "user-untracked.txt");
        yield* fs.writeFileString(userFile, "keep me\n");

        // Cleanup expecting the original branch refuses (branch mismatch) and preserves everything.
        const removeAttachedExpect = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: branchName,
            expectedHeadSha: imported.branchHeadSha,
          }),
        );
        expect(Result.isFailure(removeAttachedExpect)).toBe(true);

        // Even detached cleanup with requireCleanWorktree: true refuses because of the untracked file,
        // and NEVER touches refs/heads/<branchName> held by siblingWt!
        const removeDetachedClean = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: null,
            expectedHeadSha: imported.branchHeadSha,
            requireCleanWorktree: true,
          }),
        );
        expect(Result.isFailure(removeDetachedClean)).toBe(true);

        expect(yield* fs.exists(imported.worktreePath)).toBe(true);
        expect(yield* fs.readFileString(userFile)).toBe("keep me\n");
        expect((yield* git(siblingWt, ["symbolic-ref", "HEAD"])).trim()).toBe(
          `refs/heads/${branchName}`,
        );
        expect((yield* git(siblingWt, ["status", "--porcelain"])).trim()).toBe("");
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          imported.branchHeadSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "Round 20 Finding 4: requireCleanWorktree: true always runs non-forced git worktree remove (protecting late file writes and unborn/deleted branch retries with zero bypass)",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const baseVcsProcess = yield* VcsProcess.VcsProcess;
        const baseBundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r20-f4-clean-no-force-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "f4.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const branchName = "feat/r20-f4-no-force";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const exported = yield* baseBundleService.exportWorkspaceBundle({
          transferId: "xfer-r20-f4",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* baseBundleService.importWorkspaceBundle({
          transferId: "xfer-r20-f4",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        // Case A: Write an untracked file in the race window AFTER git status passes and BEFORE
        // `git worktree remove` executes -> because `--force` is NOT passed, Git itself refuses!
        const observedRemoveArgs: Array<ReadonlyArray<string>> = [];
        let injectLateFile = true;
        const lateFilePath = path.join(imported.worktreePath, "late-race.txt");
        const lateRaceVcsLayer = Layer.succeed(VcsProcess.VcsProcess, {
          run: (runInput) =>
            Effect.gen(function* () {
              if (runInput.operation === "WorkspaceBundle.removeWorktree") {
                observedRemoveArgs.push(runInput.args);
                if (injectLateFile) {
                  injectLateFile = false;
                  yield* fs
                    .writeFileString(lateFilePath, "created after status\n")
                    .pipe(Effect.orDie);
                }
              }
              return yield* baseVcsProcess.run(runInput);
            }),
        });
        const lateRaceBundleLayer = Layer.fresh(WorkspaceBundle.layer).pipe(
          Layer.provide(lateRaceVcsLayer),
        );

        const lateRaceRes = yield* Effect.gen(function* () {
          const svc = yield* WorkspaceBundle.WorkspaceBundle;
          return yield* Effect.result(
            svc.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: imported.gitCommonDir,
              expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
              worktreePath: imported.worktreePath,
              expectedBranch: imported.branch,
              expectedHeadSha: imported.branchHeadSha,
              requireCleanWorktree: true,
            }),
          );
        }).pipe(Effect.provide(lateRaceBundleLayer));

        expect(Result.isFailure(lateRaceRes)).toBe(true);
        expect(observedRemoveArgs).toEqual([["worktree", "remove", "--", imported.worktreePath]]);
        expect(yield* fs.exists(lateFilePath)).toBe(true);
        expect(yield* fs.readFileString(lateFilePath)).toBe("created after status\n");

        // Case B: Even if the branch ref is externally deleted (unborn ZERO_OID HEAD) and retried,
        // there is ZERO bypass of requireCleanWorktree or expectedHeadSha!
        yield* git(dstRepo, ["update-ref", "-d", `refs/heads/${branchName}`]);
        const unbornRetryRes = yield* Effect.result(
          baseBundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
            requireCleanWorktree: true,
          }),
        );
        expect(Result.isFailure(unbornRetryRes)).toBe(true);
        expect(yield* fs.exists(lateFilePath)).toBe(true);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "Round 20 Finding 5: pruning a moved/prunable linked worktree registration on the absent old path preserves both the moved directory and refs/heads/<branch>",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r20-f5-prunable-moved-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "f5.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const branchName = "feat/r20-f5-moved";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-r20-f5",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-r20-f5",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        // Move the linked worktree directory via filesystem rename so Git marks it prunable.
        const movedPath = `${imported.worktreePath}-renamed`;
        yield* fs.rename(imported.worktreePath, movedPath);
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect(yield* fs.exists(movedPath)).toBe(true);
        const porcelainBefore = yield* git(dstRepo, ["worktree", "list", "--porcelain"]);
        expect(porcelainBefore).toContain("prunable");

        // removeWorktree on the absent old path prunes the stale registration ONLY, leaving
        // both the moved directory AND refs/heads/<branchName> completely untouched!
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
          requireCleanWorktree: true,
        });

        expect(
          yield* bundleService.findRegisteredWorktree(dstRepo, imported.worktreePath),
        ).toBeNull();
        expect(yield* fs.exists(movedPath)).toBe(true);
        expect(yield* fs.readFileString(path.join(movedPath, "file.txt"))).toBe("feature\n");
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          imported.branchHeadSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "Round 20 Finding 6: requireCleanWorktree: true catches files ignored via .git/info/exclude and refuses to delete a detached worktree",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r20-f6-ignored-exclude-",
        });
        const dstRepo = path.join(root, "dst");
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "base\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "base"]);
        const baseSha = (yield* git(dstRepo, ["rev-parse", "HEAD"])).trim();

        const repoInfo = (yield* bundleService.resolveGitCommonDirIdentity(dstRepo))!;
        const detachedWt = path.join(root, "detached-wt");
        yield* git(dstRepo, ["worktree", "add", "--detach", "--", detachedWt, baseSha]);

        // Exclude secret.local via .git/info/exclude and write that ignored file into detachedWt.
        const excludePath = path.join(repoInfo.gitCommonDir, "info", "exclude");
        yield* fs.makeDirectory(path.dirname(excludePath), { recursive: true });
        yield* fs.writeFileString(excludePath, "secret.local\n");
        const ignoredFile = path.join(detachedWt, "secret.local");
        yield* fs.writeFileString(ignoredFile, "local-credentials\n");

        const removeRes = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: repoInfo.gitCommonDir,
            expectedGitCommonDirIdentity: repoInfo.identity,
            worktreePath: detachedWt,
            expectedBranch: null,
            expectedHeadSha: baseSha,
            requireCleanWorktree: true,
          }),
        );
        expect(Result.isFailure(removeRes)).toBe(true);
        if (Result.isFailure(removeRes)) {
          expect(removeRes.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(detachedWt)).toBe(true);
        expect(yield* fs.readFileString(ignoredFile)).toBe("local-credentials\n");

        // Removing the ignored file allows clean removal to succeed.
        yield* fs.remove(ignoredFile);
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: repoInfo.gitCommonDir,
          expectedGitCommonDirIdentity: repoInfo.identity,
          worktreePath: detachedWt,
          expectedBranch: null,
          expectedHeadSha: baseSha,
          requireCleanWorktree: true,
        });
        expect(yield* fs.exists(detachedWt)).toBe(false);
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "Round 21 Finding 1: requireCleanWorktree: true catches --assume-unchanged and --skip-worktree tracked file edits hidden from git status",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r21-f1-index-flags-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "f1.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "tracked.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const branchName = "feat/r21-f1-index-flags";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "tracked.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-r21-f1",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-r21-f1",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        const trackedFile = path.join(imported.worktreePath, "tracked.txt");

        // Subcase A: --assume-unchanged hides tracked file edit from `git status --porcelain`.
        yield* git(imported.worktreePath, ["update-index", "--assume-unchanged", "tracked.txt"]);
        yield* fs.writeFileString(trackedFile, "hidden assume-unchanged edit\n");
        expect(
          yield* git(imported.worktreePath, [
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored=matching",
          ]),
        ).toBe("");

        const assumeUnchangedRes = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
            requireCleanWorktree: true,
          }),
        );
        expect(Result.isFailure(assumeUnchangedRes)).toBe(true);
        if (Result.isFailure(assumeUnchangedRes)) {
          expect(assumeUnchangedRes.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(imported.worktreePath)).toBe(true);
        expect(yield* fs.readFileString(trackedFile)).toBe("hidden assume-unchanged edit\n");
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          imported.branchHeadSha,
        );

        // Subcase B: --skip-worktree also hides tracked file edit from `git status --porcelain`.
        yield* git(imported.worktreePath, ["update-index", "--no-assume-unchanged", "tracked.txt"]);
        yield* git(imported.worktreePath, ["update-index", "--skip-worktree", "tracked.txt"]);
        yield* fs.writeFileString(trackedFile, "hidden skip-worktree edit\n");
        expect(
          yield* git(imported.worktreePath, [
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored=matching",
          ]),
        ).toBe("");

        const skipWorktreeRes = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
            requireCleanWorktree: true,
          }),
        );
        expect(Result.isFailure(skipWorktreeRes)).toBe(true);
        if (Result.isFailure(skipWorktreeRes)) {
          expect(skipWorktreeRes.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(imported.worktreePath)).toBe(true);
        expect(yield* fs.readFileString(trackedFile)).toBe("hidden skip-worktree edit\n");
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          imported.branchHeadSha,
        );

        // Clearing the flag and restoring the tracked file allows clean removal to succeed.
        yield* git(imported.worktreePath, ["update-index", "--no-skip-worktree", "tracked.txt"]);
        yield* git(imported.worktreePath, ["checkout", "--", "tracked.txt"]);
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
          requireCleanWorktree: true,
        });
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          imported.branchHeadSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "Round 21 Finding 4: requireCleanWorktree: true refuses to prune a moved/absent worktree when <wtGitDir>/index holds staged changes or assume-unchanged flags",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r21-f4-absent-staged-",
        });
        const srcRepo = path.join(root, "src");
        const dstRepo = path.join(root, "dst");
        const bundlePath = path.join(root, "f4.bundle");

        yield* fs.makeDirectory(srcRepo, { recursive: true });
        yield* git(srcRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "base\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "base"]);
        yield* git(root, ["clone", srcRepo, dstRepo]);

        const branchName = "feat/r21-f4-absent-staged";
        yield* git(srcRepo, ["checkout", "-b", branchName]);
        yield* fs.writeFileString(path.join(srcRepo, "file.txt"), "feature\n");
        yield* git(srcRepo, ["add", "-A"]);
        yield* git(srcRepo, ["commit", "-m", "feature"]);

        const exported = yield* bundleService.exportWorkspaceBundle({
          transferId: "xfer-r21-f4",
          cwd: srcRepo,
          outputPath: bundlePath,
        });
        const imported = yield* bundleService.importWorkspaceBundle({
          transferId: "xfer-r21-f4",
          repoCwd: dstRepo,
          bundlePath,
          sourceBranch: exported.branch,
          targetLabel: "boat",
        });

        const wtGitDir = (yield* git(imported.worktreePath, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const wtIndexPath = path.join(wtGitDir, "index");

        // Stage one version of file.txt, overwrite the working copy with another, then rename
        // the worktree directory outside Git so the old path is absent (prunable).
        const worktreeFile = path.join(imported.worktreePath, "file.txt");
        yield* fs.writeFileString(worktreeFile, "staged-version\n");
        yield* git(imported.worktreePath, ["add", "file.txt"]);
        yield* fs.writeFileString(worktreeFile, "working-copy-version\n");

        const movedPath = `${imported.worktreePath}-moved`;
        yield* fs.rename(imported.worktreePath, movedPath);
        expect(yield* fs.exists(imported.worktreePath)).toBe(false);
        expect(yield* fs.exists(movedPath)).toBe(true);

        // Calling removeWorktree on the absent old path with requireCleanWorktree: true MUST
        // FAIL CLOSED and preserve <wtGitDir>/index (with the staged diff), movedPath, and branch!
        const removeStagedAbsentRes = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
            requireCleanWorktree: true,
          }),
        );
        expect(Result.isFailure(removeStagedAbsentRes)).toBe(true);
        if (Result.isFailure(removeStagedAbsentRes)) {
          expect(removeStagedAbsentRes.failure.code).toBe("git_error");
        }

        // Verify <wtGitDir>/index still exists and still holds the staged diff against HEAD!
        expect(yield* fs.exists(wtIndexPath)).toBe(true);
        const stagedDiffAfter = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.verifyAbsentStagedDiff",
          command: "git",
          args: ["--git-dir", wtGitDir, "diff-index", "--cached", "HEAD", "--"],
          cwd: wtGitDir,
          env: { ...GIT_TEST_ENV, GIT_INDEX_FILE: wtIndexPath },
          timeoutMs: 15_000,
        });
        expect(stagedDiffAfter.stdout).toContain("file.txt");
        expect(
          yield* bundleService.findRegisteredWorktree(dstRepo, imported.worktreePath),
        ).not.toBeNull();
        expect(yield* fs.exists(movedPath)).toBe(true);
        expect(yield* fs.readFileString(path.join(movedPath, "file.txt"))).toBe(
          "working-copy-version\n",
        );
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          imported.branchHeadSha,
        );

        // Subcase B: Even with a clean staged diff, an absent worktree whose index marks a file
        // --assume-unchanged must also fail closed and preserve <wtGitDir>/index.
        yield* fs.rename(movedPath, imported.worktreePath);
        yield* git(imported.worktreePath, ["reset", "HEAD", "--", "file.txt"]);
        yield* git(imported.worktreePath, ["update-index", "--assume-unchanged", "file.txt"]);
        yield* fs.rename(imported.worktreePath, movedPath);

        const removeFlaggedAbsentRes = yield* Effect.result(
          bundleService.removeWorktree({
            repoCwd: dstRepo,
            expectedGitCommonDir: imported.gitCommonDir,
            expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
            worktreePath: imported.worktreePath,
            expectedBranch: imported.branch,
            expectedHeadSha: imported.branchHeadSha,
            requireCleanWorktree: true,
          }),
        );
        expect(Result.isFailure(removeFlaggedAbsentRes)).toBe(true);
        if (Result.isFailure(removeFlaggedAbsentRes)) {
          expect(removeFlaggedAbsentRes.failure.code).toBe("git_error");
        }
        expect(yield* fs.exists(wtIndexPath)).toBe(true);
        expect(
          yield* bundleService.findRegisteredWorktree(dstRepo, imported.worktreePath),
        ).not.toBeNull();

        // Once the index is clean and unflagged, pruning the moved worktree succeeds while
        // preserving movedPath and the branch.
        yield* fs.rename(movedPath, imported.worktreePath);
        yield* git(imported.worktreePath, ["update-index", "--no-assume-unchanged", "file.txt"]);
        yield* fs.rename(imported.worktreePath, movedPath);
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: imported.gitCommonDir,
          expectedGitCommonDirIdentity: imported.gitCommonDirIdentity,
          worktreePath: imported.worktreePath,
          expectedBranch: imported.branch,
          expectedHeadSha: imported.branchHeadSha,
          requireCleanWorktree: true,
        });
        expect(
          yield* bundleService.findRegisteredWorktree(dstRepo, imported.worktreePath),
        ).toBeNull();
        expect(yield* fs.exists(movedPath)).toBe(true);
        expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchName}`])).trim()).toBe(
          imported.branchHeadSha,
        );
      }).pipe(Effect.provide(makeTestLayer())),
  );

  it.effect(
    "Round 22: failing targeted removeWorktree on an absent worktree never falls back to repo-wide git worktree prune and preserves sibling worktree registrations and staged indexes",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const bundleService = yield* WorkspaceBundle.WorkspaceBundle;
        const vcsProcess = yield* VcsProcess.VcsProcess;

        const root = yield* fs.makeTempDirectoryScoped({
          prefix: "t3-wb-r22-no-prune-sibling-",
        });
        const dstRepo = path.join(root, "dst");
        yield* fs.makeDirectory(dstRepo, { recursive: true });
        yield* git(dstRepo, ["init", "-b", "main"]);
        yield* fs.writeFileString(path.join(dstRepo, "file.txt"), "base\n");
        yield* git(dstRepo, ["add", "-A"]);
        yield* git(dstRepo, ["commit", "-m", "base"]);

        const dstRepoInfo = (yield* bundleService.resolveGitCommonDirIdentity(dstRepo))!;

        // 1. Create two linked worktrees A and B in the same destination repository.
        const wtAPath = path.join(root, "wt-a");
        const wtBPath = path.join(root, "wt-b");
        const branchA = "feat/r22-wt-a";
        const branchB = "feat/r22-wt-b";
        yield* git(dstRepo, ["worktree", "add", "-b", branchA, wtAPath, "HEAD"]);
        yield* git(dstRepo, ["worktree", "add", "-b", branchB, wtBPath, "HEAD"]);

        const branchASha = (yield* git(dstRepo, ["rev-parse", `refs/heads/${branchA}`])).trim();
        const branchBSha = (yield* git(dstRepo, ["rev-parse", `refs/heads/${branchB}`])).trim();
        const wtARealPath = yield* fs.realPath(wtAPath);
        const wtBRealPath = yield* fs.realPath(wtBPath);
        const wtAGitDir = (yield* git(wtAPath, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const wtBGitDir = (yield* git(wtBPath, [
          "rev-parse",
          "--path-format=absolute",
          "--git-dir",
        ])).trim();
        const wtBIndexPath = path.join(wtBGitDir, "index");

        // 2. In sibling B, stage one version of a tracked file and overwrite the working copy
        //    with a different version.
        const wtBFile = path.join(wtBPath, "file.txt");
        yield* fs.writeFileString(wtBFile, "sibling-b-staged\n");
        yield* git(wtBPath, ["add", "file.txt"]);
        yield* fs.writeFileString(wtBFile, "sibling-b-working-copy\n");

        // 3. Rename both worktree directories A and B outside Git so both paths are absent
        //    on disk, then make A's administrative gitdir read-only (0555) so targeted
        //    `git worktree remove` for A fails.
        const wtAMovedPath = `${wtAPath}-moved`;
        const wtBMovedPath = `${wtBPath}-moved`;
        yield* fs.rename(wtAPath, wtAMovedPath);
        yield* fs.rename(wtBPath, wtBMovedPath);
        expect(yield* fs.exists(wtAPath)).toBe(false);
        expect(yield* fs.exists(wtBPath)).toBe(false);

        yield* fs.chmod(wtAGitDir, 0o555);
        yield* Effect.gen(function* () {
          // 4. Call WorkspaceBundle.removeWorktree for A with requireCleanWorktree: true.
          const removeARes = yield* Effect.result(
            bundleService.removeWorktree({
              repoCwd: dstRepo,
              expectedGitCommonDir: dstRepoInfo.gitCommonDir,
              expectedGitCommonDirIdentity: dstRepoInfo.identity,
              worktreePath: wtAPath,
              expectedBranch: branchA,
              expectedHeadSha: branchASha,
              requireCleanWorktree: true,
            }),
          );

          // 5. Assert removeWorktree fails with git_error, preserving A's registration for retry,
          //    AND sibling B remains registered in `git worktree list`, with B's administrative
          //    directory + <wtBGitDir>/index (including B's staged diff) completely intact!
          expect(Result.isFailure(removeARes)).toBe(true);
          if (Result.isFailure(removeARes)) {
            expect(removeARes.failure.code).toBe("git_error");
          }

          const worktreeList = yield* git(dstRepo, ["worktree", "list", "--porcelain"]);
          expect(worktreeList).toContain(`worktree ${wtARealPath}`);
          expect(worktreeList).toContain(`worktree ${wtBRealPath}`);
          expect(yield* bundleService.findRegisteredWorktree(dstRepo, wtAPath)).not.toBeNull();
          expect(yield* bundleService.findRegisteredWorktree(dstRepo, wtBPath)).not.toBeNull();

          expect(yield* fs.exists(wtBGitDir)).toBe(true);
          expect(yield* fs.exists(wtBIndexPath)).toBe(true);
          const diffIndexB = yield* vcsProcess.run({
            operation: "WorkspaceBundle.test.verifySiblingBStagedDiff",
            command: "git",
            args: ["--git-dir", wtBGitDir, "diff-index", "--quiet", "--cached", "HEAD", "--"],
            cwd: dstRepo,
            env: GIT_TEST_ENV,
            allowNonZeroExit: true,
            timeoutMs: 15_000,
          });
          expect(diffIndexB.exitCode).toBe(1);
          expect(yield* fs.readFileString(path.join(wtBMovedPath, "file.txt"))).toBe(
            "sibling-b-working-copy\n",
          );
          expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchA}`])).trim()).toBe(
            branchASha,
          );
          expect((yield* git(dstRepo, ["rev-parse", `refs/heads/${branchB}`])).trim()).toBe(
            branchBSha,
          );
        }).pipe(Effect.ensuring(fs.chmod(wtAGitDir, 0o755).pipe(Effect.ignore)));

        // After restoring 0755 on A's admin gitdir, retrying targeted removeWorktree for A succeeds
        // and removes ONLY A's stale registration while sibling B and its staged index stay intact.
        yield* bundleService.removeWorktree({
          repoCwd: dstRepo,
          expectedGitCommonDir: dstRepoInfo.gitCommonDir,
          expectedGitCommonDirIdentity: dstRepoInfo.identity,
          worktreePath: wtAPath,
          expectedBranch: branchA,
          expectedHeadSha: branchASha,
          requireCleanWorktree: true,
        });
        expect(yield* bundleService.findRegisteredWorktree(dstRepo, wtAPath)).toBeNull();
        expect(yield* bundleService.findRegisteredWorktree(dstRepo, wtBPath)).not.toBeNull();
        expect(yield* fs.exists(wtBIndexPath)).toBe(true);
        const diffIndexBAfterRetry = yield* vcsProcess.run({
          operation: "WorkspaceBundle.test.verifySiblingBStagedDiffAfterRetry",
          command: "git",
          args: ["--git-dir", wtBGitDir, "diff-index", "--quiet", "--cached", "HEAD", "--"],
          cwd: dstRepo,
          env: GIT_TEST_ENV,
          allowNonZeroExit: true,
          timeoutMs: 15_000,
        });
        expect(diffIndexBAfterRetry.exitCode).toBe(1);
      }).pipe(Effect.provide(makeTestLayer())),
  );
});
