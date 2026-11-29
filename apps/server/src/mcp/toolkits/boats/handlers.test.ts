import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { expect, it } from "@effect/vitest";
import {
  type AuthMcpClientAccess,
  EnvironmentId,
  IsoDateTime,
  type ModelSelection,
  type OrchestrationV2ThreadShell,
  ProjectId,
  ProviderDriverKind,
  ProviderInstanceId,
  type ProviderInteractionMode,
  type RuntimeMode,
  SessionTransferError,
  SessionTransferId,
  type SessionTransferPreflightInput,
  type SessionTransferPreflightResult,
  type SessionTransferRecord,
  type SessionTransferStartInput,
  ThreadId,
  TrimmedNonEmptyString,
} from "@t3tools/contracts";
import * as Context from "effect/Context";
import * as DateTime from "effect/DateTime";
import * as Digest from "effect/crypto/Digest";
import * as Effect from "effect/Effect";
import * as Hex from "effect/encoding/Hex";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Stream from "effect/Stream";
import { Tool } from "effect/ai";

import * as BoatSupervisor from "../../../boat/BoatSupervisor.ts";
import * as SessionTransferCoordinator from "../../../boat/SessionTransferCoordinator.ts";
import * as ServerEnvironment from "../../../environment/ServerEnvironment.ts";
import * as ProjectionStoreV2 from "../../../orchestration-v2/ProjectionStore.ts";
import * as SessionTransferEndpointService from "../../../orchestration-v2/SessionTransferEndpointService.ts";
import * as ThreadManagement from "../../../orchestration-v2/ThreadManagementService.ts";
import * as SessionTransferRepository from "../../../persistence/SessionTransferRepository.ts";
import * as SqlitePersistence from "../../../persistence/Sqlite.ts";
import * as ProjectService from "../../../project/ProjectService.ts";
import * as RepositoryIdentityResolver from "../../../project/RepositoryIdentityResolver.ts";
import * as ProviderRegistry from "../../../provider/ProviderRegistry.ts";
import * as McpInvocationContext from "../../McpInvocationContext.ts";
import * as McpToolAccess from "../../McpToolAccess.ts";
import { liveThreadShell } from "../../McpToolAccess.testkit.ts";
import * as BoatsHandlers from "./handlers.ts";
import { BoatsToolkit } from "./tools.ts";

const LOCAL_ENV_ID = EnvironmentId.make("env-local-mcp");
const BOAT_ENV_ID = EnvironmentId.make("env-boat-mcp");
const LOCAL_PROJECT_ID = ProjectId.make("proj-local-mcp");
const BOAT_PROJECT_ID = ProjectId.make("proj-boat-mcp");
const CALLER_THREAD_ID = ThreadId.make("thread-caller-mcp");
const FULL_ACCESS_THREAD_ID = ThreadId.make("thread-full-access-mcp");
const SUPERVISED_PLAN_THREAD_ID = ThreadId.make("thread-supervised-plan-mcp");
const BOAT_THREAD_ID = ThreadId.make("thread-boat-mcp");
const NOW_ISO = IsoDateTime.make("2026-11-28T05:00:00.000Z");

const CLAUDE_MODEL: ModelSelection = {
  instanceId: ProviderInstanceId.make("claudeAgent"),
  model: TrimmedNonEmptyString.make("claude-sonnet-4-6"),
};

const CODEX_MODEL: ModelSelection = {
  instanceId: ProviderInstanceId.make("codex"),
  model: TrimmedNonEmptyString.make("gpt-5.4"),
};

function makeReadyPreflight(
  overrides: Partial<SessionTransferPreflightResult> = {},
): SessionTransferPreflightResult {
  return {
    ready: true,
    warnings: [],
    needsProjectSelection: false,
    candidateProjects: [],
    needsCloneDestination: false,
    needsModelSelection: false,
    availableModels: [
      {
        instanceId: CLAUDE_MODEL.instanceId,
        driverKind: ProviderDriverKind.make("claudeAgent"),
        model: CLAUDE_MODEL.model,
      },
      {
        instanceId: CODEX_MODEL.instanceId,
        driverKind: ProviderDriverKind.make("codex"),
        model: CODEX_MODEL.model,
      },
    ],
    needsRunningConfirmation: false,
    unsupportedReason: null,
    resolvedTargetProjectId: BOAT_PROJECT_ID,
    resolvedModelSelection: CLAUDE_MODEL,
    willAutoCloneProject: false,
    ...overrides,
  };
}

function makeTransferRecord(input: SessionTransferStartInput, seq: number): SessionTransferRecord {
  const transferId = input.transferId ?? SessionTransferId.make(`tx-gen-${seq}`);
  return {
    transferId,
    direction: input.direction,
    sourceEnvironmentId: input.sourceEnvironmentId,
    sourceEnvironmentName: TrimmedNonEmptyString.make(
      input.direction === "local_to_boat" ? "Local Mac" : "dev-boat",
    ),
    sourceMachineId:
      input.direction === "boat_to_local" ? TrimmedNonEmptyString.make("machine-1") : null,
    sourceProjectId: input.direction === "local_to_boat" ? LOCAL_PROJECT_ID : BOAT_PROJECT_ID,
    sourceThreadId: input.sourceThreadId,
    destinationEnvironmentId:
      input.direction === "local_to_boat"
        ? input.target.kind === "boat"
          ? (input.target.environmentId ?? BOAT_ENV_ID)
          : BOAT_ENV_ID
        : LOCAL_ENV_ID,
    destinationEnvironmentName: TrimmedNonEmptyString.make(
      input.direction === "local_to_boat" ? "dev-boat" : "Local Mac",
    ),
    destinationMachineId:
      input.target.kind === "boat" ? TrimmedNonEmptyString.make(input.target.machineId) : null,
    destinationProjectId: input.targetProjectId ?? null,
    destinationThreadId: null,
    phase: "queued",
    phaseDetail: "Queued transfer...",
    sourceWasRunning: input.confirmedRunningPause === true,
    autoResume: input.autoResume ?? true,
    hadPendingRuntimeRequest: false,
    destinationBranch: null,
    destinationWorktreePath: null,
    modelSelectionOverride: input.modelSelectionOverride ?? null,
    cloneDestinationPath: input.cloneDestinationPath ?? null,
    warnings: [],
    errorMessage: null,
    createdAt: NOW_ISO,
    updatedAt: NOW_ISO,
    completedAt: null,
  };
}

interface BoatsHarness {
  readonly preflightCalls: Array<SessionTransferPreflightInput>;
  readonly startCalls: Array<SessionTransferStartInput>;
  readonly cancelCalls: Array<SessionTransferId>;
  readonly records: Map<SessionTransferId, SessionTransferRecord>;
  readonly call: <A = unknown>(
    toolName: "t3_boats_read" | "t3_session_transfer",
    params: Record<string, unknown>,
  ) => Effect.Effect<{ readonly isFailure: boolean; readonly result: A }>;
}

