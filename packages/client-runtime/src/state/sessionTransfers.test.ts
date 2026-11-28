import {
  EnvironmentId,
  IsoDateTime,
  ProjectId,
  SessionTransferId,
  ThreadId,
  TrimmedNonEmptyString,
  type SessionTransferProgressEvent,
  type SessionTransferRecord,
} from "@t3tools/contracts";
import { expect, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Stream from "effect/Stream";

import {
  EMPTY_SESSION_TRANSFERS_STATE,
  applySessionTransferEvent,
  findActiveTransferForThread,
  foldSessionTransferEvents,
} from "./sessionTransfers.ts";

function makeRecord(overrides: Partial<SessionTransferRecord> = {}): SessionTransferRecord {
  return {
    transferId: SessionTransferId.make("tx-1"),
    direction: "local_to_boat",
    sourceEnvironmentId: EnvironmentId.make("env-local"),
    sourceEnvironmentName: TrimmedNonEmptyString.make("Local"),
    sourceMachineId: null,
    sourceProjectId: ProjectId.make("proj-local"),
    sourceThreadId: ThreadId.make("thread-1"),
    destinationEnvironmentId: EnvironmentId.make("env-boat"),
    destinationEnvironmentName: TrimmedNonEmptyString.make("skiff"),
    destinationMachineId: TrimmedNonEmptyString.make("machine-1"),
    destinationProjectId: ProjectId.make("proj-boat"),
    destinationThreadId: ThreadId.make("thread-boat-1"),
    phase: "queued",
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
    createdAt: IsoDateTime.make("2026-05-01T10:00:00.000Z"),
    updatedAt: IsoDateTime.make("2026-05-01T10:00:00.000Z"),
    completedAt: null,
    ...overrides,
  };
}

it.effect(
  "folds snapshots and incremental updates into reactive transfer state with provenance",
  () =>
    Effect.gen(function* () {
      const initial = makeRecord({
        transferId: SessionTransferId.make("tx-1"),
        phase: "queued",
        updatedAt: IsoDateTime.make("2026-05-01T10:00:00.000Z"),
      });
      const olderCompleted = makeRecord({
        transferId: SessionTransferId.make("tx-0"),
        sourceThreadId: ThreadId.make("thread-old"),
        destinationThreadId: ThreadId.make("thread-old-boat"),
        phase: "completed",
        updatedAt: IsoDateTime.make("2026-05-01T09:00:00.000Z"),
        completedAt: IsoDateTime.make("2026-05-01T09:01:00.000Z"),
      });
      const progressing = makeRecord({
        transferId: SessionTransferId.make("tx-1"),
        phase: "transferring_workspace",
        updatedAt: IsoDateTime.make("2026-05-01T10:00:05.000Z"),
      });
      const completed = makeRecord({
        transferId: SessionTransferId.make("tx-1"),
        phase: "completed",
        updatedAt: IsoDateTime.make("2026-05-01T10:00:10.000Z"),
        completedAt: IsoDateTime.make("2026-05-01T10:00:10.000Z"),
      });

      const events: SessionTransferProgressEvent[] = [
        { _tag: "snapshot", transfers: [olderCompleted, initial] },
        { _tag: "updated", transfer: progressing },
        { _tag: "updated", transfer: completed },
      ];

      const states = yield* Stream.fromIterable(events).pipe(
        foldSessionTransferEvents,
        Stream.runCollect,
      );

      expect(states).toHaveLength(4);
      expect(states[0]).toEqual(EMPTY_SESSION_TRANSFERS_STATE);

      // Snapshot sorts newest first, tags snapshot provenance, and marks active thread keys for non-terminal transfers only.
      const afterSnapshot = states[1]!;
      expect(afterSnapshot.receivedSnapshot).toBe(true);
      expect(afterSnapshot.transfers.map((item) => item.transferId)).toEqual(["tx-1", "tx-0"]);
      expect(afterSnapshot.originById.get(SessionTransferId.make("tx-1"))).toBe("snapshot");
      expect(afterSnapshot.originById.get(SessionTransferId.make("tx-0"))).toBe("snapshot");
      expect(afterSnapshot.attemptById.get(SessionTransferId.make("tx-1"))).toBe(1);
      expect(afterSnapshot.attemptById.get(SessionTransferId.make("tx-0"))).toBe(1);
      expect(
        findActiveTransferForThread(afterSnapshot, {
          environmentId: EnvironmentId.make("env-local"),
          threadId: ThreadId.make("thread-1"),
        })?.phase,
      ).toBe("queued");
      expect(
        findActiveTransferForThread(afterSnapshot, {
          environmentId: EnvironmentId.make("env-boat"),
          threadId: ThreadId.make("thread-boat-1"),
        })?.phase,
      ).toBe("queued");
      expect(
        findActiveTransferForThread(afterSnapshot, {
          environmentId: EnvironmentId.make("env-local"),
          threadId: ThreadId.make("thread-old"),
        }),
      ).toBeNull();

      // Update transitions phase in-place and marks only the updated transfer as live.
      const afterProgress = states[2]!;
      expect(afterProgress.byId.get(SessionTransferId.make("tx-1"))?.phase).toBe(
        "transferring_workspace",
      );
      expect(afterProgress.originById.get(SessionTransferId.make("tx-1"))).toBe("live");
      expect(afterProgress.originById.get(SessionTransferId.make("tx-0"))).toBe("snapshot");
      expect(afterProgress.attemptById.get(SessionTransferId.make("tx-1"))).toBe(1);
      expect(
        findActiveTransferForThread(afterProgress, {
          environmentId: EnvironmentId.make("env-local"),
          threadId: ThreadId.make("thread-1"),
        })?.phase,
      ).toBe("transferring_workspace");

      // Terminal update clears the active thread mapping and keeps live provenance.
      const afterComplete = states[3]!;
      expect(afterComplete.byId.get(SessionTransferId.make("tx-1"))?.phase).toBe("completed");
      expect(afterComplete.originById.get(SessionTransferId.make("tx-1"))).toBe("live");
      expect(afterComplete.attemptById.get(SessionTransferId.make("tx-1"))).toBe(1);
      expect(
        findActiveTransferForThread(afterComplete, {
          environmentId: EnvironmentId.make("env-local"),
          threadId: ThreadId.make("thread-1"),
        }),
      ).toBeNull();
      expect(
        findActiveTransferForThread(afterComplete, {
          environmentId: EnvironmentId.make("env-boat"),
          threadId: ThreadId.make("thread-boat-1"),
        }),
      ).toBeNull();
    }),
);

it("inserts brand-new updates as live and replaces state and provenance cleanly on reconnect snapshot", () => {
  const created = makeRecord({
    transferId: SessionTransferId.make("tx-new"),
    phase: "waking_target",
    destinationEnvironmentId: null,
    destinationThreadId: null,
  });

  const afterUpdate = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "updated",
    transfer: created,
  });
  expect(afterUpdate.transfers).toHaveLength(1);
  expect(afterUpdate.originById.get(SessionTransferId.make("tx-new"))).toBe("live");
  expect(afterUpdate.attemptById.get(SessionTransferId.make("tx-new"))).toBe(1);
  expect(
    findActiveTransferForThread(afterUpdate, {
      environmentId: EnvironmentId.make("env-local"),
      threadId: ThreadId.make("thread-1"),
    })?.transferId,
  ).toBe("tx-new");

  const historical = makeRecord({
    transferId: SessionTransferId.make("tx-hist"),
    phase: "completed",
    completedAt: IsoDateTime.make("2026-05-01T10:01:00.000Z"),
    updatedAt: IsoDateTime.make("2026-05-01T10:01:00.000Z"),
  });
  const afterReconnectSnapshot = applySessionTransferEvent(afterUpdate, {
    _tag: "snapshot",
    transfers: [historical],
  });
  expect(afterReconnectSnapshot.transfers).toEqual([historical]);
  expect(afterReconnectSnapshot.originById.get(SessionTransferId.make("tx-hist"))).toBe("snapshot");
  expect(afterReconnectSnapshot.originById.has(SessionTransferId.make("tx-new"))).toBe(false);
  expect(afterReconnectSnapshot.attemptById.get(SessionTransferId.make("tx-hist"))).toBe(1);
  expect(afterReconnectSnapshot.attemptById.has(SessionTransferId.make("tx-new"))).toBe(false);
  expect(afterReconnectSnapshot.activeByThreadKey.size).toBe(0);
  expect(afterReconnectSnapshot.receivedSnapshot).toBe(true);
});

