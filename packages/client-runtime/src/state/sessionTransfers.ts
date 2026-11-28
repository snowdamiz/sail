import {
  isTerminalSessionTransferPhase,
  type ScopedThreadRef,
  type SessionTransferId,
  type SessionTransferPhase,
  type SessionTransferProgressEvent,
  type SessionTransferRecord,
  WS_METHODS,
} from "@t3tools/contracts";
import * as Stream from "effect/Stream";
import type { Atom } from "effect/reactivity";

import type { EnvironmentRegistry } from "../connection/registry.ts";
import { scopedThreadKey } from "../environment/index.ts";
import { sessionTransfer as sessionTransferRpc } from "../rpc/client.ts";
import { createEnvironmentRpcCommand, createEnvironmentSubscriptionAtomFamily } from "./runtime.ts";

export type SessionTransferRecordOrigin = "snapshot" | "live";

export interface SessionTransfersState {
  readonly transfers: ReadonlyArray<SessionTransferRecord>;
  readonly byId: ReadonlyMap<SessionTransferId, SessionTransferRecord>;
  readonly originById: ReadonlyMap<SessionTransferId, SessionTransferRecordOrigin>;
  readonly attemptById: ReadonlyMap<SessionTransferId, number>;
  readonly activeByThreadKey: ReadonlyMap<string, SessionTransferRecord>;
  readonly receivedSnapshot: boolean;
}

export const EMPTY_SESSION_TRANSFERS_STATE: SessionTransfersState = {
  transfers: [],
  byId: new Map(),
  originById: new Map(),
  attemptById: new Map(),
  activeByThreadKey: new Map(),
  receivedSnapshot: false,
};

const PHASE_RANK: Record<SessionTransferPhase, number> = {
  queued: 0,
  waking_target: 1,
  pausing_source: 2,
  exporting_source: 3,
  preparing_target_project: 4,
  transferring_workspace: 5,
  transferring_attachments: 6,
  committing_target: 7,
  resuming_target: 8,
  finalizing_source: 9,
  failed: 10,
  cancelled: 10,
  completed: 11,
};

function compareIsoTimestamps(left: string, right: string): number {
  const leftMs = Date.parse(left);
  const rightMs = Date.parse(right);
  if (Number.isFinite(leftMs) && Number.isFinite(rightMs)) {
    return Math.sign(leftMs - rightMs);
  }
  return left.localeCompare(right);
}

function isRetryPhaseTransition(
  previous: SessionTransferRecord | undefined,
  next: SessionTransferRecord,
): boolean {
  return (
    previous !== undefined &&
    (previous.phase === "failed" || previous.phase === "cancelled") &&
    !isTerminalSessionTransferPhase(next.phase)
  );
}

function shouldIgnoreTransferUpdate(
  existing: SessionTransferRecord,
  incoming: SessionTransferRecord,
): boolean {
  // `completed` is strictly absorbing: once completed, never revert to a non-completed phase.
  if (existing.phase === "completed" && incoming.phase !== "completed") {
    return true;
  }

  const timeComparison = compareIsoTimestamps(incoming.updatedAt, existing.updatedAt);
  if (timeComparison < 0) {
    return true;
  }
  if (timeComparison === 0) {
    // Allow valid retries of failed or cancelled transfers that re-enter `queued` within the same millisecond.
    if (
      (existing.phase === "failed" || existing.phase === "cancelled") &&
      incoming.phase === "queued"
    ) {
      return false;
    }
    // Block oscillation between different terminal phases (e.g. failed <-> cancelled) at the same timestamp.
    if (
      isTerminalSessionTransferPhase(existing.phase) &&
      isTerminalSessionTransferPhase(incoming.phase) &&
      incoming.phase !== existing.phase
    ) {
      return true;
    }
    if (PHASE_RANK[incoming.phase] < PHASE_RANK[existing.phase]) {
      return true;
    }
  }

  return false;
}