function makeBoatsHarness(options?: {
  readonly preflightHandler?: (
    input: SessionTransferPreflightInput,
  ) => Effect.Effect<SessionTransferPreflightResult, SessionTransferError>;
  readonly startHandler?: (
    input: SessionTransferStartInput,
  ) => Effect.Effect<SessionTransferRecord, SessionTransferError>;
  readonly clientAccess?: AuthMcpClientAccess;
  readonly callerRuntimeMode?: RuntimeMode;
  readonly callerInteractionMode?: ProviderInteractionMode;
  readonly runtimeModeCeiling?: RuntimeMode;
  readonly extraThreads?: ReadonlyMap<ThreadId, OrchestrationV2ThreadShell>;
  readonly initialRecords?: ReadonlyArray<SessionTransferRecord>;
  readonly requestNamespace?: string;
}): Effect.Effect<BoatsHarness> {
  return Effect.gen(function* () {
    const preflightCalls: Array<SessionTransferPreflightInput> = [];
    const startCalls: Array<SessionTransferStartInput> = [];
    const cancelCalls: Array<SessionTransferId> = [];
    const records = new Map<SessionTransferId, SessionTransferRecord>();
    for (const initial of options?.initialRecords ?? []) {
      records.set(initial.transferId, initial);
    }
    let seq = 0;

    const threads = new Map<ThreadId, OrchestrationV2ThreadShell>([
      [
        CALLER_THREAD_ID,
        liveThreadShell(CALLER_THREAD_ID, {
          ...(options?.callerRuntimeMode !== undefined
            ? { runtimeMode: options.callerRuntimeMode }
            : {}),
          ...(options?.callerInteractionMode !== undefined
            ? { interactionMode: options.callerInteractionMode }
            : {}),
        }),
      ],
      [
        FULL_ACCESS_THREAD_ID,
        liveThreadShell(FULL_ACCESS_THREAD_ID, {
          runtimeMode: "full-access",
          interactionMode: "default",
        }),
      ],
      [
        SUPERVISED_PLAN_THREAD_ID,
        liveThreadShell(SUPERVISED_PLAN_THREAD_ID, {
          runtimeMode: "approval-required",
          interactionMode: "plan",
        }),
      ],
      ...(options?.extraThreads ?? []),
    ]);

    const invocationScope: McpInvocationContext.McpInvocationScope = {
      environmentId: LOCAL_ENV_ID,
      requestNamespace: options?.requestNamespace ?? "provider:session-boats-test",
      ...(options?.runtimeModeCeiling !== undefined
        ? { runtimeModeCeiling: options.runtimeModeCeiling }
        : {}),
      thread:
        options?.clientAccess === undefined
          ? {
              threadId: CALLER_THREAD_ID,
              providerSessionId: "provider:session-boats-test",
              providerInstanceId: CODEX_MODEL.instanceId,
            }
          : undefined,
      client:
        options?.clientAccess !== undefined
          ? {
              sessionId: "client-session-1",
              label: "MCP Test Client",
              access: options.clientAccess,
            }
          : undefined,
      capabilities: new Set(["orchestration"] as const),
      issuedAt: 1,
    };

    const dependencies = Layer.mergeAll(
      Layer.succeed(McpInvocationContext.McpInvocationContext, invocationScope),
      Layer.mock(ThreadManagement.ThreadManagementService)({
        getThreadShell: (threadId) => Effect.succeed(threads.get(threadId) ?? null),
      }),
      Layer.mock(ServerEnvironment.ServerEnvironment)({
        getDescriptor: Effect.succeed({
          environmentId: LOCAL_ENV_ID,
          label: "Local Mac",
          platform: { os: "darwin", arch: "arm64" },
          serverVersion: "0.0.0-test",
        } as never),
      }),
      Layer.mock(BoatSupervisor.BoatSupervisor)({
        invoke: () =>
          Effect.succeed({ data: { machines: [{ id: "machine-1", name: "dev-boat" }] } }),
      }),
      Layer.mock(SessionTransferCoordinator.SessionTransferCoordinator)({
        preflight: (input) => {
          preflightCalls.push(input);
          if (options?.preflightHandler !== undefined) {
            return options.preflightHandler(input);
          }
          return Effect.succeed(
            makeReadyPreflight({
              resolvedTargetProjectId:
                input.direction === "local_to_boat" ? BOAT_PROJECT_ID : LOCAL_PROJECT_ID,
            }),
          );
        },
        start: (input) => {
          startCalls.push(input);
          if (options?.startHandler !== undefined) {
            return options.startHandler(input);
          }
          if (input.transferId !== undefined) {
            const existing = records.get(input.transferId);
            if (existing !== undefined) {
              return Effect.succeed(existing);
            }
          }
          seq += 1;
          const record = makeTransferRecord(input, seq);
          records.set(record.transferId, record);
          return Effect.succeed(record);
        },
        cancel: (input) => {
          cancelCalls.push(input.transferId);
          const existing = records.get(input.transferId);
          if (existing === undefined) {
            return Effect.fail(
              new SessionTransferError({
                code: "not_found",
                message: `Transfer ${input.transferId} was not found.`,
                transferId: input.transferId,
              }),
            );
          }
          const updated: SessionTransferRecord = {
            ...existing,
            phase: "cancelled",
            completedAt: NOW_ISO,
          };
          records.set(updated.transferId, updated);
          return Effect.succeed(updated);
        },
        get: (transferId) => Effect.succeed(Option.fromNullishOr(records.get(transferId))),
        list: (input) =>
          Effect.succeed({
            transfers: [...records.values()].filter((record) =>
              input.activeOnly
                ? record.phase !== "completed" &&
                  record.phase !== "failed" &&
                  record.phase !== "cancelled"
                : true,
            ),
          }),
      }),
      NodeServices.layer,
      NodeCrypto.layer,
    );

    const toolkit = yield* BoatsToolkit.pipe(
      Effect.provide(
        McpToolAccess.HandlersLayer.layer(BoatsHandlers.layer).pipe(Layer.provide(dependencies)),
      ),
    );

    return {
      preflightCalls,
      startCalls,
      cancelCalls,
      records,
      call: <A = unknown>(
        toolName: "t3_boats_read" | "t3_session_transfer",
        params: Record<string, unknown>,
      ) =>
        toolkit.handle(toolName as never, params as never).pipe(
          Stream.unwrap,
          Stream.runCollect,
          Effect.orDie,
          Effect.provide(dependencies),
          Effect.map((results) => {
            const first = results[0];
            if (first === undefined) {
              throw new Error(`No handler result returned for ${toolName}`);
            }
            return {
              isFailure: first.isFailure,
              result: first.result as A,
            };
          }),
        ),
    };
  });
}

it.effect("transfers a local thread to a Boat machine via t3_session_transfer", () =>
  Effect.gen(function* () {
    const harness = yield* makeBoatsHarness();

    const response = yield* harness.call<{
      readonly transferId: SessionTransferId;
      readonly status: string;
      readonly transfer: SessionTransferRecord;
      readonly replayed: boolean;
    }>("t3_session_transfer", {
      direction: "local_to_boat",
      target: {
        kind: "boat",
        machineId: "machine-1",
        machineName: "dev-boat",
        environmentId: BOAT_ENV_ID,
      },
      autoResume: true,
    });

    expect(response.isFailure).toBe(false);
    expect(response.result.status).toBe("queued");
    expect(response.result.replayed).toBe(false);
    expect(response.result.transfer.direction).toBe("local_to_boat");
    expect(response.result.transfer.sourceEnvironmentId).toBe(LOCAL_ENV_ID);
    expect(response.result.transfer.sourceThreadId).toBe(CALLER_THREAD_ID);
    expect(response.result.transfer.destinationProjectId).toBe(BOAT_PROJECT_ID);

    expect(harness.preflightCalls).toHaveLength(1);
    expect(harness.startCalls).toHaveLength(1);
    expect(harness.startCalls[0]?.sourceEnvironmentId).toBe(LOCAL_ENV_ID);
    expect(harness.startCalls[0]?.sourceThreadId).toBe(CALLER_THREAD_ID);
    expect(harness.startCalls[0]?.targetProjectId).toBe(BOAT_PROJECT_ID);
  }),
);

it.effect("transfers a Boat thread back to Local via t3_session_transfer", () =>
  Effect.gen(function* () {
    const harness = yield* makeBoatsHarness();

    const response = yield* harness.call<{
      readonly transferId: SessionTransferId;
      readonly status: string;
      readonly transfer: SessionTransferRecord;
      readonly replayed: boolean;
    }>("t3_session_transfer", {
      direction: "boat_to_local",
      sourceEnvironmentId: BOAT_ENV_ID,
      sourceThreadId: BOAT_THREAD_ID,
    });

    expect(response.isFailure).toBe(false);
    expect(response.result.status).toBe("queued");
    expect(response.result.replayed).toBe(false);
    expect(response.result.transfer.direction).toBe("boat_to_local");
    expect(response.result.transfer.sourceEnvironmentId).toBe(BOAT_ENV_ID);
    expect(response.result.transfer.sourceThreadId).toBe(BOAT_THREAD_ID);
    expect(response.result.transfer.destinationProjectId).toBe(LOCAL_PROJECT_ID);

    expect(harness.startCalls).toHaveLength(1);
    expect(harness.startCalls[0]?.target).toEqual({ kind: "local" });
  }),
);