it("ignores older or same-timestamp regressing updates and treats completed as strictly absorbing", () => {
  const transferId = SessionTransferId.make("tx-mono");
  const completedRecord = makeRecord({
    transferId,
    phase: "completed",
    updatedAt: IsoDateTime.make("2026-05-01T10:05:00.000Z"),
    completedAt: IsoDateTime.make("2026-05-01T10:05:00.000Z"),
  });

  const afterSnapshot = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "snapshot",
    transfers: [completedRecord],
  });
  expect(afterSnapshot.activeByThreadKey.size).toBe(0);

  // Older queued update must not reactivate the completed transfer.
  const afterOlderQueued = applySessionTransferEvent(afterSnapshot, {
    _tag: "updated",
    transfer: makeRecord({
      transferId,
      phase: "queued",
      updatedAt: IsoDateTime.make("2026-05-01T10:00:00.000Z"),
    }),
  });
  expect(afterOlderQueued).toBe(afterSnapshot);
  expect(afterOlderQueued.byId.get(transferId)?.phase).toBe("completed");
  expect(afterOlderQueued.originById.get(transferId)).toBe("snapshot");
  expect(afterOlderQueued.activeByThreadKey.size).toBe(0);

  // Same-timestamp earlier-phase update must not reactivate the completed transfer.
  const afterSameTsQueued = applySessionTransferEvent(afterSnapshot, {
    _tag: "updated",
    transfer: makeRecord({
      transferId,
      phase: "finalizing_source",
      updatedAt: IsoDateTime.make("2026-05-01T10:05:00.000Z"),
    }),
  });
  expect(afterSameTsQueued).toBe(afterSnapshot);
  expect(afterSameTsQueued.byId.get(transferId)?.phase).toBe("completed");
  expect(afterSameTsQueued.activeByThreadKey.size).toBe(0);

  // Even a newer non-completed update must never overwrite a completed transfer.
  const afterNewerFailed = applySessionTransferEvent(afterSnapshot, {
    _tag: "updated",
    transfer: makeRecord({
      transferId,
      phase: "failed",
      updatedAt: IsoDateTime.make("2026-05-01T10:06:00.000Z"),
      errorMessage: "late failure",
    }),
  });
  expect(afterNewerFailed).toBe(afterSnapshot);
  expect(afterNewerFailed.byId.get(transferId)?.phase).toBe("completed");
  expect(afterNewerFailed.activeByThreadKey.size).toBe(0);

  // Non-terminal transfers ignore strictly older and same-timestamp earlier-phase updates.
  const exporting = makeRecord({
    transferId: SessionTransferId.make("tx-retry"),
    phase: "exporting_source",
    updatedAt: IsoDateTime.make("2026-05-01T10:10:00.000Z"),
  });
  const s1 = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "updated",
    transfer: exporting,
  });
  const s1SameTsEarlier = applySessionTransferEvent(s1, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: exporting.transferId,
      phase: "queued",
      updatedAt: IsoDateTime.make("2026-05-01T10:10:00.000Z"),
    }),
  });
  expect(s1SameTsEarlier).toBe(s1);
  expect(s1SameTsEarlier.byId.get(exporting.transferId)?.phase).toBe("exporting_source");
});

