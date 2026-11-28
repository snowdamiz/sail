import { thrownErrorMessage } from "@t3tools/client-runtime/errors";
import {
  isAtomCommandInterrupted,
  runAtomCommand,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import {
  AuthOrchestrationReadScope,
  EnvironmentId,
  TrimmedNonEmptyString,
  type ScopedThreadRef,
  type SessionTransferDirection,
  type SessionTransferPreflightResult,
  type SessionTransferTarget,
} from "@t3tools/contracts";
import { msg } from "gt-react";

import type { MachineState, MachineView, UiState } from "../components/boats/types";
import {
  beginSessionTransferRequest,
  isCurrentSessionTransferRequest,
  openSessionTransferDialog,
} from "../components/SessionTransferDialog";
import type {
  ThreadActionMenuBoatMachineState,
  ThreadActionMenuBoatTarget,
  ThreadActionMenuId,
  ThreadActionMenuSessionTransferState,
} from "../components/threadActionMenu.logic";
import { stackedThreadToast, toastManager } from "../components/ui/toast";
import { m } from "../i18n/messages";
import { appAtomRegistry, subscribeAtomChanges } from "../rpc/atomRegistry";
import { boatsEnvironment } from "../state/boats";
import { environmentServerConfigsAtom } from "../state/server";
import { readEnvironmentScope } from "../state/session";
import {
  readActiveSessionTransfer,
  readSessionTransferCoordinatorId,
  sessionTransferEnvironment,
} from "../state/sessionTransfers";

export interface ResolvedSessionTransferMenuContext {
  readonly coordinatorId: EnvironmentId;
  readonly menuState: ThreadActionMenuSessionTransferState;
}

interface BoatsMachinesCacheEntry {
  machines: ReadonlyArray<MachineView> | null;
  inFlight: Promise<void> | null;
}

const boatsMachinesCache = new Map<EnvironmentId, BoatsMachinesCacheEntry>();
const boatsMachinesListeners = new Set<() => void>();
let boatsMachinesCacheGeneration = 0;

function notifyBoatsMachinesListeners(): void {
  for (const listener of boatsMachinesListeners) {
    listener();
  }
}

export function subscribeSessionTransferMenuUpdates(listener: () => void): () => void {
  boatsMachinesListeners.add(listener);
  const unsubscribeConfigs = subscribeAtomChanges(environmentServerConfigsAtom, (configs) => {
    const coordinatorId = readSessionTransferCoordinatorId();
    if (coordinatorId !== null && configs.get(coordinatorId)?.hasConfiguredBoats !== true) {
      boatsMachinesCache.delete(coordinatorId);
    }
    listener();
  });
  return () => {
    boatsMachinesListeners.delete(listener);
    unsubscribeConfigs();
  };
}

export function clearSessionTransferBoatsCache(): void {
  boatsMachinesCacheGeneration += 1;
  boatsMachinesCache.clear();
  notifyBoatsMachinesListeners();
}

const VALID_MACHINE_STATES: ReadonlySet<string> = new Set<MachineState>([
  "idle",
  "working",
  "asleep",
  "sleeping",
  "waking",
  "creating",
  "error",
  "missing",
  "unknown",
]);

function normalizeMachineState(state: string | undefined): ThreadActionMenuBoatMachineState {
  if (state !== undefined && VALID_MACHINE_STATES.has(state)) {
    return state as ThreadActionMenuBoatMachineState;
  }
  return "unknown";
}

function isBoatEnvironmentConfig(
  environmentId: EnvironmentId,
  coordinatorId: EnvironmentId,
  portableProviderAuthSync: boolean | undefined,
): boolean {
  return environmentId !== coordinatorId && portableProviderAuthSync === false;
}

function extractMachinesFromUiState(data: unknown): ReadonlyArray<MachineView> {
  if (typeof data !== "object" || data === null || !("machines" in data)) {
    return [];
  }
  const machines = (data as Partial<UiState>).machines;
  return Array.isArray(machines) ? machines : [];
}

function areMachineListsEquivalent(
  left: ReadonlyArray<MachineView>,
  right: ReadonlyArray<MachineView>,
): boolean {
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index += 1) {
    const a = left[index]!;
    const b = right[index]!;
    if (
      a.id !== b.id ||
      a.name !== b.name ||
      a.state !== b.state ||
      a.environmentId !== b.environmentId
    ) {
      return false;
    }
  }
  return true;
}