it.effect("replays repeated requestId idempotently without starting a duplicate transfer", () =>
  Effect.gen(function* () {
    const harness = yield* makeBoatsHarness();

    const first = yield* harness.call<{
      readonly transferId: SessionTransferId;
      readonly status: string;
      readonly transfer: SessionTransferRecord;
      readonly replayed: boolean;
    }>("t3_session_transfer", {
      direction: "local_to_boat",
      target: { kind: "boat", machineId: "machine-1" },
      requestId: "move-thread-42",
    });

    expect(first.isFailure).toBe(false);
    expect(first.result.replayed).toBe(false);
    expect(first.result.transferId).toMatch(/^tx-mcp-[0-9a-f]{24}$/);

    // Simulate transfer advancing to completed before retry arrives.
    const existing = harness.records.get(first.result.transferId)!;
    harness.records.set(first.result.transferId, {
      ...existing,
      phase: "completed",
      completedAt: NOW_ISO,
    });

    const second = yield* harness.call<{
      readonly transferId: SessionTransferId;
      readonly status: string;
      readonly transfer: SessionTransferRecord;
      readonly replayed: boolean;
    }>("t3_session_transfer", {
      direction: "local_to_boat",
      target: { kind: "boat", machineId: "machine-1" },
      requestId: "move-thread-42",
    });

    expect(second.isFailure).toBe(false);
    expect(second.result.replayed).toBe(true);
    expect(second.result.transferId).toBe(first.result.transferId);
    expect(second.result.status).toBe("completed");
    expect(harness.preflightCalls).toHaveLength(1);
    expect(harness.startCalls).toHaveLength(1);

    // Status lookup by the same requestId resolves the exact transfer.
    const status = yield* harness.call<{
      readonly transferId: SessionTransferId;
      readonly status: string;
    }>("t3_session_transfer", {
      action: "status",
      requestId: "move-thread-42",
    });
    expect(status.isFailure).toBe(false);
    expect(status.result.transferId).toBe(first.result.transferId);
    expect(status.result.status).toBe("completed");
  }),
);

it.effect(
  "advertises idempotentHint: false and creates distinct transfers on unkeyed repeats",
  () =>
    Effect.gen(function* () {
      expect(
        Context.getOrUndefined(BoatsToolkit.tools.t3_session_transfer.annotations, Tool.Idempotent),
      ).toBe(false);

      const harness = yield* makeBoatsHarness();

      const first = yield* harness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
      });
      const second = yield* harness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
      });

      expect(first.isFailure).toBe(false);
      expect(second.isFailure).toBe(false);
      expect(first.result.replayed).toBe(false);
      expect(second.result.replayed).toBe(false);
      expect(second.result.transferId).not.toBe(first.result.transferId);
      expect(harness.startCalls).toHaveLength(2);
    }),
);

it.effect("surfaces preflight model override blocker clearly and succeeds once supplied", () =>
  Effect.gen(function* () {
    const harness = yield* makeBoatsHarness({
      preflightHandler: (input) =>
        Effect.succeed(
          input.modelSelectionOverride === undefined
            ? makeReadyPreflight({
                ready: false,
                needsModelSelection: true,
                resolvedModelSelection: null,
                availableModels: [
                  {
                    instanceId: CODEX_MODEL.instanceId,
                    driverKind: ProviderDriverKind.make("codex"),
                    model: CODEX_MODEL.model,
                  },
                ],
              })
            : makeReadyPreflight({
                ready: true,
                needsModelSelection: false,
                resolvedModelSelection: input.modelSelectionOverride,
              }),
        ),
    });

    const blocked = yield* harness.call<{ readonly code: string; readonly message: string }>(
      "t3_session_transfer",
      {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
      },
    );

    expect(blocked.isFailure).toBe(true);
    expect(blocked.result.code).toBe("model_unavailable");
    expect(blocked.result.message).toContain("modelSelectionOverride");
    expect(blocked.result.message).toContain("codex/gpt-5.4");
    expect(harness.startCalls).toHaveLength(0);

    const unblocked = yield* harness.call<{
      readonly transferId: SessionTransferId;
      readonly transfer: SessionTransferRecord;
    }>("t3_session_transfer", {
      direction: "local_to_boat",
      target: { kind: "boat", machineId: "machine-1" },
      modelSelectionOverride: CODEX_MODEL,
    });

    expect(unblocked.isFailure).toBe(false);
    expect(unblocked.result.transfer.modelSelectionOverride).toEqual(CODEX_MODEL);
    expect(harness.startCalls).toHaveLength(1);
  }),
);

it.effect(
  "surfaces running-turn confirmation, project selection, and unsupported blockers clearly",
  () =>
    Effect.gen(function* () {
      const runningHarness = yield* makeBoatsHarness({
        preflightHandler: () =>
          Effect.succeed(
            makeReadyPreflight({
              ready: false,
              needsRunningConfirmation: true,
            }),
          ),
      });

      const blockedRunning = yield* runningHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(blockedRunning.isFailure).toBe(true);
      expect(blockedRunning.result.code).toBe("invalid_request");
      expect(blockedRunning.result.message).toContain("confirmedRunningPause");
      expect(runningHarness.startCalls).toHaveLength(0);

      const confirmedRunning = yield* runningHarness.call<{
        readonly transferId: SessionTransferId;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
        confirmedRunningPause: true,
      });
      expect(confirmedRunning.isFailure).toBe(false);
      expect(runningHarness.startCalls).toHaveLength(1);

      const multiProjectHarness = yield* makeBoatsHarness({
        preflightHandler: () =>
          Effect.succeed(
            makeReadyPreflight({
              ready: false,
              needsProjectSelection: true,
              resolvedTargetProjectId: null,
              candidateProjects: [
                {
                  projectId: ProjectId.make("proj-a"),
                  name: TrimmedNonEmptyString.make("Repo A"),
                  workspaceRoot: TrimmedNonEmptyString.make("/repos/a"),
                },
                {
                  projectId: ProjectId.make("proj-b"),
                  name: TrimmedNonEmptyString.make("Repo B"),
                  workspaceRoot: TrimmedNonEmptyString.make("/repos/b"),
                },
              ],
            }),
          ),
      });
      const blockedProject = yield* multiProjectHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
      });
      expect(blockedProject.isFailure).toBe(true);
      expect(blockedProject.result.message).toContain("targetProjectId");
      expect(blockedProject.result.message).toContain("proj-a");
      expect(blockedProject.result.message).toContain("proj-b");

      const unsupportedHarness = yield* makeBoatsHarness({
        preflightHandler: () =>
          Effect.succeed(
            makeReadyPreflight({
              ready: false,
              unsupportedReason: "Boat server does not support session transfer.",
            }),
          ),
      });
      const unsupported = yield* unsupportedHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(unsupported.isFailure).toBe(true);
      expect(unsupported.result.message).toContain("does not support session transfer");
    }),
);

it.effect("supports list, cancel, and read-only preflight actions cleanly", () =>
  Effect.gen(function* () {
    const harness = yield* makeBoatsHarness();

    const preflight = yield* harness.call<{
      readonly preflight: SessionTransferPreflightResult;
    }>("t3_session_transfer", {
      action: "preflight",
      direction: "local_to_boat",
      target: { kind: "boat", machineId: "machine-1" },
    });
    expect(preflight.isFailure).toBe(false);
    expect(preflight.result.preflight.ready).toBe(true);
    expect(harness.startCalls).toHaveLength(0);

    const started = yield* harness.call<{ readonly transferId: SessionTransferId }>(
      "t3_session_transfer",
      {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "cancel-me",
      },
    );
    expect(started.isFailure).toBe(false);

    const listed = yield* harness.call<{
      readonly transfers: ReadonlyArray<SessionTransferRecord>;
    }>("t3_session_transfer", { action: "list", activeOnly: true });
    expect(listed.isFailure).toBe(false);
    expect(listed.result.transfers.map((t) => t.transferId)).toEqual([started.result.transferId]);

    const cancelled = yield* harness.call<{
      readonly transferId: SessionTransferId;
      readonly status: string;
    }>("t3_session_transfer", {
      action: "cancel",
      requestId: "cancel-me",
    });
    expect(cancelled.isFailure).toBe(false);
    expect(cancelled.result.transferId).toBe(started.result.transferId);
    expect(cancelled.result.status).toBe("cancelled");
    expect(harness.cancelCalls).toEqual([started.result.transferId]);

    // Read-only clients can list/preflight, but cannot start a transfer.
    const readOnlyHarness = yield* makeBoatsHarness({ clientAccess: "read-only" });
    const readOnlyList = yield* readOnlyHarness.call<{
      readonly transfers: ReadonlyArray<SessionTransferRecord>;
    }>("t3_session_transfer", { action: "list" });
    expect(readOnlyList.isFailure).toBe(false);

    const readOnlyTransfer = yield* readOnlyHarness.call<{
      readonly code: string;
      readonly message: string;
    }>("t3_session_transfer", {
      direction: "local_to_boat",
      sourceThreadId: CALLER_THREAD_ID,
      target: { kind: "boat", machineId: "machine-1" },
    });
    expect(readOnlyTransfer.isFailure).toBe(true);
    expect(readOnlyTransfer.result.code).toBe("capability_denied");
  }),
);

