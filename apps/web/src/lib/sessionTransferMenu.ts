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
import { appAtomRegistry } from "../rpc/atomRegistry";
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
let boatsMachinesCacheGeneration = 0;

export function clearSessionTransferBoatsCache(): void {
  boatsMachinesCacheGeneration += 1;
  boatsMachinesCache.clear();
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

function ensureBoatsStateWarm(coordinatorId: EnvironmentId): void {
  let entry = boatsMachinesCache.get(coordinatorId);
  if (entry?.machines !== null && entry !== undefined) {
    return;
  }
  if (entry?.inFlight !== null && entry !== undefined) {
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
      if (stateResult._tag === "Success") {
        currentEntry.machines = extractMachinesFromUiState(stateResult.value.data);
      }
    })
    .catch(() => {
      if (boatsMachinesCacheGeneration !== capturedGeneration) return;
      if (boatsMachinesCache.get(coordinatorId) !== currentEntry) return;
      currentEntry.inFlight = null;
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
export function resolveSessionTransferMenuContext(
  threadRef: ScopedThreadRef,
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

  if (cachedMachines !== null) {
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

  ensureBoatsStateWarm(coordinatorId);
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
    const trimmedName = boat.name.trim();
    const envId =
      typeof boat.environmentId === "string" && boat.environmentId.length > 0
        ? EnvironmentId.make(boat.environmentId)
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
