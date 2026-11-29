import * as Context from "effect/Context";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Path from "effect/Path";
import * as Ref from "effect/Ref";
import * as Schema from "effect/Schema";
import * as Scope from "effect/Scope";
import * as Semaphore from "effect/Semaphore";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

import * as HostProcess from "@t3tools/shared/HostProcess";

import * as DesktopBackendPool from "../backend/DesktopBackendPool.ts";
import * as DesktopLocalEnvironmentAuth from "../backend/DesktopLocalEnvironmentAuth.ts";
import * as DesktopAppSettings from "../settings/DesktopAppSettings.ts";
import * as DesktopWindow from "../window/DesktopWindow.ts";
import * as DesktopAssets from "./DesktopAssets.ts";
import * as DesktopEnvironment from "./DesktopEnvironment.ts";
import { makeComponentLogger } from "./DesktopObservability.ts";
import * as DesktopState from "./DesktopState.ts";

export interface GpuiClientLaunchOptions {
  readonly threadId?: string | undefined;
}

export interface ParsedGpuiLaunchFlags {
  readonly enabled: boolean;
  readonly threadId: string | undefined;
}

export function parseGpuiLaunchFlags(
  argv: ReadonlyArray<string>,
  env: Readonly<Record<string, string | undefined>>,
): ParsedGpuiLaunchFlags {
  const envEnabled = env.SAIL_GPUI_CHAT === "1" || env.SAIL_GPUI_CHAT === "true";
  let enabled = envEnabled;
  let threadId = env.SAIL_GPUI_THREAD_ID?.trim() || undefined;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (arg === "--gpui-chat") {
      enabled = true;
      continue;
    }
    if (arg.startsWith("--gpui-thread=")) {
      const value = arg.slice("--gpui-thread=".length).trim();
      if (value.length > 0) threadId = value;
      continue;
    }
    if (arg === "--gpui-thread" && i + 1 < argv.length) {
      const value = argv[i + 1]!.trim();
      if (value.length > 0) threadId = value;
      i += 1;
    }
  }

  return { enabled, threadId };
}

export class DesktopGpuiClientUnavailableError extends Schema.TaggedError<DesktopGpuiClientUnavailableError>()(
  "DesktopGpuiClientUnavailableError",
  {
    reason: Schema.String,
  },
) {
  override get message(): string {
    return `GPUI chat preview is unavailable: ${this.reason}`;
  }
}

export class DesktopGpuiClientLaunchError extends Schema.TaggedError<DesktopGpuiClientLaunchError>()(
  "DesktopGpuiClientLaunchError",
  {
    executablePath: Schema.String,
    cause: Schema.Defect(),
  },
) {
  override get message(): string {
    return `Failed to launch GPUI chat preview (${this.executablePath}).`;
  }
}

export const DesktopGpuiClientError = Schema.Union([
  DesktopGpuiClientUnavailableError,
  DesktopGpuiClientLaunchError,
]);
export type DesktopGpuiClientError = typeof DesktopGpuiClientError.Type;

export class DesktopGpuiClient extends Context.Service<
  DesktopGpuiClient,
  {
    readonly open: (
      options?: GpuiClientLaunchOptions,
    ) => Effect.Effect<{ readonly pid: number }, DesktopGpuiClientError>;
    readonly isRunning: Effect.Effect<boolean>;
    readonly stop: Effect.Effect<void>;
  }
>()("@t3tools/desktop/app/DesktopGpuiClient") {}

const { logInfo, logWarning } = makeComponentLogger("desktop-gpui-client");

const BACKEND_READY_TIMEOUT = Duration.seconds(30);

interface TrackedGpuiProcess {
  readonly pid: number;
  readonly handle: ChildProcessSpawner.ChildProcessHandle;
  readonly scope: Scope.Closeable;
}