it.effect(
  "rejects direction/target mismatches, mismatched local_to_boat sourceEnvironmentId, conflicting IDs, and clone-destination blockers",
  () =>
    Effect.gen(function* () {
      const harness = yield* makeBoatsHarness();

      const wrongTargetForBoat = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "local" },
      });
      expect(wrongTargetForBoat.isFailure).toBe(true);
      expect(wrongTargetForBoat.result.code).toBe("invalid_request");

      const wrongTargetForLocal = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(wrongTargetForLocal.isFailure).toBe(true);
      expect(wrongTargetForLocal.result.code).toBe("invalid_request");

      const mismatchedSourceEnvPreflight = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        action: "preflight",
        direction: "local_to_boat",
        sourceEnvironmentId: EnvironmentId.make("different-environment"),
        sourceThreadId: CALLER_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(mismatchedSourceEnvPreflight.isFailure).toBe(true);
      expect(mismatchedSourceEnvPreflight.result.code).toBe("invalid_request");
      expect(mismatchedSourceEnvPreflight.result.message).toContain("different-environment");
      expect(harness.preflightCalls).toHaveLength(0);

      const mismatchedSourceEnvTransfer = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceEnvironmentId: EnvironmentId.make("different-environment"),
        sourceThreadId: CALLER_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(mismatchedSourceEnvTransfer.isFailure).toBe(true);
      expect(mismatchedSourceEnvTransfer.result.code).toBe("invalid_request");
      expect(mismatchedSourceEnvTransfer.result.message).toContain("different-environment");
      expect(harness.preflightCalls).toHaveLength(0);
      expect(harness.startCalls).toHaveLength(0);

      const bothIds = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        action: "status",
        transferId: SessionTransferId.make("tx-1"),
        requestId: "req-1",
      });
      expect(bothIds.isFailure).toBe(true);
      expect(bothIds.result.code).toBe("invalid_request");
      expect(bothIds.result.message).toContain("not both");

      const cloneHarness = yield* makeBoatsHarness({
        preflightHandler: () =>
          Effect.succeed(
            makeReadyPreflight({
              ready: false,
              needsCloneDestination: true,
              resolvedTargetProjectId: null,
            }),
          ),
      });

      const missingClonePath = yield* cloneHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
      });
      expect(missingClonePath.isFailure).toBe(true);
      expect(missingClonePath.result.code).toBe("invalid_request");
      expect(missingClonePath.result.message).toContain("cloneDestinationPath");

      const withClonePath = yield* cloneHarness.call<{
        readonly transferId: SessionTransferId;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
        cloneDestinationPath: "/tmp/cloned-repo",
      });
      expect(withClonePath.isFailure).toBe(false);
      expect(cloneHarness.startCalls).toHaveLength(1);
      expect(cloneHarness.startCalls[0]?.cloneDestinationPath).toBe("/tmp/cloned-repo");
    }),
);

it.effect(
  "enforces caller runtime and interaction mode ceilings on transfer writes, cancels, and keyed replays",
  () =>
    Effect.gen(function* () {
      const fullAccessLocalTransfer = makeTransferRecord(
        {
          transferId: SessionTransferId.make("tx-existing-full-access"),
          direction: "local_to_boat",
          sourceEnvironmentId: LOCAL_ENV_ID,
          sourceThreadId: FULL_ACCESS_THREAD_ID,
          target: { kind: "boat", machineId: TrimmedNonEmptyString.make("machine-1") },
        },
        1,
      );
      const boatToLocalTransfer = makeTransferRecord(
        {
          transferId: SessionTransferId.make("tx-existing-boat-to-local"),
          direction: "boat_to_local",
          sourceEnvironmentId: BOAT_ENV_ID,
          sourceThreadId: BOAT_THREAD_ID,
          target: { kind: "local" },
        },
        2,
      );

      // 1. Runtime mode below target local thread (approval-required and auto-accept-edits) refused before preflight/start.
      for (const callerRuntimeMode of ["approval-required", "auto-accept-edits"] as const) {
        const harness = yield* makeBoatsHarness({
          callerRuntimeMode,
          callerInteractionMode: "default",
          initialRecords: [fullAccessLocalTransfer, boatToLocalTransfer],
        });

        const refusedTransfer = yield* harness.call<{
          readonly code: string;
          readonly message: string;
        }>("t3_session_transfer", {
          direction: "local_to_boat",
          sourceThreadId: FULL_ACCESS_THREAD_ID,
          target: { kind: "boat", machineId: "machine-1" },
        });
        expect(refusedTransfer.isFailure).toBe(true);
        expect(refusedTransfer.result.code).toBe("runtime_mode_escalation_denied");
        expect(harness.preflightCalls).toHaveLength(0);
        expect(harness.startCalls).toHaveLength(0);

        const refusedReplay = yield* harness.call<{
          readonly code: string;
          readonly message: string;
        }>("t3_session_transfer", {
          transferId: fullAccessLocalTransfer.transferId,
        });
        expect(refusedReplay.isFailure).toBe(true);
        expect(refusedReplay.result.code).toBe("runtime_mode_escalation_denied");

        const refusedCancelLocal = yield* harness.call<{
          readonly code: string;
          readonly message: string;
        }>("t3_session_transfer", {
          action: "cancel",
          transferId: fullAccessLocalTransfer.transferId,
        });
        expect(refusedCancelLocal.isFailure).toBe(true);
        expect(refusedCancelLocal.result.code).toBe("runtime_mode_escalation_denied");
        expect(harness.cancelCalls).toHaveLength(0);

        const refusedBoatToLocal = yield* harness.call<{
          readonly code: string;
          readonly message: string;
        }>("t3_session_transfer", {
          direction: "boat_to_local",
          sourceEnvironmentId: BOAT_ENV_ID,
          sourceThreadId: BOAT_THREAD_ID,
        });
        expect(refusedBoatToLocal.isFailure).toBe(true);
        expect(refusedBoatToLocal.result.code).toBe("capability_denied");
        expect(harness.preflightCalls).toHaveLength(0);
        expect(harness.startCalls).toHaveLength(0);

        const refusedCancelBoatToLocal = yield* harness.call<{
          readonly code: string;
          readonly message: string;
        }>("t3_session_transfer", {
          action: "cancel",
          transferId: boatToLocalTransfer.transferId,
        });
        expect(refusedCancelBoatToLocal.isFailure).toBe(true);
        expect(refusedCancelBoatToLocal.result.code).toBe("capability_denied");
        expect(harness.cancelCalls).toHaveLength(0);

        const refusedReplayBoatToLocal = yield* harness.call<{
          readonly code: string;
          readonly message: string;
        }>("t3_session_transfer", {
          transferId: boatToLocalTransfer.transferId,
        });
        expect(refusedReplayBoatToLocal.isFailure).toBe(true);
        expect(refusedReplayBoatToLocal.result.code).toBe("capability_denied");
      }

      // 2. Plan-mode caller targeting a default-mode local thread or boat_to_local is refused before preflight/start.
      const planHarness = yield* makeBoatsHarness({
        callerRuntimeMode: "full-access",
        callerInteractionMode: "plan",
        initialRecords: [fullAccessLocalTransfer, boatToLocalTransfer],
      });

      const planTargetingDefault = yield* planHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceThreadId: FULL_ACCESS_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(planTargetingDefault.isFailure).toBe(true);
      expect(planTargetingDefault.result.code).toBe("interaction_mode_escalation_denied");
      expect(planHarness.preflightCalls).toHaveLength(0);
      expect(planHarness.startCalls).toHaveLength(0);

      const planCancelDefault = yield* planHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        action: "cancel",
        transferId: fullAccessLocalTransfer.transferId,
      });
      expect(planCancelDefault.isFailure).toBe(true);
      expect(planCancelDefault.result.code).toBe("interaction_mode_escalation_denied");
      expect(planHarness.cancelCalls).toHaveLength(0);

      const planBoatToLocal = yield* planHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
      });
      expect(planBoatToLocal.isFailure).toBe(true);
      expect(planBoatToLocal.result.code).toBe("capability_denied");
      expect(planHarness.preflightCalls).toHaveLength(0);
      expect(planHarness.startCalls).toHaveLength(0);

      // Plan-mode caller transferring itself succeeds because its own modes stay within its ceiling.
      const planSelfTransfer = yield* planHarness.call<{
        readonly transferId: SessionTransferId;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(planSelfTransfer.isFailure).toBe(false);
      expect(planHarness.startCalls).toHaveLength(1);

      // 3. Lower-mode caller whose limits cover the selected local thread succeeds (transfer + cancel).
      const coveredLocalHarness = yield* makeBoatsHarness({
        callerRuntimeMode: "auto-accept-edits",
        callerInteractionMode: "default",
      });
      const coveredStart = yield* coveredLocalHarness.call<{
        readonly transferId: SessionTransferId;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceThreadId: SUPERVISED_PLAN_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(coveredStart.isFailure).toBe(false);
      expect(coveredLocalHarness.startCalls).toHaveLength(1);

      const coveredCancel = yield* coveredLocalHarness.call<{
        readonly status: string;
      }>("t3_session_transfer", {
        action: "cancel",
        transferId: coveredStart.result.transferId,
      });
      expect(coveredCancel.isFailure).toBe(false);
      expect(coveredCancel.result.status).toBe("cancelled");
      expect(coveredLocalHarness.cancelCalls).toEqual([coveredStart.result.transferId]);

      // 4. Broadest-access caller (including under an admin runtimeModeCeiling) succeeds for boat_to_local transfer + cancel.
      const ceilingHarness = yield* makeBoatsHarness({
        callerRuntimeMode: "auto",
        callerInteractionMode: "default",
        runtimeModeCeiling: "auto",
      });
      const ceilingBoatToLocal = yield* ceilingHarness.call<{
        readonly transferId: SessionTransferId;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
      });
      expect(ceilingBoatToLocal.isFailure).toBe(false);
      expect(ceilingHarness.startCalls).toHaveLength(1);

      const ceilingCancel = yield* ceilingHarness.call<{
        readonly status: string;
      }>("t3_session_transfer", {
        action: "cancel",
        transferId: ceilingBoatToLocal.result.transferId,
      });
      expect(ceilingCancel.isFailure).toBe(false);
      expect(ceilingCancel.result.status).toBe("cancelled");
      expect(ceilingHarness.cancelCalls).toEqual([ceilingBoatToLocal.result.transferId]);
    }),
);