it("accepts same-millisecond retries from failed or cancelled to queued, increments attemptById, blocks tied terminal oscillation, and treats equivalent ISO offsets as tied", () => {
  const retryId = SessionTransferId.make("tx-same-ms-retry");
  const sameTs = IsoDateTime.make("2026-05-01T10:11:00.000Z");

  // 1. Same-millisecond `failed` -> `queued` -> `failed` retry increments attemptById from 1 -> 2 and keeps 2.
  const sFailed = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: retryId,
      phase: "failed",
      updatedAt: sameTs,
      errorMessage: "transient failure",
    }),
  });
  expect(sFailed.activeByThreadKey.size).toBe(0);
  expect(sFailed.attemptById.get(retryId)).toBe(1);

  // Duplicate identical failed update keeps attempt at 1.
  const sDuplicateFailed = applySessionTransferEvent(sFailed, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: retryId,
      phase: "failed",
      updatedAt: sameTs,
      errorMessage: "transient failure",
    }),
  });
  expect(sDuplicateFailed.attemptById.get(retryId)).toBe(1);

  const sRetriedFromFailed = applySessionTransferEvent(sFailed, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: retryId,
      phase: "queued",
      updatedAt: sameTs,
    }),
  });
  expect(sRetriedFromFailed.byId.get(retryId)?.phase).toBe("queued");
  expect(sRetriedFromFailed.originById.get(retryId)).toBe("live");
  expect(sRetriedFromFailed.attemptById.get(retryId)).toBe(2);
  expect(sRetriedFromFailed.activeByThreadKey.size).toBe(2);

  // Same-timestamp `queued` -> `failed` after retry keeps attempt at 2.
  const sFailedAgainSameTs = applySessionTransferEvent(sRetriedFromFailed, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: retryId,
      phase: "failed",
      updatedAt: sameTs,
      errorMessage: "second failure in same ms",
    }),
  });
  expect(sFailedAgainSameTs.byId.get(retryId)?.phase).toBe("failed");
  expect(sFailedAgainSameTs.attemptById.get(retryId)).toBe(2);

  // Snapshot preserves tracked attempt count for retained transfers and drops removed ids.
  const sSnapshotPreservesAttempt = applySessionTransferEvent(sFailedAgainSameTs, {
    _tag: "snapshot",
    transfers: [sFailedAgainSameTs.byId.get(retryId)!],
  });
  expect(sSnapshotPreservesAttempt.attemptById.get(retryId)).toBe(2);

  // Non-queued same-ms regressions from failed remain rejected.
  const sFailedToExporting = applySessionTransferEvent(sFailed, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: retryId,
      phase: "exporting_source",
      updatedAt: sameTs,
    }),
  });
  expect(sFailedToExporting).toBe(sFailed);

  // 2. Same-millisecond `cancelled` -> `queued` -> `failed` retry increments attemptById from 1 -> 2 and keeps 2.
  const cancelRetryId = SessionTransferId.make("tx-same-ms-cancel-retry");
  const sCancelled = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: cancelRetryId,
      phase: "cancelled",
      updatedAt: sameTs,
    }),
  });
  expect(sCancelled.attemptById.get(cancelRetryId)).toBe(1);

  const sRetriedFromCancelled = applySessionTransferEvent(sCancelled, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: cancelRetryId,
      phase: "queued",
      updatedAt: sameTs,
    }),
  });
  expect(sRetriedFromCancelled.byId.get(cancelRetryId)?.phase).toBe("queued");
  expect(sRetriedFromCancelled.attemptById.get(cancelRetryId)).toBe(2);
  expect(sRetriedFromCancelled.activeByThreadKey.size).toBe(2);

  const sCancelledRetryFailedSameTs = applySessionTransferEvent(sRetriedFromCancelled, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: cancelRetryId,
      phase: "failed",
      updatedAt: sameTs,
      errorMessage: "failed after cancel retry",
    }),
  });
  expect(sCancelledRetryFailedSameTs.byId.get(cancelRetryId)?.phase).toBe("failed");
  expect(sCancelledRetryFailedSameTs.attemptById.get(cancelRetryId)).toBe(2);

  // 3. Same-millisecond `failed` <-> `cancelled` keeps existing in either order (no oscillation).
  const sFailedThenCancelled = applySessionTransferEvent(sFailed, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: retryId,
      phase: "cancelled",
      updatedAt: sameTs,
    }),
  });
  expect(sFailedThenCancelled).toBe(sFailed);
  expect(sFailedThenCancelled.byId.get(retryId)?.phase).toBe("failed");

  const sCancelledThenFailed = applySessionTransferEvent(sCancelled, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: cancelRetryId,
      phase: "failed",
      updatedAt: sameTs,
    }),
  });
  expect(sCancelledThenFailed).toBe(sCancelled);
  expect(sCancelledThenFailed.byId.get(cancelRetryId)?.phase).toBe("cancelled");

  // 4. Equivalent ISO instants with different timezone offsets are treated as tied (0),
  // rejecting phase regressions regardless of lexical offset spelling.
  const tzId = SessionTransferId.make("tx-tz-tie");
  const sUtc = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: tzId,
      phase: "transferring_workspace",
      updatedAt: IsoDateTime.make("2026-01-01T00:00:00.000Z"),
    }),
  });
  const sPlusOffsetRegression = applySessionTransferEvent(sUtc, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: tzId,
      phase: "exporting_source",
      updatedAt: IsoDateTime.make("2026-01-01T01:00:00.000+01:00"),
    }),
  });
  expect(sPlusOffsetRegression).toBe(sUtc);
  expect(sPlusOffsetRegression.byId.get(tzId)?.phase).toBe("transferring_workspace");

  const sMinusOffset = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: tzId,
      phase: "transferring_workspace",
      updatedAt: IsoDateTime.make("2025-12-31T19:00:00.000-05:00"),
    }),
  });
  const sUtcRegression = applySessionTransferEvent(sMinusOffset, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: tzId,
      phase: "exporting_source",
      updatedAt: IsoDateTime.make("2026-01-01T00:00:00.000Z"),
    }),
  });
  expect(sUtcRegression).toBe(sMinusOffset);
  expect(sUtcRegression.byId.get(tzId)?.phase).toBe("transferring_workspace");
});