function buildState(
  transfers: ReadonlyArray<SessionTransferRecord>,
  receivedSnapshot: boolean,
  originById: ReadonlyMap<SessionTransferId, SessionTransferRecordOrigin>,
  attemptById: ReadonlyMap<SessionTransferId, number>,
): SessionTransfersState {
  const byId = new Map<SessionTransferId, SessionTransferRecord>();
  const activeByThreadKey = new Map<string, SessionTransferRecord>();

  for (const transfer of transfers) {
    byId.set(transfer.transferId, transfer);
    if (!isTerminalSessionTransferPhase(transfer.phase)) {
      const sourceKey = scopedThreadKey({
        environmentId: transfer.sourceEnvironmentId,
        threadId: transfer.sourceThreadId,
      });
      if (!activeByThreadKey.has(sourceKey)) {
        activeByThreadKey.set(sourceKey, transfer);
      }
      if (transfer.destinationEnvironmentId !== null && transfer.destinationThreadId !== null) {
        const destinationKey = scopedThreadKey({
          environmentId: transfer.destinationEnvironmentId,
          threadId: transfer.destinationThreadId,
        });
        if (!activeByThreadKey.has(destinationKey)) {
          activeByThreadKey.set(destinationKey, transfer);
        }
      }
    }
  }

  return {
    transfers,
    byId,
    originById,
    attemptById,
    activeByThreadKey,
    receivedSnapshot,
  };
}

export function applySessionTransferEvent(
  state: SessionTransfersState,
  event: SessionTransferProgressEvent,
): SessionTransfersState {
  if (event._tag === "snapshot") {
    const sorted = [...event.transfers].sort((left, right) =>
      compareIsoTimestamps(right.updatedAt, left.updatedAt),
    );
    const originById = new Map<SessionTransferId, SessionTransferRecordOrigin>();
    const attemptById = new Map<SessionTransferId, number>();
    for (const transfer of sorted) {
      originById.set(transfer.transferId, "snapshot");
      const previousTransfer = state.byId.get(transfer.transferId);
      const previousAttempt = state.attemptById.get(transfer.transferId) ?? 1;
      const nextAttempt = isRetryPhaseTransition(previousTransfer, transfer)
        ? previousAttempt + 1
        : previousAttempt;
      attemptById.set(transfer.transferId, nextAttempt);
    }
    return buildState(sorted, true, originById, attemptById);
  }

  const next = event.transfer;
  const existing = state.byId.get(next.transferId);
  if (existing !== undefined && shouldIgnoreTransferUpdate(existing, next)) {
    return state;
  }

  const existingIndex = state.transfers.findIndex((item) => item.transferId === next.transferId);
  const transfers =
    existingIndex === -1
      ? [next, ...state.transfers]
      : [
          next,
          ...state.transfers.slice(0, existingIndex),
          ...state.transfers.slice(existingIndex + 1),
        ];
  const originById = new Map(state.originById);
  originById.set(next.transferId, "live");
  const attemptById = new Map(state.attemptById);
  const previousAttempt = state.attemptById.get(next.transferId) ?? 1;
  attemptById.set(
    next.transferId,
    existing === undefined
      ? 1
      : isRetryPhaseTransition(existing, next)
        ? previousAttempt + 1
        : previousAttempt,
  );
  return buildState(transfers, state.receivedSnapshot, originById, attemptById);
}

export const foldSessionTransferEvents = <E, R>(
  events: Stream.Stream<SessionTransferProgressEvent, E, R>,
): Stream.Stream<SessionTransfersState, E, R> =>
  events.pipe(Stream.scan(() => EMPTY_SESSION_TRANSFERS_STATE, applySessionTransferEvent));

export function findActiveTransferForThread(
  state: SessionTransfersState,
  threadRef: ScopedThreadRef,
): SessionTransferRecord | null {
  return state.activeByThreadKey.get(scopedThreadKey(threadRef)) ?? null;
}

export function createSessionTransferEnvironmentAtoms<R, E>(
  runtime: Atom.AtomRuntime<EnvironmentRegistry | R, E>,
) {
  return {
    transfers: createEnvironmentSubscriptionAtomFamily(runtime, {
      label: "environment-data:session-transfers:stream",
      idleTtlMs: 0,
      subscribe: (_input: Record<string, never>) =>
        sessionTransferRpc.subscribe().pipe(foldSessionTransferEvents),
    }),
    preflight: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:session-transfers:preflight",
      tag: WS_METHODS.sessionTransferPreflight,
      execute: (input) => sessionTransferRpc.preflight(input),
    }),
    start: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:session-transfers:start",
      tag: WS_METHODS.sessionTransferStart,
      execute: (input) => sessionTransferRpc.start(input),
    }),
    cancel: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:session-transfers:cancel",
      tag: WS_METHODS.sessionTransferCancel,
      execute: (input) => sessionTransferRpc.cancel(input),
    }),
    retry: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:session-transfers:retry",
      tag: WS_METHODS.sessionTransferRetry,
      execute: (input) => sessionTransferRpc.retry(input),
    }),
    list: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:session-transfers:list",
      tag: WS_METHODS.sessionTransferList,
      execute: (input) => sessionTransferRpc.list(input),
    }),
  };
}