it.effect(
  "finds and replays the oldest of 51 persisted terminal transfers via direct SQLite lookup",
  () =>
    Effect.gen(function* () {
      const requestNamespace = "provider:session-boats-51-test";
      const oldestRequestId = "oldest-transfer-replay-key";
      const crypto = yield* Digest.Digest;
      const keyBytes = new TextEncoder().encode(
        JSON.stringify([requestNamespace, oldestRequestId]),
      );
      const digest = yield* crypto.digest(Digest.sha256, keyBytes);
      const oldestTransferId = SessionTransferId.make(`tx-mcp-${Hex.encode(digest).slice(0, 24)}`);

      const baseServices = Layer.mergeAll(
        SqlitePersistence.layerMemory,
        NodeServices.layer,
        NodeCrypto.layer,
        Layer.mock(ServerEnvironment.ServerEnvironment)({
          getDescriptor: Effect.succeed({
            environmentId: LOCAL_ENV_ID,
            label: "Local Mac",
            platform: { os: "darwin", arch: "arm64" },
            serverVersion: "0.0.0-test",
          } as never),
        }),
        Layer.mock(BoatSupervisor.BoatSupervisor)({}),
        Layer.mock(SessionTransferEndpointService.SessionTransferEndpointService)({}),
        Layer.mock(ProjectService.ProjectService)({}),
        Layer.mock(ProjectionStoreV2.ProjectionStoreV2)({}),
        Layer.mock(ProviderRegistry.ProviderRegistry)({}),
        Layer.mock(RepositoryIdentityResolver.RepositoryIdentityResolver)({}),
      );

      const repoLayer = SessionTransferRepository.layer.pipe(Layer.provide(baseServices));
      const realCoordinatorLayer = SessionTransferCoordinator.layer.pipe(
        Layer.provide(Layer.mergeAll(baseServices, repoLayer)),
      );

      let spyPreflightCount = 0;
      let spyStartCount = 0;

      const spyCoordinatorLayer = Layer.effect(
        SessionTransferCoordinator.SessionTransferCoordinator,
        Effect.gen(function* () {
          const real = yield* SessionTransferCoordinator.SessionTransferCoordinator;
          return SessionTransferCoordinator.SessionTransferCoordinator.of({
            ...real,
            preflight: (input) => {
              spyPreflightCount += 1;
              return real.preflight(input);
            },
            start: (input) => {
              spyStartCount += 1;
              return real.start(input);
            },
          });
        }),
      ).pipe(Layer.provide(realCoordinatorLayer));

      const invocationScope: McpInvocationContext.McpInvocationScope = {
        environmentId: LOCAL_ENV_ID,
        requestNamespace,
        thread: {
          threadId: CALLER_THREAD_ID,
          providerSessionId: requestNamespace,
          providerInstanceId: CODEX_MODEL.instanceId,
        },
        client: undefined,
        capabilities: new Set(["orchestration"] as const),
        issuedAt: 1,
      };

      const fullDeps = Layer.mergeAll(
        baseServices,
        repoLayer,
        spyCoordinatorLayer,
        Layer.succeed(McpInvocationContext.McpInvocationContext, invocationScope),
        Layer.mock(ThreadManagement.ThreadManagementService)({
          getThreadShell: (threadId) =>
            Effect.succeed(
              threadId === CALLER_THREAD_ID ? liveThreadShell(CALLER_THREAD_ID) : null,
            ),
        }),
      );

      yield* Effect.gen(function* () {
        const repo = yield* SessionTransferRepository.SessionTransferRepository;
        const coordinator = yield* SessionTransferCoordinator.SessionTransferCoordinator;

        for (let i = 0; i < 51; i += 1) {
          const ts = IsoDateTime.make(`2026-11-28T05:00:${String(i).padStart(2, "0")}.000Z`);
          const transferId =
            i === 0
              ? oldestTransferId
              : SessionTransferId.make(`tx-terminal-${String(i).padStart(2, "0")}`);
          yield* repo.insertIfAbsent({
            transferId,
            direction: "local_to_boat",
            sourceEnvironmentId: LOCAL_ENV_ID,
            sourceEnvironmentName: TrimmedNonEmptyString.make("Local Mac"),
            sourceMachineId: null,
            sourceProjectId: LOCAL_PROJECT_ID,
            sourceThreadId: CALLER_THREAD_ID,
            destinationEnvironmentId: BOAT_ENV_ID,
            destinationEnvironmentName: TrimmedNonEmptyString.make("dev-boat"),
            destinationMachineId: TrimmedNonEmptyString.make("machine-1"),
            destinationProjectId: BOAT_PROJECT_ID,
            destinationThreadId: ThreadId.make(`thread-dest-${i}`),
            phase: "completed",
            phaseDetail: null,
            sourceWasRunning: false,
            autoResume: true,
            hadPendingRuntimeRequest: false,
            destinationBranch: null,
            destinationWorktreePath: null,
            modelSelectionOverride: null,
            cloneDestinationPath: null,
            warnings: [],
            errorMessage: null,
            createdAt: ts,
            updatedAt: ts,
            completedAt: ts,
          });
        }

        // Confirm the list endpoint itself truncates at 50 and omits the oldest record.
        const { transfers: recent } = yield* coordinator.list({ activeOnly: false });
        expect(recent).toHaveLength(50);
        expect(recent.some((record) => record.transferId === oldestTransferId)).toBe(false);

        const toolkit = yield* BoatsToolkit.pipe(
          Effect.provide(McpToolAccess.HandlersLayer.layer(BoatsHandlers.layer)),
        );

        const callTool = <A>(params: Record<string, unknown>) =>
          toolkit.handle("t3_session_transfer" as never, params as never).pipe(
            Stream.unwrap,
            Stream.runCollect,
            Effect.orDie,
            Effect.map((results) => {
              const first = results[0];
              if (first === undefined) {
                throw new Error("No handler result returned for t3_session_transfer");
              }
              return { isFailure: first.isFailure, result: first.result as A };
            }),
          );

        const statusByRequestId = yield* callTool<{
          readonly transferId: SessionTransferId;
          readonly status: string;
        }>({
          action: "status",
          requestId: oldestRequestId,
        });
        expect(statusByRequestId.isFailure).toBe(false);
        expect(statusByRequestId.result.transferId).toBe(oldestTransferId);
        expect(statusByRequestId.result.status).toBe("completed");

        const statusByTransferId = yield* callTool<{
          readonly transferId: SessionTransferId;
          readonly status: string;
        }>({
          action: "status",
          transferId: oldestTransferId,
        });
        expect(statusByTransferId.isFailure).toBe(false);
        expect(statusByTransferId.result.transferId).toBe(oldestTransferId);
        expect(statusByTransferId.result.status).toBe("completed");

        const replayByRequestId = yield* callTool<{
          readonly transferId: SessionTransferId;
          readonly status: string;
          readonly replayed: boolean;
        }>({
          action: "transfer",
          direction: "local_to_boat",
          target: { kind: "boat", machineId: "machine-1" },
          requestId: oldestRequestId,
        });
        expect(replayByRequestId.isFailure).toBe(false);
        expect(replayByRequestId.result.replayed).toBe(true);
        expect(replayByRequestId.result.transferId).toBe(oldestTransferId);
        expect(replayByRequestId.result.status).toBe("completed");

        const replayByTransferId = yield* callTool<{
          readonly transferId: SessionTransferId;
          readonly status: string;
          readonly replayed: boolean;
        }>({
          action: "transfer",
          transferId: oldestTransferId,
        });
        expect(replayByTransferId.isFailure).toBe(false);
        expect(replayByTransferId.result.replayed).toBe(true);
        expect(replayByTransferId.result.transferId).toBe(oldestTransferId);
        expect(replayByTransferId.result.status).toBe("completed");

        expect(spyPreflightCount).toBe(0);
        expect(spyStartCount).toBe(0);
      }).pipe(Effect.provide(fullDeps));
    }).pipe(Effect.provide(NodeCrypto.layer)),
);