/** @public */
export const make = Effect.gen(function* () {
  const environment = yield* DesktopEnvironment.DesktopEnvironment;
  const appSettings = yield* DesktopAppSettings.DesktopAppSettings;
  const assets = yield* DesktopAssets.DesktopAssets;
  const fs = yield* FileSystem.FileSystem;
  const path = yield* Path.Path;
  const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
  const backendPool = yield* DesktopBackendPool.DesktopBackendPool;
  const localAuth = yield* DesktopLocalEnvironmentAuth.DesktopLocalEnvironmentAuth;
  const desktopState = yield* DesktopState.DesktopState;
  const desktopWindow = yield* DesktopWindow.DesktopWindow;
  const env = yield* HostProcess.Environment;
  const activeRef = yield* Ref.make<Option.Option<TrackedGpuiProcess>>(Option.none());
  const lifecycleLock = yield* Semaphore.make(1);

  const resolveExecutablePath = Effect.fn("desktop.gpuiClient.resolveExecutablePath")(function* () {
    const explicit = env.SAIL_GPUI_CLIENT_PATH?.trim();
    if (explicit && explicit.length > 0) {
      if (yield* fs.exists(explicit).pipe(Effect.orElseSucceed(() => false))) {
        return Option.some(explicit);
      }
      return Option.none<string>();
    }

    const executableName = environment.platform === "win32" ? "sail-client.exe" : "sail-client";
    const bundled = yield* assets
      .resolveResourcePath(path.join("sail-client", executableName))
      .pipe(Effect.orElseSucceed(() => Option.none<string>()));
    if (Option.isSome(bundled)) {
      return bundled;
    }

    if (!environment.isPackaged) {
      for (const profile of ["release", "debug"] as const) {
        const devCandidate = path.join(
          environment.rootDir,
          "native/sail-client/target",
          profile,
          executableName,
        );
        if (yield* fs.exists(devCandidate).pipe(Effect.orElseSucceed(() => false))) {
          return Option.some(devCandidate);
        }
      }
    }

    return Option.none<string>();
  });

  const stopTracked = Effect.fn("desktop.gpuiClient.stopTracked")(function* () {
    yield* lifecycleLock.withPermits(1)(
      Effect.gen(function* () {
        const current = yield* Ref.getAndSet(activeRef, Option.none());
        if (Option.isNone(current)) return;
        yield* current.value.handle.kill({ killSignal: "SIGTERM" }).pipe(Effect.ignore);
        yield* Scope.close(current.value.scope, Exit.void).pipe(Effect.ignore);
      }),
    );
  });

  const open = Effect.fn("desktop.gpuiClient.open")(function* (
    options?: GpuiClientLaunchOptions,
  ): Effect.fn.Return<{ readonly pid: number }, DesktopGpuiClientError> {
    return yield* lifecycleLock.withPermits(1)(
      Effect.gen(function* () {
        if (yield* Ref.get(desktopState.quitting)) {
          return yield* new DesktopGpuiClientUnavailableError({
            reason: "Sail is shutting down.",
          });
        }

        const existing = yield* Ref.get(activeRef);
        if (Option.isSome(existing)) {
          if (yield* existing.value.handle.isRunning.pipe(Effect.orElseSucceed(() => false))) {
            return { pid: existing.value.pid };
          }
          yield* Ref.set(activeRef, Option.none());
          yield* Scope.close(existing.value.scope, Exit.void).pipe(Effect.ignore);
        }

        const settings = yield* appSettings.get;
        if (!settings.localEnvironmentEnabled) {
          return yield* new DesktopGpuiClientUnavailableError({
            reason: "The local Sail environment is disabled.",
          });
        }

        const executable = yield* resolveExecutablePath();
        if (Option.isNone(executable)) {
          return yield* new DesktopGpuiClientUnavailableError({
            reason: "The bundled sail-client binary was not found.",
          });
        }

        const primaryBackend = yield* backendPool.primary;
        const ready = yield* primaryBackend
          .waitForReady(BACKEND_READY_TIMEOUT)
          .pipe(Effect.orElseSucceed(() => false));
        if (!ready) {
          return yield* new DesktopGpuiClientUnavailableError({
            reason: "The local Sail backend is not ready.",
          });
        }

        const configOption = yield* primaryBackend.currentConfig;
        if (Option.isNone(configOption)) {
          return yield* new DesktopGpuiClientUnavailableError({
            reason: "The local Sail backend is not configured.",
          });
        }

        const serverUrl = configOption.value.httpBaseUrl.href;
        const bearerToken = yield* localAuth.getBearerToken.pipe(
          Effect.mapError(
            (error) =>
              new DesktopGpuiClientUnavailableError({
                reason: error.message,
              }),
          ),
        );

        // Re-check shutdown after awaiting backend readiness and auth bootstrap so we never spawn an orphan.
        if (yield* Ref.get(desktopState.quitting)) {
          return yield* new DesktopGpuiClientUnavailableError({
            reason: "Sail is shutting down.",
          });
        }

        const args = ["--server", serverUrl, "--incumbent", serverUrl];
        const threadId = options?.threadId?.trim();
        if (threadId && threadId.length > 0) {
          args.push("--thread", threadId);
        }

        const childScope = yield* Scope.make();
        const handle = yield* spawner
          .spawn(
            ChildProcess.make(executable.value, args, {
              env: {
                ...env,
                SAIL_ACCESS_TOKEN: bearerToken,
              },
              stdout: "ignore",
              stderr: "ignore",
              shell: false,
            }),
          )
          .pipe(
            Scope.provide(childScope),
            Effect.onError(() => Scope.close(childScope, Exit.void).pipe(Effect.ignore)),
            Effect.mapError(
              (cause) =>
                new DesktopGpuiClientLaunchError({
                  executablePath: executable.value,
                  cause,
                }),
            ),
          );

        const pid = Number(handle.pid);
        const tracked: TrackedGpuiProcess = { pid, handle, scope: childScope };
        yield* Ref.set(activeRef, Option.some(tracked));
        yield* logInfo("launched opt-in GPUI chat client", {
          pid,
          serverUrl,
          ...(threadId ? { threadId } : {}),
        });

        // Keep Electron and its single supervised backend alive if the GPUI process exits or is killed.
        yield* Effect.forkDetach(
          handle.exitCode.pipe(
            Effect.tap((exitCode) =>
              Effect.gen(function* () {
                yield* Ref.update(activeRef, (current) =>
                  Option.isSome(current) && current.value.pid === pid ? Option.none() : current,
                );
                yield* Scope.close(childScope, Exit.void).pipe(Effect.ignore);
                const code = Number(exitCode);
                const quitting = yield* Ref.get(desktopState.quitting);
                if (code === 0 || quitting) {
                  yield* logInfo("opt-in GPUI chat client exited", { pid, exitCode: code });
                  return;
                }
                yield* logWarning(
                  "opt-in GPUI chat client stopped unexpectedly; keeping Electron supervisor active",
                  { pid, exitCode: code },
                );
                yield* desktopWindow.activate.pipe(Effect.ignore);
              }),
            ),
            Effect.ignore,
          ),
        );

        return { pid };
      }),
    );
  });

  const isRunning = Effect.gen(function* () {
    const current = yield* Ref.get(activeRef);
    if (Option.isNone(current)) return false;
    return yield* current.value.handle.isRunning.pipe(Effect.orElseSucceed(() => false));
  });

  return DesktopGpuiClient.of({
    open,
    isRunning,
    stop: stopTracked(),
  });
});

export const layer = Layer.effect(DesktopGpuiClient, make);