function ensureBoatsStateWarm(coordinatorId: EnvironmentId, forceRefresh: boolean): void {
  let entry = boatsMachinesCache.get(coordinatorId);
  if (entry?.inFlight !== null && entry !== undefined) {
    return;
  }
  if (!forceRefresh && entry?.machines !== null && entry !== undefined) {
    return;
  }

  const capturedGeneration = boatsMachinesCacheGeneration;
  if (!entry) {
    entry = { machines: null, inFlight: null };
    boatsMachinesCache.set(coordinatorId, entry);
  }
  const currentEntry = entry;

  const request = runAtomCommand(
    appAtomRegistry,
    boatsEnvironment.invoke,
    { environmentId: coordinatorId, input: { command: "get_state" } },
    { reportFailure: false },
  )
    .then((stateResult) => {
      if (boatsMachinesCacheGeneration !== capturedGeneration) return;
      if (boatsMachinesCache.get(coordinatorId) !== currentEntry) return;
      currentEntry.inFlight = null;
      if (
        appAtomRegistry.get(environmentServerConfigsAtom).get(coordinatorId)?.hasConfiguredBoats !==
        true
      ) {
        boatsMachinesCache.delete(coordinatorId);
        notifyBoatsMachinesListeners();
        return;
      }
      if (stateResult._tag === "Success") {
        const previousMachines = currentEntry.machines;
        const nextMachines = extractMachinesFromUiState(stateResult.value.data);
        currentEntry.machines = nextMachines;
        if (
          previousMachines === null ||
          !areMachineListsEquivalent(previousMachines, nextMachines)
        ) {
          notifyBoatsMachinesListeners();
        }
      } else if (currentEntry.machines === null) {
        notifyBoatsMachinesListeners();
      }
    })
    .catch(() => {
      if (boatsMachinesCacheGeneration !== capturedGeneration) return;
      if (boatsMachinesCache.get(coordinatorId) !== currentEntry) return;
      currentEntry.inFlight = null;
      if (currentEntry.machines === null) {
        notifyBoatsMachinesListeners();
      }
    });

  currentEntry.inFlight = request;
}

function buildBoatTargetsFromMachines(
  machines: ReadonlyArray<MachineView>,
  sourceEnvironmentId: EnvironmentId,
): ReadonlyArray<ThreadActionMenuBoatTarget> {
  const boatTargetsByKey = new Map<string, ThreadActionMenuBoatTarget>();
  for (const machine of machines) {
    const trimmedId = typeof machine.id === "string" ? machine.id.trim() : "";
    if (trimmedId.length === 0) continue;
    if (machine.environmentId === sourceEnvironmentId) continue;
    boatTargetsByKey.set(trimmedId, {
      machineId: trimmedId,
      name: machine.name,
      state: normalizeMachineState(machine.state),
      environmentId: machine.environmentId,
    });
  }
  return [...boatTargetsByKey.values()];
}