it.effect(
  "fails closed for restricted callers when a local_to_boat source thread shell is missing or soft-deleted",
  () =>
    Effect.gen(function* () {
      const missingThreadId = ThreadId.make("thread-missing-local-mcp");
      const deletedThreadId = ThreadId.make("thread-deleted-local-mcp");
      const deletedShell: OrchestrationV2ThreadShell = {
        ...liveThreadShell(deletedThreadId, {
          runtimeMode: "approval-required",
          interactionMode: "plan",
        }),
        deletedAt: DateTime.makeUnsafe("2026-11-28T05:00:00.000Z"),
      };

      const missingTransfer = makeTransferRecord(
        {
          transferId: SessionTransferId.make("tx-missing-source-thread"),
          direction: "local_to_boat",
          sourceEnvironmentId: LOCAL_ENV_ID,
          sourceThreadId: missingThreadId,
          target: { kind: "boat", machineId: TrimmedNonEmptyString.make("machine-1") },
        },
        1,
      );
      const deletedTransfer = makeTransferRecord(
        {
          transferId: SessionTransferId.make("tx-deleted-source-thread"),
          direction: "local_to_boat",
          sourceEnvironmentId: LOCAL_ENV_ID,
          sourceThreadId: deletedThreadId,
          target: { kind: "boat", machineId: TrimmedNonEmptyString.make("machine-1") },
        },
        2,
      );

      // Restricted callers (below broadest runtime mode or in plan mode) are refused BEFORE replay or cancel.
      const restrictedConfigs: ReadonlyArray<{
        readonly callerRuntimeMode: RuntimeMode;
        readonly callerInteractionMode: ProviderInteractionMode;
      }> = [
        { callerRuntimeMode: "approval-required", callerInteractionMode: "default" },
        { callerRuntimeMode: "auto-accept-edits", callerInteractionMode: "default" },
        { callerRuntimeMode: "full-access", callerInteractionMode: "plan" },
      ];

      for (const config of restrictedConfigs) {
        const harness = yield* makeBoatsHarness({
          ...config,
          extraThreads: new Map([[deletedThreadId, deletedShell]]),
          initialRecords: [missingTransfer, deletedTransfer],
        });

        for (const transfer of [missingTransfer, deletedTransfer]) {
          const replay = yield* harness.call<{ readonly code: string; readonly message: string }>(
            "t3_session_transfer",
            { transferId: transfer.transferId },
          );
          expect(replay.isFailure).toBe(true);
          expect(replay.result.code).toBe("capability_denied");

          const cancel = yield* harness.call<{ readonly code: string; readonly message: string }>(
            "t3_session_transfer",
            { action: "cancel", transferId: transfer.transferId },
          );
          expect(cancel.isFailure).toBe(true);
          expect(cancel.result.code).toBe("capability_denied");
        }
        expect(harness.cancelCalls).toHaveLength(0);
      }

      // Broadest-access callers (default full-access and admin-ceiling broadest) are allowed through.
      const broadestConfigs: ReadonlyArray<{
        readonly callerRuntimeMode: RuntimeMode;
        readonly runtimeModeCeiling?: RuntimeMode;
      }> = [
        { callerRuntimeMode: "full-access" },
        { callerRuntimeMode: "auto", runtimeModeCeiling: "auto" },
      ];

      for (const config of broadestConfigs) {
        const harness = yield* makeBoatsHarness({
          callerRuntimeMode: config.callerRuntimeMode,
          callerInteractionMode: "default",
          ...(config.runtimeModeCeiling !== undefined
            ? { runtimeModeCeiling: config.runtimeModeCeiling }
            : {}),
          extraThreads: new Map([[deletedThreadId, deletedShell]]),
          initialRecords: [missingTransfer, deletedTransfer],
        });

        for (const transfer of [missingTransfer, deletedTransfer]) {
          const replay = yield* harness.call<{
            readonly transferId: SessionTransferId;
            readonly replayed: boolean;
          }>("t3_session_transfer", { transferId: transfer.transferId });
          expect(replay.isFailure).toBe(false);
          expect(replay.result.replayed).toBe(true);
          expect(replay.result.transferId).toBe(transfer.transferId);

          const cancel = yield* harness.call<{
            readonly transferId: SessionTransferId;
            readonly status: string;
          }>("t3_session_transfer", { action: "cancel", transferId: transfer.transferId });
          expect(cancel.isFailure).toBe(false);
          expect(cancel.result.status).toBe("cancelled");
        }
        expect(harness.cancelCalls).toEqual([
          missingTransfer.transferId,
          deletedTransfer.transferId,
        ]);
      }
    }),
);

it.effect(
  "re-checks access ceiling and coordinates when concurrent coordinator.start returns another winning record",
  () =>
    Effect.gen(function* () {
      // 1. Restricted caller misses coordinator.get, then concurrent start resolves to a boat_to_local winner.
      const boatWinnerHarness = yield* makeBoatsHarness({
        callerRuntimeMode: "auto-accept-edits",
        callerInteractionMode: "default",
        startHandler: (input) =>
          Effect.succeed(
            makeTransferRecord(
              {
                ...(input.transferId !== undefined ? { transferId: input.transferId } : {}),
                direction: "boat_to_local",
                sourceEnvironmentId: BOAT_ENV_ID,
                sourceThreadId: BOAT_THREAD_ID,
                target: { kind: "local" },
              },
              1,
            ),
          ),
      });

      const racedBoatWinner = yield* boatWinnerHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceThreadId: SUPERVISED_PLAN_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "raced-key-boat",
      });
      expect(racedBoatWinner.isFailure).toBe(true);
      expect(racedBoatWinner.result.code).toBe("capability_denied");
      expect(boatWinnerHarness.startCalls).toHaveLength(1);

      // 2. Restricted caller misses coordinator.get, then concurrent start resolves to a higher-mode local thread winner.
      const higherModeWinnerHarness = yield* makeBoatsHarness({
        callerRuntimeMode: "auto-accept-edits",
        callerInteractionMode: "default",
        startHandler: (input) =>
          Effect.succeed(
            makeTransferRecord(
              {
                ...(input.transferId !== undefined ? { transferId: input.transferId } : {}),
                direction: "local_to_boat",
                sourceEnvironmentId: LOCAL_ENV_ID,
                sourceThreadId: FULL_ACCESS_THREAD_ID,
                target: { kind: "boat", machineId: "machine-1" },
              },
              2,
            ),
          ),
      });

      const racedHigherMode = yield* higherModeWinnerHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceThreadId: SUPERVISED_PLAN_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "raced-key-higher-mode",
      });
      expect(racedHigherMode.isFailure).toBe(true);
      expect(racedHigherMode.result.code).toBe("runtime_mode_escalation_denied");
      expect(higherModeWinnerHarness.startCalls).toHaveLength(1);

      // 3. Plan-mode caller misses coordinator.get, then concurrent start resolves to a default-mode local thread winner.
      const planRaceHarness = yield* makeBoatsHarness({
        callerRuntimeMode: "full-access",
        callerInteractionMode: "plan",
        startHandler: (input) =>
          Effect.succeed(
            makeTransferRecord(
              {
                ...(input.transferId !== undefined ? { transferId: input.transferId } : {}),
                direction: "local_to_boat",
                sourceEnvironmentId: LOCAL_ENV_ID,
                sourceThreadId: FULL_ACCESS_THREAD_ID,
                target: { kind: "boat", machineId: "machine-1" },
              },
              3,
            ),
          ),
      });

      const racedPlan = yield* planRaceHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceThreadId: SUPERVISED_PLAN_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "raced-key-plan",
      });
      expect(racedPlan.isFailure).toBe(true);
      expect(racedPlan.result.code).toBe("interaction_mode_escalation_denied");

      // 4. Broadest-access caller whose concurrent start resolves to mismatched coordinates is refused with invalid_request.
      const coordMismatchHarness = yield* makeBoatsHarness({
        callerRuntimeMode: "full-access",
        callerInteractionMode: "default",
        startHandler: (input) =>
          Effect.succeed(
            makeTransferRecord(
              {
                ...(input.transferId !== undefined ? { transferId: input.transferId } : {}),
                direction: "local_to_boat",
                sourceEnvironmentId: LOCAL_ENV_ID,
                sourceThreadId: FULL_ACCESS_THREAD_ID,
                target: { kind: "boat", machineId: "machine-1" },
              },
              4,
            ),
          ),
      });

      const racedMismatch = yield* coordMismatchHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceThreadId: SUPERVISED_PLAN_THREAD_ID,
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "raced-key-mismatch",
      });
      expect(racedMismatch.isFailure).toBe(true);
      expect(racedMismatch.result.code).toBe("invalid_request");
    }),
);