it("increments attemptById when a snapshot observes a non-terminal retry from failed or cancelled and retains attempt on same-timestamp live failure", () => {
  const failedId = SessionTransferId.make("tx-snapshot-failed-retry");
  const cancelledId = SessionTransferId.make("tx-snapshot-cancelled-retry");
  const brandNewId = SessionTransferId.make("tx-snapshot-brand-new");
  const sameTs = IsoDateTime.make("2026-05-01T10:15:00.000Z");

  // Seed state with a live `failed` and a live `cancelled` transfer at attempt 1.
  let state = applySessionTransferEvent(EMPTY_SESSION_TRANSFERS_STATE, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: failedId,
      phase: "failed",
      updatedAt: sameTs,
      errorMessage: "first failure",
    }),
  });
  state = applySessionTransferEvent(state, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: cancelledId,
      sourceThreadId: ThreadId.make("thread-2"),
      destinationThreadId: ThreadId.make("thread-boat-2"),
      phase: "cancelled",
      updatedAt: sameTs,
    }),
  });
  expect(state.attemptById.get(failedId)).toBe(1);
  expect(state.attemptById.get(cancelledId)).toBe(1);

  // Snapshot keeping both in failed/cancelled must retain attempt 1 so historical failures stay suppressed.
  const stillTerminalSnapshot = applySessionTransferEvent(state, {
    _tag: "snapshot",
    transfers: [
      makeRecord({
        transferId: failedId,
        phase: "failed",
        updatedAt: sameTs,
        errorMessage: "first failure",
      }),
      makeRecord({
        transferId: cancelledId,
        sourceThreadId: ThreadId.make("thread-2"),
        destinationThreadId: ThreadId.make("thread-boat-2"),
        phase: "cancelled",
        updatedAt: sameTs,
      }),
    ],
  });
  expect(stillTerminalSnapshot.attemptById.get(failedId)).toBe(1);
  expect(stillTerminalSnapshot.attemptById.get(cancelledId)).toBe(1);

  // Resubscription snapshot showing both in non-terminal phases increments attemptById to 2,
  // while a brand-new snapshot entry starts at attempt 1.
  const retrySnapshot = applySessionTransferEvent(stillTerminalSnapshot, {
    _tag: "snapshot",
    transfers: [
      makeRecord({
        transferId: failedId,
        phase: "queued",
        updatedAt: sameTs,
      }),
      makeRecord({
        transferId: cancelledId,
        sourceThreadId: ThreadId.make("thread-2"),
        destinationThreadId: ThreadId.make("thread-boat-2"),
        phase: "transferring_workspace",
        updatedAt: sameTs,
      }),
      makeRecord({
        transferId: brandNewId,
        sourceThreadId: ThreadId.make("thread-3"),
        destinationThreadId: ThreadId.make("thread-boat-3"),
        phase: "queued",
        updatedAt: sameTs,
      }),
    ],
  });
  expect(retrySnapshot.originById.get(failedId)).toBe("snapshot");
  expect(retrySnapshot.attemptById.get(failedId)).toBe(2);
  expect(retrySnapshot.originById.get(cancelledId)).toBe("snapshot");
  expect(retrySnapshot.attemptById.get(cancelledId)).toBe(2);
  expect(retrySnapshot.attemptById.get(brandNewId)).toBe(1);

  // Subsequent live `failed` updates at the exact same timestamp retain attempt 2.
  const afterLiveFailed1 = applySessionTransferEvent(retrySnapshot, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: failedId,
      phase: "failed",
      updatedAt: sameTs,
      errorMessage: "retry failed in same ms",
    }),
  });
  expect(afterLiveFailed1.originById.get(failedId)).toBe("live");
  expect(afterLiveFailed1.byId.get(failedId)?.phase).toBe("failed");
  expect(afterLiveFailed1.attemptById.get(failedId)).toBe(2);

  const afterLiveFailed2 = applySessionTransferEvent(afterLiveFailed1, {
    _tag: "updated",
    transfer: makeRecord({
      transferId: cancelledId,
      sourceThreadId: ThreadId.make("thread-2"),
      destinationThreadId: ThreadId.make("thread-boat-2"),
      phase: "failed",
      updatedAt: sameTs,
      errorMessage: "cancelled retry failed in same ms",
    }),
  });
  expect(afterLiveFailed2.originById.get(cancelledId)).toBe("live");
  expect(afterLiveFailed2.byId.get(cancelledId)?.phase).toBe("failed");
  expect(afterLiveFailed2.attemptById.get(cancelledId)).toBe(2);
});