// Synchronous cache read so opening a thread menu never blocks on sail-boatd.
// Pass `{ revalidate: true }` on menu open to trigger a deduplicated background `get_state`
// refresh (stale-while-revalidate) while still returning cached/loading state immediately.
export function resolveSessionTransferMenuContext(
  threadRef: ScopedThreadRef,
  options?: { readonly revalidate?: boolean },
): ResolvedSessionTransferMenuContext | null {
  const coordinatorId = readSessionTransferCoordinatorId();
  if (coordinatorId === null) return null;

  const configs = appAtomRegistry.get(environmentServerConfigsAtom);
  const coordinatorConfig = configs.get(coordinatorId);
  if (coordinatorConfig?.sessionTransfer !== true) return null;

  const hasConfiguredBoats = coordinatorConfig.hasConfiguredBoats === true;
  if (!hasConfiguredBoats) {
    boatsMachinesCache.delete(coordinatorId);
  }

  const cachedEntry = hasConfiguredBoats ? boatsMachinesCache.get(coordinatorId) : undefined;
  const cachedMachines = cachedEntry?.machines ?? null;
  const sourcePortableProviderAuthSync = configs.get(
    threadRef.environmentId,
  )?.portableProviderAuthSync;

  const sourceMatchesBoatMachine =
    cachedMachines?.some((machine) => machine.environmentId === threadRef.environmentId) ?? false;
  const sourceIsBoat =
    sourceMatchesBoatMachine ||
    isBoatEnvironmentConfig(threadRef.environmentId, coordinatorId, sourcePortableProviderAuthSync);

  if (sourceIsBoat) {
    return {
      coordinatorId,
      menuState: {
        sourceIsBoat: true,
        isTransferring: readActiveSessionTransfer(threadRef) !== null,
        canMoveToLocal: true,
        boatTargets: [],
      },
    };
  }

  // Only threads on the local coordinator can initiate `local_to_boat` transfers.
  if (threadRef.environmentId !== coordinatorId) {
    return null;
  }

  if (!hasConfiguredBoats || !readEnvironmentScope(coordinatorId, AuthOrchestrationReadScope)) {
    return null;
  }

  const shouldRevalidate = options?.revalidate === true;

  if (cachedMachines !== null) {
    if (shouldRevalidate) {
      ensureBoatsStateWarm(coordinatorId, true);
    }
    const boatTargets = buildBoatTargetsFromMachines(cachedMachines, threadRef.environmentId);
    if (boatTargets.length === 0) {
      return null;
    }
    return {
      coordinatorId,
      menuState: {
        sourceIsBoat: false,
        isTransferring: readActiveSessionTransfer(threadRef) !== null,
        canMoveToLocal: false,
        boatTargets,
      },
    };
  }

  if (shouldRevalidate) {
    ensureBoatsStateWarm(coordinatorId, false);
  }

  if (boatsMachinesCache.get(coordinatorId)?.inFlight == null) {
    return null;
  }

  return {
    coordinatorId,
    menuState: {
      sourceIsBoat: false,
      isTransferring: readActiveSessionTransfer(threadRef) !== null,
      canMoveToLocal: false,
      boatTargets: [],
      isLoadingBoats: true,
    },
  };
}

export function isSessionTransferMenuAction(action: ThreadActionMenuId): boolean {
  return action === "move-to-local" || action.startsWith("move-to-boat:");
}

export function preflightNeedsDialog(preflight: SessionTransferPreflightResult): boolean {
  return (
    !preflight.ready ||
    preflight.unsupportedReason !== null ||
    preflight.needsProjectSelection ||
    preflight.needsCloneDestination ||
    preflight.needsModelSelection ||
    preflight.needsRunningConfirmation ||
    preflight.warnings.length > 0
  );
}