it.effect(
  "validates supplied coordinate arguments before returning an already-persisted keyed replay",
  () =>
    Effect.gen(function* () {
      const harness = yield* makeBoatsHarness();

      const created = yield* harness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "persisted-validation-key",
      });
      expect(created.isFailure).toBe(false);
      expect(created.result.replayed).toBe(false);

      // Replaying by requestId with mismatched local_to_boat sourceEnvironmentId must fail with invalid_request.
      const badEnvByRequestId = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceEnvironmentId: EnvironmentId.make("different-environment"),
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "persisted-validation-key",
      });
      expect(badEnvByRequestId.isFailure).toBe(true);
      expect(badEnvByRequestId.result.code).toBe("invalid_request");
      expect(badEnvByRequestId.result.message).toContain("different-environment");

      // Replaying by explicit transferId with mismatched local_to_boat sourceEnvironmentId must fail with invalid_request.
      const badEnvByTransferId = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceEnvironmentId: EnvironmentId.make("different-environment"),
        transferId: created.result.transferId,
      });
      expect(badEnvByTransferId.isFailure).toBe(true);
      expect(badEnvByTransferId.result.code).toBe("invalid_request");
      expect(badEnvByTransferId.result.message).toContain("different-environment");

      // Direction/target inconsistency on an already-persisted key must fail with invalid_request.
      const badTargetKind = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "local" },
        transferId: created.result.transferId,
      });
      expect(badTargetKind.isFailure).toBe(true);
      expect(badTargetKind.result.code).toBe("invalid_request");

      // Direction conflict against the persisted record must fail with invalid_request.
      const conflictingDirection = yield* harness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        transferId: created.result.transferId,
      });
      expect(conflictingDirection.isFailure).toBe(true);
      expect(conflictingDirection.result.code).toBe("invalid_request");

      // Minimal keyed replay and matching-coordinate replay still succeed cleanly.
      const minimalReplay = yield* harness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        requestId: "persisted-validation-key",
      });
      expect(minimalReplay.isFailure).toBe(false);
      expect(minimalReplay.result.replayed).toBe(true);
      expect(minimalReplay.result.transferId).toBe(created.result.transferId);

      const matchingReplay = yield* harness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        sourceEnvironmentId: LOCAL_ENV_ID,
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "persisted-validation-key",
      });
      expect(matchingReplay.isFailure).toBe(false);
      expect(matchingReplay.result.replayed).toBe(true);
      expect(matchingReplay.result.transferId).toBe(created.result.transferId);
      expect(harness.startCalls).toHaveLength(1);
    }),
);

