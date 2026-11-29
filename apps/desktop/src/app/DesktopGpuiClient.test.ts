import * as NodeServices from "@effect/platform-node/NodeServices";
import { assert, it } from "@effect/vitest";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Path from "effect/Path";
import * as Ref from "effect/Ref";
import * as Sink from "effect/Sink";
import * as Stream from "effect/Stream";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

import * as HostProcess from "@t3tools/shared/HostProcess";

import * as DesktopBackendPool from "../backend/DesktopBackendPool.ts";
import * as DesktopLocalEnvironmentAuth from "../backend/DesktopLocalEnvironmentAuth.ts";
import * as DesktopWindow from "../window/DesktopWindow.ts";
import * as DesktopAssets from "./DesktopAssets.ts";
import * as DesktopEnvironment from "./DesktopEnvironment.ts";
import * as DesktopGpuiClient from "./DesktopGpuiClient.ts";
import * as DesktopState from "./DesktopState.ts";

it("parses opt-in GPUI CLI flags and environment variables", () => {
  assert.deepStrictEqual(DesktopGpuiClient.parseGpuiLaunchFlags([], {}), {
    enabled: false,
    threadId: undefined,
  });
  assert.deepStrictEqual(
    DesktopGpuiClient.parseGpuiLaunchFlags(["--gpui-chat", "--gpui-thread=thread-42"], {}),
    {
      enabled: true,
      threadId: "thread-42",
    },
  );
  assert.deepStrictEqual(
    DesktopGpuiClient.parseGpuiLaunchFlags(["--gpui-thread", "thread-99"], {
      SAIL_GPUI_CHAT: "1",
    }),
    {
      enabled: true,
      threadId: "thread-99",
    },
  );
});

it.layer(NodeServices.layer)("DesktopGpuiClient", (it) => {
  it.effect(
    "launches bundled sail-client against the single supervised backend and keeps Electron active on crash",
    () =>
      Effect.gen(function* () {
        const fs = yield* FileSystem.FileSystem;
        const path = yield* Path.Path;
        const tmp = yield* fs.makeTempDirectoryScoped({ prefix: "sail-gpui-client-test-" });
        const fakeBinary = path.join(tmp, "sail-client");
        yield* fs.writeFileString(fakeBinary, "#!/bin/sh\nexit 0\n");

        const exitDeferred = yield* Deferred.make<number>();
        const activatedDeferred = yield* Deferred.make<void>();
        const spawned: Array<{
          readonly command: string;
          readonly args: ReadonlyArray<string>;
          readonly env: Record<string, string> | undefined;
        }> = [];
        let activatedCount = 0;
        let backendStopped = false;

        const spawner = ChildProcessSpawner.make((command) => {
          if (!ChildProcess.isStandardCommand(command)) {
            return Effect.die("expected standard command");
          }
          spawned.push({
            command: command.command,
            args: command.args.map(String),
            env: command.options.env as Record<string, string> | undefined,
          });
          return Effect.succeed(
            ChildProcessSpawner.makeHandle({
              pid: ChildProcessSpawner.ProcessId(4242),
              exitCode: Deferred.await(exitDeferred).pipe(Effect.map(ChildProcessSpawner.ExitCode)),
              isRunning: Deferred.isDone(exitDeferred).pipe(Effect.map((done) => !done)),
              kill: () => Deferred.succeed(exitDeferred, 0).pipe(Effect.asVoid),
              unref: Effect.succeed(Effect.void),
              stdin: Sink.drain,
              stdout: Stream.empty,
              stderr: Stream.empty,
              all: Stream.empty,
              getInputFd: () => Sink.drain,
              getOutputFd: () => Stream.empty,
            }),
          );
        });

        const quitting = yield* Ref.make(false);
        const testLayer = DesktopGpuiClient.layer.pipe(
          Layer.provide(Layer.succeed(ChildProcessSpawner.ChildProcessSpawner, spawner)),
          Layer.provide(
            Layer.succeed(DesktopAssets.DesktopAssets, {
              iconPaths: Effect.succeed({
                ico: Option.none(),
                icns: Option.none(),
                png: Option.none(),
              }),
              resolveResourcePath: (fileName) =>
                Effect.succeed(
                  fileName === path.join("sail-client", "sail-client")
                    ? Option.some(fakeBinary)
                    : Option.none(),
                ),
            }),
          ),
          Layer.provide(
            Layer.succeed(DesktopEnvironment.DesktopEnvironment, {
              platform: "darwin",
              isPackaged: true,
              rootDir: tmp,
            } as unknown as DesktopEnvironment.DesktopEnvironment["Service"]),
          ),
          Layer.provide(
            Layer.succeed(DesktopBackendPool.DesktopBackendPool, {
              primary: Effect.succeed({
                waitForReady: () => Effect.succeed(true),
                currentConfig: Effect.succeedSome({
                  httpBaseUrl: new URL("http://127.0.0.1:3773/"),
                }),
                stop: () =>
                  Effect.sync(() => {
                    backendStopped = true;
                  }),
              }),
            } as unknown as DesktopBackendPool.DesktopBackendPool["Service"]),
          ),
          Layer.provide(
            Layer.succeed(DesktopLocalEnvironmentAuth.DesktopLocalEnvironmentAuth, {
              getBearerToken: Effect.succeed("secret-bearer-token"),
            }),
          ),
          Layer.provide(
            Layer.succeed(DesktopState.DesktopState, {
              quitting,
            } as unknown as DesktopState.DesktopState["Service"]),
          ),
          Layer.provide(
            Layer.succeed(DesktopWindow.DesktopWindow, {
              activate: Effect.gen(function* () {
                activatedCount += 1;
                yield* Deferred.succeed(activatedDeferred, undefined);
              }),
            } as unknown as DesktopWindow.DesktopWindow["Service"]),
          ),
          Layer.provide(Layer.succeed(HostProcess.Environment, {})),
        );

        yield* Effect.gen(function* () {
          const client = yield* DesktopGpuiClient.DesktopGpuiClient;
          const opened = yield* client.open({ threadId: "thread-abc" });
          assert.equal(opened.pid, 4242);
          assert.equal(spawned.length, 1);
          assert.equal(spawned[0]!.command, fakeBinary);
          assert.deepStrictEqual(spawned[0]!.args, [
            "--server",
            "http://127.0.0.1:3773/",
            "--incumbent",
            "http://127.0.0.1:3773/",
            "--thread",
            "thread-abc",
          ]);
          // Token passes through env, never argv.
          assert.equal(spawned[0]!.env?.SAIL_ACCESS_TOKEN, "secret-bearer-token");
          assert.isFalse(spawned[0]!.args.includes("secret-bearer-token"));
          assert.isTrue(yield* client.isRunning);

          // Simulate SIGKILL / crash of GPUI child (Lane 6).
          yield* Deferred.succeed(exitDeferred, 137);
          yield* Deferred.await(activatedDeferred);

          assert.isFalse(yield* client.isRunning);
          assert.isFalse(backendStopped);
          assert.equal(activatedCount, 1);
        }).pipe(Effect.provide(testLayer));
      }),
  );
});