export async function dispatchSessionTransferMenuAction(input: {
  readonly action: ThreadActionMenuId;
  readonly context: ResolvedSessionTransferMenuContext | null;
  readonly threadRef: ScopedThreadRef;
  readonly threadTitle: string;
}): Promise<boolean> {
  if (!isSessionTransferMenuAction(input.action)) return false;
  const context = input.context;
  if (context === null) return true;

  let direction: SessionTransferDirection;
  let target: SessionTransferTarget;
  let targetLabel: string;

  if (input.action === "move-to-local") {
    direction = "boat_to_local";
    target = { kind: "local", environmentId: context.coordinatorId };
    targetLabel = m(msg("Local"));
  } else {
    // Boat threads only transfer back to Local (`boat_to_local`), never `local_to_boat`.
    if (context.menuState.sourceIsBoat) return true;
    const machineId = input.action.slice("move-to-boat:".length);
    const boat = context.menuState.boatTargets.find(
      (candidate) => candidate.machineId === machineId,
    );
    if (boat === undefined) return true;
    const trimmedMachineId = boat.machineId.trim();
    if (trimmedMachineId.length === 0) return true;

    // Re-check live coordinator config and live Boats cache at selection time so
    // a stale open menu can never issue `preflight` for a deleted Boat.
    const liveCoordinatorConfig = appAtomRegistry
      .get(environmentServerConfigsAtom)
      .get(context.coordinatorId);
    if (
      liveCoordinatorConfig?.sessionTransfer !== true ||
      liveCoordinatorConfig.hasConfiguredBoats !== true
    ) {
      boatsMachinesCache.delete(context.coordinatorId);
      return true;
    }
    const liveMachines = boatsMachinesCache.get(context.coordinatorId)?.machines ?? null;
    const liveMachine = liveMachines?.find(
      (candidate) =>
        typeof candidate.id === "string" &&
        candidate.id.trim() === trimmedMachineId &&
        candidate.environmentId !== input.threadRef.environmentId,
    );
    if (liveMachine === undefined) return true;

    const trimmedName = liveMachine.name.trim() || boat.name.trim();
    const liveEnvId =
      typeof liveMachine.environmentId === "string" && liveMachine.environmentId.length > 0
        ? liveMachine.environmentId
        : boat.environmentId;
    const envId =
      typeof liveEnvId === "string" && liveEnvId.length > 0
        ? EnvironmentId.make(liveEnvId)
        : undefined;
    direction = "local_to_boat";
    target = {
      kind: "boat",
      machineId: TrimmedNonEmptyString.make(trimmedMachineId),
      ...(trimmedName.length > 0 ? { machineName: TrimmedNonEmptyString.make(trimmedName) } : {}),
      ...(envId !== undefined ? { environmentId: envId } : {}),
    };
    targetLabel = trimmedName.length > 0 ? trimmedName : trimmedMachineId;
  }

  const requestId = beginSessionTransferRequest();

  const preflightResult = await runAtomCommand(
    appAtomRegistry,
    sessionTransferEnvironment.preflight,
    {
      environmentId: context.coordinatorId,
      input: {
        direction,
        sourceEnvironmentId: input.threadRef.environmentId,
        sourceThreadId: input.threadRef.threadId,
        target,
      },
    },
    { reportFailure: false },
  );

  if (!isCurrentSessionTransferRequest(requestId)) {
    return true;
  }

  if (preflightResult._tag === "Failure") {
    if (!isAtomCommandInterrupted(preflightResult)) {
      toastManager.add(
        stackedThreadToast({
          type: "error",
          title: m(msg("Could not check session transfer")),
          description:
            thrownErrorMessage(squashAtomCommandFailure(preflightResult), m) ??
            m(msg("An error occurred.")),
        }),
      );
    }
    return true;
  }

  const preflight = preflightResult.value;
  if (preflightNeedsDialog(preflight)) {
    openSessionTransferDialog(
      {
        coordinatorId: context.coordinatorId,
        direction,
        sourceThreadRef: input.threadRef,
        sourceThreadTitle: input.threadTitle,
        target,
        targetLabel,
        preflight,
      },
      requestId,
    );
    return true;
  }

  const startResult = await runAtomCommand(
    appAtomRegistry,
    sessionTransferEnvironment.start,
    {
      environmentId: context.coordinatorId,
      input: {
        direction,
        sourceEnvironmentId: input.threadRef.environmentId,
        sourceThreadId: input.threadRef.threadId,
        target,
        ...(preflight.resolvedTargetProjectId
          ? { targetProjectId: preflight.resolvedTargetProjectId }
          : {}),
        ...(preflight.resolvedModelSelection
          ? { modelSelectionOverride: preflight.resolvedModelSelection }
          : {}),
        autoResume: preflight.sourceState?.wasRunning === true,
      },
    },
    { reportFailure: false },
  );

  if (!isCurrentSessionTransferRequest(requestId)) {
    return true;
  }

  if (startResult._tag === "Failure" && !isAtomCommandInterrupted(startResult)) {
    toastManager.add(
      stackedThreadToast({
        type: "error",
        title: m(msg("Failed to start session transfer")),
        description:
          thrownErrorMessage(squashAtomCommandFailure(startResult), m) ??
          m(msg("An error occurred.")),
      }),
    );
  }
  return true;
}