it.effect(
  "enforces target.environmentId alignment on persisted replays and concurrent start winners for both boat and local targets",
  () =>
    Effect.gen(function* () {
      const boatEnvA = EnvironmentId.make("env-boat-target-a");
      const boatEnvB = EnvironmentId.make("env-boat-target-b");
      const otherLocalEnv = EnvironmentId.make("env-local-other");

      const persistedBoatRecord: SessionTransferRecord = makeTransferRecord(
        {
          transferId: SessionTransferId.make("tx-replay-boat-env"),
          direction: "local_to_boat",
          sourceEnvironmentId: LOCAL_ENV_ID,
          sourceThreadId: CALLER_THREAD_ID,
          target: {
            kind: "boat",
            machineId: TrimmedNonEmptyString.make("machine-1"),
            environmentId: boatEnvA,
          },
        },
        10,
      );
      const persistedBoatUnresolvedEnvRecord: SessionTransferRecord = {
        ...makeTransferRecord(
          {
            transferId: SessionTransferId.make("tx-replay-boat-env-null"),
            direction: "local_to_boat",
            sourceEnvironmentId: LOCAL_ENV_ID,
            sourceThreadId: CALLER_THREAD_ID,
            target: {
              kind: "boat",
              machineId: TrimmedNonEmptyString.make("machine-1"),
            },
          },
          11,
        ),
        destinationEnvironmentId: null,
      };
      const persistedLocalRecord: SessionTransferRecord = makeTransferRecord(
        {
          transferId: SessionTransferId.make("tx-replay-local-env"),
          direction: "boat_to_local",
          sourceEnvironmentId: BOAT_ENV_ID,
          sourceThreadId: BOAT_THREAD_ID,
          target: { kind: "local", environmentId: LOCAL_ENV_ID },
        },
        12,
      );
      const persistedLocalOtherEnvRecord: SessionTransferRecord = {
        ...makeTransferRecord(
          {
            transferId: SessionTransferId.make("tx-replay-local-env-other"),
            direction: "boat_to_local",
            sourceEnvironmentId: BOAT_ENV_ID,
            sourceThreadId: BOAT_THREAD_ID,
            target: { kind: "local" },
          },
          13,
        ),
        destinationEnvironmentId: otherLocalEnv,
      };
      const persistedLocalUnresolvedEnvRecord: SessionTransferRecord = {
        ...makeTransferRecord(
          {
            transferId: SessionTransferId.make("tx-replay-local-env-null"),
            direction: "boat_to_local",
            sourceEnvironmentId: BOAT_ENV_ID,
            sourceThreadId: BOAT_THREAD_ID,
            target: { kind: "local" },
          },
          14,
        ),
        destinationEnvironmentId: null,
      };

      const replayHarness = yield* makeBoatsHarness({
        initialRecords: [
          persistedBoatRecord,
          persistedBoatUnresolvedEnvRecord,
          persistedLocalRecord,
          persistedLocalOtherEnvRecord,
          persistedLocalUnresolvedEnvRecord,
        ],
      });

      // Probe 1: Persisted replay (local_to_boat, Boat target) with mismatched or unresolved target.environmentId.
      const replayBoatMismatch = yield* replayHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        transferId: persistedBoatRecord.transferId,
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1", environmentId: boatEnvB },
      });
      expect(replayBoatMismatch.isFailure).toBe(true);
      expect(replayBoatMismatch.result.code).toBe("invalid_request");
      expect(replayBoatMismatch.result.message).toContain(boatEnvA);
      expect(replayBoatMismatch.result.message).toContain(boatEnvB);

      const replayBoatNullMismatch = yield* replayHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        transferId: persistedBoatUnresolvedEnvRecord.transferId,
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1", environmentId: boatEnvB },
      });
      expect(replayBoatNullMismatch.isFailure).toBe(true);
      expect(replayBoatNullMismatch.result.code).toBe("invalid_request");
      expect(replayBoatNullMismatch.result.message).toContain("unresolved");
      expect(replayBoatNullMismatch.result.message).toContain(boatEnvB);

      // Matching and omitted target.environmentId still succeed cleanly on Boat replay.
      const replayBoatMatch = yield* replayHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        transferId: persistedBoatRecord.transferId,
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1", environmentId: boatEnvA },
      });
      expect(replayBoatMatch.isFailure).toBe(false);
      expect(replayBoatMatch.result.replayed).toBe(true);
      expect(replayBoatMatch.result.transferId).toBe(persistedBoatRecord.transferId);

      const replayBoatOmitted = yield* replayHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        transferId: persistedBoatUnresolvedEnvRecord.transferId,
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
      });
      expect(replayBoatOmitted.isFailure).toBe(false);
      expect(replayBoatOmitted.result.replayed).toBe(true);
      expect(replayBoatOmitted.result.transferId).toBe(persistedBoatUnresolvedEnvRecord.transferId);

      // Probe 2: Persisted replay (boat_to_local, Local target) with mismatched target.environmentId.
      // 2a. Caller supplies non-local environment B against record targeting local environment A.
      const replayLocalNonLocalEnv = yield* replayHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        transferId: persistedLocalRecord.transferId,
        direction: "boat_to_local",
        target: { kind: "local", environmentId: otherLocalEnv },
      });
      expect(replayLocalNonLocalEnv.isFailure).toBe(true);
      expect(replayLocalNonLocalEnv.result.code).toBe("invalid_request");
      expect(replayLocalNonLocalEnv.result.message).toContain(otherLocalEnv);

      // 2b. Caller supplies valid local environment B against persisted record targeting otherLocalEnv (or null),
      // exercising assertRecordMatchesSuppliedCoordinates directly for local targets.
      const replayLocalRecordMismatch = yield* replayHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        transferId: persistedLocalOtherEnvRecord.transferId,
        direction: "boat_to_local",
        target: { kind: "local", environmentId: LOCAL_ENV_ID },
      });
      expect(replayLocalRecordMismatch.isFailure).toBe(true);
      expect(replayLocalRecordMismatch.result.code).toBe("invalid_request");
      expect(replayLocalRecordMismatch.result.message).toContain(otherLocalEnv);
      expect(replayLocalRecordMismatch.result.message).toContain(LOCAL_ENV_ID);

      const replayLocalNullMismatch = yield* replayHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        transferId: persistedLocalUnresolvedEnvRecord.transferId,
        direction: "boat_to_local",
        target: { kind: "local", environmentId: LOCAL_ENV_ID },
      });
      expect(replayLocalNullMismatch.isFailure).toBe(true);
      expect(replayLocalNullMismatch.result.code).toBe("invalid_request");
      expect(replayLocalNullMismatch.result.message).toContain("unresolved");
      expect(replayLocalNullMismatch.result.message).toContain(LOCAL_ENV_ID);

      // Up-front preflight/start validation rejects mismatched boat_to_local target.environmentId too.
      const preflightBadLocalTarget = yield* replayHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        action: "preflight",
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
        target: { kind: "local", environmentId: otherLocalEnv },
      });
      expect(preflightBadLocalTarget.isFailure).toBe(true);
      expect(preflightBadLocalTarget.result.code).toBe("invalid_request");
      expect(preflightBadLocalTarget.result.message).toContain(otherLocalEnv);

      // Matching and omitted target.environmentId still succeed cleanly on Local replay.
      const replayLocalMatch = yield* replayHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        transferId: persistedLocalRecord.transferId,
        direction: "boat_to_local",
        target: { kind: "local", environmentId: LOCAL_ENV_ID },
      });
      expect(replayLocalMatch.isFailure).toBe(false);
      expect(replayLocalMatch.result.replayed).toBe(true);
      expect(replayLocalMatch.result.transferId).toBe(persistedLocalRecord.transferId);

      const replayLocalOmitted = yield* replayHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        transferId: persistedLocalRecord.transferId,
        direction: "boat_to_local",
        target: { kind: "local" },
      });
      expect(replayLocalOmitted.isFailure).toBe(false);
      expect(replayLocalOmitted.result.replayed).toBe(true);
      expect(replayLocalOmitted.result.transferId).toBe(persistedLocalRecord.transferId);

      expect(replayHarness.preflightCalls).toHaveLength(0);
      expect(replayHarness.startCalls).toHaveLength(0);

      // Probe 3: Concurrent start winner (local_to_boat, Boat target) returning environment A (or null)
      // when caller supplied target.environmentId = B.
      const racedBoatEnvHarness = yield* makeBoatsHarness({
        startHandler: (input) =>
          Effect.succeed(
            makeTransferRecord(
              {
                ...(input.transferId !== undefined ? { transferId: input.transferId } : {}),
                direction: "local_to_boat",
                sourceEnvironmentId: LOCAL_ENV_ID,
                sourceThreadId: CALLER_THREAD_ID,
                target: {
                  kind: "boat",
                  machineId: TrimmedNonEmptyString.make("machine-1"),
                  environmentId: boatEnvA,
                },
              },
              20,
            ),
          ),
      });

      const racedBoatMismatch = yield* racedBoatEnvHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1", environmentId: boatEnvB },
        requestId: "raced-boat-env-mismatch",
      });
      expect(racedBoatMismatch.isFailure).toBe(true);
      expect(racedBoatMismatch.result.code).toBe("invalid_request");
      expect(racedBoatMismatch.result.message).toContain(boatEnvA);
      expect(racedBoatMismatch.result.message).toContain(boatEnvB);
      expect(racedBoatEnvHarness.startCalls).toHaveLength(1);

      // Matching target.environmentId = A and omitted target.environmentId succeed on start.
      const racedBoatMatch = yield* racedBoatEnvHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1", environmentId: boatEnvA },
        requestId: "raced-boat-env-match",
      });
      expect(racedBoatMatch.isFailure).toBe(false);
      expect(racedBoatMatch.result.replayed).toBe(false);

      const racedBoatOmitted = yield* racedBoatEnvHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "local_to_boat",
        target: { kind: "boat", machineId: "machine-1" },
        requestId: "raced-boat-env-omitted",
      });
      expect(racedBoatOmitted.isFailure).toBe(false);
      expect(racedBoatOmitted.result.replayed).toBe(false);

      // Probe 4: Concurrent start winner (boat_to_local, Local target) returning environment A (or null)
      // when caller supplied target.environmentId = B (LOCAL_ENV_ID).
      const racedLocalEnvHarness = yield* makeBoatsHarness({
        startHandler: (input) =>
          Effect.succeed({
            ...makeTransferRecord(
              {
                ...(input.transferId !== undefined ? { transferId: input.transferId } : {}),
                direction: "boat_to_local",
                sourceEnvironmentId: BOAT_ENV_ID,
                sourceThreadId: BOAT_THREAD_ID,
                target: { kind: "local" },
              },
              30,
            ),
            destinationEnvironmentId: otherLocalEnv,
          }),
      });

      const racedLocalMismatch = yield* racedLocalEnvHarness.call<{
        readonly code: string;
        readonly message: string;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
        target: { kind: "local", environmentId: LOCAL_ENV_ID },
        requestId: "raced-local-env-mismatch",
      });
      expect(racedLocalMismatch.isFailure).toBe(true);
      expect(racedLocalMismatch.result.code).toBe("invalid_request");
      expect(racedLocalMismatch.result.message).toContain(otherLocalEnv);
      expect(racedLocalMismatch.result.message).toContain(LOCAL_ENV_ID);
      expect(racedLocalEnvHarness.startCalls).toHaveLength(1);

      // Matching local target.environmentId and omitted target.environmentId succeed on start.
      const normalLocalStartHarness = yield* makeBoatsHarness();
      const localStartMatch = yield* normalLocalStartHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
        target: { kind: "local", environmentId: LOCAL_ENV_ID },
        requestId: "local-env-start-match",
      });
      expect(localStartMatch.isFailure).toBe(false);
      expect(localStartMatch.result.replayed).toBe(false);

      const localStartOmitted = yield* normalLocalStartHarness.call<{
        readonly transferId: SessionTransferId;
        readonly replayed: boolean;
      }>("t3_session_transfer", {
        direction: "boat_to_local",
        sourceEnvironmentId: BOAT_ENV_ID,
        sourceThreadId: BOAT_THREAD_ID,
        target: { kind: "local" },
        requestId: "local-env-start-omitted",
      });
      expect(localStartOmitted.isFailure).toBe(false);
      expect(localStartOmitted.result.replayed).toBe(false);
    }),
);
