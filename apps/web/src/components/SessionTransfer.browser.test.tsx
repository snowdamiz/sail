import { createMemoryHistory } from "@tanstack/react-router";
import {
  BoatError,
  EnvironmentId,
  IsoDateTime,
  ProjectId,
  ProviderDriverKind,
  ProviderInstanceId,
  SessionTransferId,
  ThreadId,
  TrimmedNonEmptyString,
  WS_METHODS,
  type ContextMenuItem,
  type DesktopBridge,
  type SessionTransferCancelInput,
  type SessionTransferPreflightInput,
  type SessionTransferPreflightResult,
  type SessionTransferProgressEvent,
  type SessionTransferRecord,
  type SessionTransferRetryInput,
  type SessionTransferStartInput,
} from "@t3tools/contracts";
import { DEFAULT_CLIENT_SETTINGS } from "@t3tools/contracts/settings";
import type * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import { AsyncResult } from "effect/reactivity";
import * as Stream from "effect/Stream";
import { expect, it, vi } from "vite-plus/test";
import { page, userEvent } from "vite-plus/test/browser";

import { AppRoot } from "~/AppRoot";
import { environmentCatalog } from "~/connection/catalog";
import { connectionAtomRuntime } from "~/connection/runtime";
import { __setClientSettingsForTests } from "~/hooks/useSettings";
import stylesheet from "~/index.css?inline";
import {
  clearSessionTransferBoatsCache,
  dispatchSessionTransferMenuAction,
  preflightNeedsDialog,
  resolveSessionTransferMenuContext,
  type ResolvedSessionTransferMenuContext,
} from "~/lib/sessionTransferMenu";
import { getRouter } from "~/router";
import { appAtomRegistry } from "~/rpc/atomRegistry";
import { environmentServerConfigsAtom } from "~/state/server";
import { sessionTransferEnvironment } from "~/state/sessionTransfers";
import {
  answerRpc,
  emitServerConfigOverrides,
  ENVIRONMENT_ID,
  installFakeEnvironment,
  PROJECT_ID,
  registerFakeCatalogEnvironment,
  threadWithHistory,
  type FakeDriver,
} from "../../test/fakeEnvironment";
import { render } from "../../test/render";
import { openSessionTransferDialog } from "./SessionTransferDialog";
import { __setSessionTransferCatalogWaitTimeoutForTests } from "./SessionTransferToasts";
import type { PairFromLinkOutcome } from "./desktop/DesktopWebLinkCoordinator";
import { toastManager } from "./ui/toast";

vi.mock("../../../../packages/client-runtime/src/connection/driver.ts", async (importOriginal) => {
  const [actual, { fakeDriver }, Layer] = await Promise.all([
    importOriginal<{ readonly ConnectionDriver: Context.Key<unknown, FakeDriver> }>(),
    import("../../test/fakeEnvironment"),
    import("effect/Layer"),
  ]);
  return { ...actual, layer: Layer.succeed(actual.ConnectionDriver, fakeDriver) };
});

vi.mock(import("~/rpc/requestLatencyState"), async (original) => ({
  ...(await original()),
  trackRpcRequestSent: () => {},
}));

const testHooks = vi.hoisted(() => ({
  pairFromLinkOverride: null as
    | ((pairingUrl: string, expectedEnvironmentId?: EnvironmentId) => Promise<PairFromLinkOutcome>)
    | null,
}));

vi.mock(import("./desktop/DesktopWebLinkCoordinator"), async (importOriginal) => {
  const actual = await importOriginal();
  return {
    ...actual,
    usePairFromLink: (
      ...args: Parameters<typeof actual.usePairFromLink>
    ): ReturnType<typeof actual.usePairFromLink> => {
      const realPairFromLink = actual.usePairFromLink(...args);
      return async (pairingUrl, expectedEnvironmentId) => {
        if (testHooks.pairFromLinkOverride !== null) {
          return await testHooks.pairFromLinkOverride(pairingUrl, expectedEnvironmentId);
        }
        return await realPairFromLink(pairingUrl, expectedEnvironmentId);
      };
    },
  };
});

const AT = IsoDateTime.make("2026-03-17T19:12:28.000Z");

function makeTransferRecord(
  overrides: Partial<SessionTransferRecord> & {
    readonly transferId: SessionTransferId;
    readonly sourceThreadId: ThreadId;
    readonly phase: SessionTransferRecord["phase"];
  },
): SessionTransferRecord {
  return {
    direction: "local_to_boat",
    sourceEnvironmentId: ENVIRONMENT_ID,
    sourceEnvironmentName: TrimmedNonEmptyString.make("Local"),
    sourceMachineId: null,
    sourceProjectId: PROJECT_ID,
    destinationEnvironmentId: ENVIRONMENT_ID,
    destinationEnvironmentName: TrimmedNonEmptyString.make("skiff"),
    destinationMachineId: TrimmedNonEmptyString.make("skiff"),
    destinationProjectId: PROJECT_ID,
    destinationThreadId: ThreadId.make("dest-thread"),
    phaseDetail: null,
    sourceWasRunning: false,
    autoResume: false,
    hadPendingRuntimeRequest: false,
    destinationBranch: null,
    destinationWorktreePath: null,
    modelSelectionOverride: null,
    cloneDestinationPath: null,
    warnings: [],
    errorMessage: null,
    createdAt: AT,
    updatedAt: AT,
    completedAt: null,
    ...overrides,
  };
}

function makeMachine(overrides: {
  readonly id: string;
  readonly name: string;
  readonly state: string;
  readonly environmentId?: string | null;
}) {
  return {
    id: overrides.id,
    environmentId: overrides.environmentId ?? null,
    name: overrides.name,
    size: "small",
    state: overrides.state,
    detail: "",
    countdown: null,
    paired: true,
    signedOut: [],
    projects: [],
    keepAwakeUntil: null,
    keepAwakeForever: false,
    waiting: false,
  };
}

async function mountDesktopStage(): Promise<AsyncDisposable> {
  const previous = { width: window.innerWidth, height: window.innerHeight };
  const style = document.createElement("style");
  style.textContent = stylesheet;
  document.head.append(style);
  await page.viewport(1400, 900);
  return {
    async [Symbol.asyncDispose]() {
      style.remove();
      await page.viewport(previous.width, previous.height);
    },
  };
}

function setupSettings() {
  __setClientSettingsForTests({
    ...DEFAULT_CLIENT_SETTINGS,
    onboardingCompletedAt: "2026-01-01T00:00:00.000Z",
  });
}

function scheduleNextTurn(task: () => void): void {
  const channel = new MessageChannel();
  channel.port1.onmessage = () => {
    channel.port1.close();
    channel.port2.close();
    task();
  };
  channel.port2.postMessage(null);
}

function registerCatalogEnvironment(
  environmentId: EnvironmentId,
  options?: { readonly enabled?: boolean },
): Promise<() => Promise<void>> {
  return registerFakeCatalogEnvironment({
    atomRegistry: appAtomRegistry,
    runtime: connectionAtomRuntime,
    environmentId,
    ...(options?.enabled === undefined ? {} : { enabled: options.enabled }),
  });
}

async function warmBoatsCache(
  threadId: ThreadId,
  machines: ReadonlyArray<ReturnType<typeof makeMachine>>,
): Promise<void> {
  clearSessionTransferBoatsCache();
  using _boatsInvoke = answerRpc(WS_METHODS.boatsInvoke, () =>
    Effect.succeed({ data: { machines } }),
  );
  resolveSessionTransferMenuContext(
    { environmentId: ENVIRONMENT_ID, threadId },
    { revalidate: true },
  );
  await vi.waitFor(() => {
    const resolved = resolveSessionTransferMenuContext({
      environmentId: ENVIRONMENT_ID,
      threadId,
    });
    expect(resolved?.menuState.boatTargets.map((target) => target.machineId)).toEqual(
      machines.map((machine) => machine.id),
    );
  });
}

it("hides Move to Boat and never touches sail-boatd on Sidebar or Chat Header menus when hasConfiguredBoats is false", async () => {
  const sourceThread = threadWithHistory("alpha", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: false, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let boatsSubscribed = false;
  let boatsInvoked = false;
  using _boatsSub = answerRpc(WS_METHODS.subscribeBoats, () => {
    boatsSubscribed = true;
    return Stream.never;
  });
  using _boatsInvoke = answerRpc(WS_METHODS.boatsInvoke, () => {
    boatsInvoked = true;
    return Effect.succeed({ data: { machines: [] } });
  });
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );

  const router = getRouter(createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/alpha`] }));
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  // Sidebar context menu
  const row = page.getByText("Thread alpha").first();
  await expect.element(row).toBeVisible();
  await userEvent.click(row, { button: "right" });

  await expect.element(page.getByRole("menuitem", { name: "Archive thread" })).toBeVisible();
  expect(page.getByRole("menuitem", { name: /Move to Boat/i }).query()).toBeNull();
  await userEvent.keyboard("{Escape}");

  // Chat Header action menu
  await userEvent.click(page.getByRole("button", { name: "Thread actions for Thread alpha" }));
  await expect.element(page.getByRole("menuitem", { name: "Archive thread" })).toBeVisible();
  expect(page.getByRole("menuitem", { name: /Move to Boat/i }).query()).toBeNull();

  expect(boatsSubscribed).toBe(false);
  expect(boatsInvoked).toBe(false);
});

it("keeps Sidebar and Chat Header menus non-blocking while get_state is pending, caches targets with zero extra RPCs, and sends real machineId", async () => {
  const sourceThread = threadWithHistory("beta", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let boatsSubscribed = false;
  const boatsCommands: unknown[] = [];
  const preflightCalls: SessionTransferPreflightInput[] = [];
  const startCalls: SessionTransferStartInput[] = [];
  const getStateGate = Promise.withResolvers<{ readonly data: { readonly machines: unknown[] } }>();

  using _boatsSub = answerRpc(WS_METHODS.subscribeBoats, () => {
    boatsSubscribed = true;
    return Stream.never;
  });
  using _boatsInvoke = answerRpc(WS_METHODS.boatsInvoke, (input: unknown) => {
    boatsCommands.push(input);
    return Effect.promise(() => getStateGate.promise);
  });
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _preflight = answerRpc(
    WS_METHODS.sessionTransferPreflight,
    (input: SessionTransferPreflightInput) => {
      preflightCalls.push(input);
      const result: SessionTransferPreflightResult = {
        ready: false,
        warnings: ["Untracked build artifacts will not be transferred."],
        needsProjectSelection: true,
        candidateProjects: [
          {
            projectId: ProjectId.make("boat-proj-1"),
            name: "sail-main",
            workspaceRoot: TrimmedNonEmptyString.make("/home/dev/sail-main"),
            matchReason: "repository_identity",
          },
          {
            projectId: ProjectId.make("boat-proj-2"),
            name: "sail-alt",
            workspaceRoot: TrimmedNonEmptyString.make("/home/dev/sail-alt"),
            matchReason: "repository_identity",
          },
        ],
        needsCloneDestination: false,
        needsModelSelection: true,
        availableModels: [
          {
            instanceId: ProviderInstanceId.make("codex"),
            driverKind: ProviderDriverKind.make("codex"),
            displayName: TrimmedNonEmptyString.make("Codex"),
            model: TrimmedNonEmptyString.make("gpt-5.4"),
            modelName: TrimmedNonEmptyString.make("GPT-5.4"),
          },
        ],
        needsRunningConfirmation: true,
        unsupportedReason: null,
        sourceState: {
          wasRunning: true,
          hadPendingRuntimeRequest: true,
          pendingRuntimeRequests: [],
          heldQueuedRunCount: 0,
          activeSubagentCount: 1,
          branch: null,
          headSha: null,
          isDirty: true,
          isGitRepo: true,
        },
      };
      return Effect.succeed(result);
    },
  );
  using _start = answerRpc(WS_METHODS.sessionTransferStart, (input: SessionTransferStartInput) => {
    startCalls.push(input);
    return Effect.succeed(
      makeTransferRecord({
        transferId: SessionTransferId.make("transfer-dialog-1"),
        sourceThreadId: sourceThread.id,
        phase: "queued",
      }),
    );
  });

  const router = getRouter(createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/beta`] }));
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  // Initial mount must not spawn sail-boatd.
  await expect.element(page.getByText("Thread beta").first()).toBeVisible();
  expect(boatsSubscribed).toBe(false);
  expect(boatsCommands).toHaveLength(0);

  // While get_state is pending, Sidebar context menu opens immediately with Archive thread available.
  await userEvent.click(page.getByText("Thread beta").first(), { button: "right" });
  await expect.element(page.getByRole("menuitem", { name: "Archive thread" })).toBeVisible();
  const loadingMoveItem = page.getByRole("menuitem", { name: /Move to Boat.*Loading Boats/i });
  await expect.element(loadingMoveItem).toBeVisible();
  await expect.element(loadingMoveItem).toHaveAttribute("aria-disabled", "true");
  expect(boatsSubscribed).toBe(false);
  expect(boatsCommands).toEqual([{ command: "get_state" }]);
  await userEvent.keyboard("{Escape}");

  // While get_state is STILL pending, Chat Header menu ALSO opens immediately without duplicate RPCs.
  await userEvent.click(page.getByRole("button", { name: "Thread actions for Thread beta" }));
  await expect.element(page.getByRole("menuitem", { name: "Archive thread" })).toBeVisible();
  expect(boatsCommands).toHaveLength(1);
  await userEvent.keyboard("{Escape}");

  // Resolve get_state into cache (using a real machine.id distinct from environmentId).
  getStateGate.resolve({
    data: {
      machines: [
        makeMachine({
          id: "machine-skiff-42",
          environmentId: "env-skiff-99",
          name: "skiff",
          state: "idle",
        }),
        makeMachine({
          id: "machine-dinghy-7",
          environmentId: "env-dinghy-88",
          name: "dinghy",
          state: "creating",
        }),
      ],
    },
  });

  // Wait for the background cache population to settle, then reopen Sidebar menu with ZERO extra RPCs.
  await vi.waitFor(() => {
    const resolved = resolveSessionTransferMenuContext({
      environmentId: ENVIRONMENT_ID,
      threadId: sourceThread.id,
    });
    expect(resolved?.menuState.boatTargets).toHaveLength(2);
  });

  // Verify a thread on Boat A (when Boat B also exists) ONLY gets Move to Local, never Move to Boat B.
  const boatAContext = resolveSessionTransferMenuContext({
    environmentId: EnvironmentId.make("env-skiff-99"),
    threadId: ThreadId.make("boat-a-thread"),
  });
  expect(boatAContext?.menuState).toEqual({
    sourceIsBoat: true,
    isTransferring: false,
    canMoveToLocal: true,
    boatTargets: [],
  });

  // Also verify connected Boat environments never synthesize machineId = environmentId.
  const configs = appAtomRegistry.get(environmentServerConfigsAtom);
  expect(configs.has(ENVIRONMENT_ID)).toBe(true);

  await userEvent.click(page.getByText("Thread beta").first(), { button: "right" });
  const moveToBoat = page.getByRole("menuitem", { name: "Move to Boat" });
  await expect.element(moveToBoat).toBeVisible();
  // Reopening triggers a single non-blocking background refresh (stale-while-revalidate).
  expect(boatsCommands).toHaveLength(2);

  await userEvent.click(moveToBoat);
  const skiffItem = page.getByRole("menuitem", { name: "skiff, Idle" });
  const dinghyItem = page.getByRole("menuitem", { name: "dinghy, Creating" });
  await expect.element(skiffItem).toBeVisible();
  await expect.element(dinghyItem).toHaveAttribute("aria-disabled", "true");

  await userEvent.click(skiffItem);

  await expect.element(page.getByRole("heading", { name: "Move session to skiff" })).toBeVisible();
  await expect.element(page.getByText("Active work will be paused")).toBeVisible();
  await expect
    .element(page.getByText(/1 active subagent will be paused without auto-executing/i))
    .toBeVisible();
  await expect
    .element(page.getByText(/Pending approval or secret requests will be paused/i))
    .toBeVisible();

  await userEvent.click(page.getByRole("button", { name: "Move to Boat" }));

  await vi.waitFor(() => expect(startCalls).toHaveLength(1));
  expect(preflightCalls[0]).toMatchObject({
    direction: "local_to_boat",
    sourceEnvironmentId: ENVIRONMENT_ID,
    sourceThreadId: sourceThread.id,
    target: {
      kind: "boat",
      machineId: "machine-skiff-42",
      machineName: "skiff",
      environmentId: EnvironmentId.make("env-skiff-99"),
    },
  });
  expect(startCalls[0]).toMatchObject({
    direction: "local_to_boat",
    sourceThreadId: sourceThread.id,
    target: {
      kind: "boat",
      machineId: "machine-skiff-42",
      machineName: "skiff",
      environmentId: EnvironmentId.make("env-skiff-99"),
    },
    targetProjectId: ProjectId.make("boat-proj-1"),
    modelSelectionOverride: {
      provider: "codex",
      instanceId: ProviderInstanceId.make("codex"),
      model: "gpt-5.4",
    },
    confirmedRunningPause: true,
    autoResume: false,
  });
  // No additional get_state RPCs during submenu expansion or dialog submission.
  expect(boatsCommands).toHaveLength(2);
});

it("ignores stale preflight and stale start responses so older targets never take over or close a newer dialog", async () => {
  const sourceThread = threadWithHistory("race", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  const skiffPreflight = Promise.withResolvers<SessionTransferPreflightResult>();
  const skiffStart = Promise.withResolvers<SessionTransferRecord>();
  const startCalls: SessionTransferStartInput[] = [];
  let startRpcSettled = false;

  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _preflight = answerRpc(
    WS_METHODS.sessionTransferPreflight,
    (input: SessionTransferPreflightInput) => {
      if (input.target.kind === "boat" && input.target.machineId === "machine-skiff") {
        return Effect.promise(() => skiffPreflight.promise);
      }
      return Effect.succeed({
        ready: true,
        warnings: [
          'Boat machine "cutter" is currently asleep and will wake when the transfer starts.',
        ],
        needsProjectSelection: false,
        candidateProjects: [],
        needsCloneDestination: false,
        needsModelSelection: false,
        availableModels: [],
        needsRunningConfirmation: false,
        unsupportedReason: null,
      } satisfies SessionTransferPreflightResult);
    },
  );
  using _start = answerRpc(WS_METHODS.sessionTransferStart, (input: SessionTransferStartInput) => {
    startCalls.push(input);
    return Effect.promise(() => skiffStart.promise).pipe(
      Effect.ensuring(
        Effect.sync(() => {
          startRpcSettled = true;
        }),
      ),
    );
  });

  const router = getRouter(createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/race`] }));
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await warmBoatsCache(sourceThread.id, [
    makeMachine({ id: "machine-skiff", name: "skiff", state: "idle" }),
    makeMachine({ id: "machine-cutter", name: "cutter", state: "asleep" }),
  ]);

  const threadRef = { environmentId: ENVIRONMENT_ID, threadId: sourceThread.id };
  const context: ResolvedSessionTransferMenuContext = {
    coordinatorId: ENVIRONMENT_ID,
    menuState: {
      sourceIsBoat: false,
      isTransferring: false,
      canMoveToLocal: false,
      boatTargets: [
        { machineId: "machine-skiff", name: "skiff", state: "idle" },
        { machineId: "machine-cutter", name: "cutter", state: "asleep" },
      ],
    },
  };

  // (a) Hold Skiff's preflight, trigger Cutter (resolves into Cutter dialog), then release Skiff.
  const skiffDispatch = dispatchSessionTransferMenuAction({
    action: "move-to-boat:machine-skiff",
    context,
    threadRef,
    threadTitle: sourceThread.title,
  });
  await dispatchSessionTransferMenuAction({
    action: "move-to-boat:machine-cutter",
    context,
    threadRef,
    threadTitle: sourceThread.title,
  });

  await expect.element(page.getByRole("heading", { name: "Move session to cutter" })).toBeVisible();

  // Release stale Skiff preflight (even with warnings that would otherwise open Skiff's dialog).
  skiffPreflight.resolve({
    ready: false,
    warnings: ["Stale Skiff warning"],
    needsProjectSelection: false,
    candidateProjects: [],
    needsCloneDestination: false,
    needsModelSelection: false,
    availableModels: [],
    needsRunningConfirmation: false,
    unsupportedReason: "Stale Skiff should never appear",
  });
  await skiffDispatch;

  await expect.element(page.getByRole("heading", { name: "Move session to cutter" })).toBeVisible();
  expect(page.getByRole("heading", { name: "Move session to skiff" }).query()).toBeNull();
  expect(startCalls).toHaveLength(0);

  // (b) Hold Cutter's start RPC, replace the dialog with a newer target (sloop), resolve Cutter's start.
  await userEvent.click(page.getByRole("button", { name: "Move to Boat" }));
  await vi.waitFor(() => expect(startCalls).toHaveLength(1));

  openSessionTransferDialog({
    coordinatorId: ENVIRONMENT_ID,
    direction: "local_to_boat",
    sourceThreadRef: threadRef,
    sourceThreadTitle: sourceThread.title,
    target: {
      kind: "boat",
      machineId: TrimmedNonEmptyString.make("machine-sloop"),
      machineName: TrimmedNonEmptyString.make("sloop"),
    },
    targetLabel: "sloop",
    preflight: {
      ready: true,
      warnings: [
        'Boat machine "sloop" is currently asleep and will wake when the transfer starts.',
      ],
      needsProjectSelection: false,
      candidateProjects: [],
      needsCloneDestination: false,
      needsModelSelection: false,
      availableModels: [],
      needsRunningConfirmation: false,
      unsupportedReason: null,
    },
  });

  await expect.element(page.getByRole("heading", { name: "Move session to sloop" })).toBeVisible();

  // Now resolve the older Cutter start RPC — sloop's replacement dialog MUST stay open!
  skiffStart.resolve(
    makeTransferRecord({
      transferId: SessionTransferId.make("transfer-old-start"),
      sourceThreadId: sourceThread.id,
      phase: "queued",
    }),
  );
  await vi.waitFor(() => expect(startRpcSettled).toBe(true));
  await Promise.resolve();

  await expect.element(page.getByRole("heading", { name: "Move session to sloop" })).toBeVisible();
});

it("opens confirmation dialog for a sleeping Boat when preflight has ready: true and a wake warning", async () => {
  const sourceThread = threadWithHistory("asleep-boat", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  const startCalls: SessionTransferStartInput[] = [];
  const wakeWarning =
    'Boat machine "skiff" is currently asleep and will wake when the transfer starts.';
  const wakePreflight: SessionTransferPreflightResult = {
    ready: true,
    warnings: [wakeWarning],
    needsProjectSelection: false,
    candidateProjects: [],
    needsCloneDestination: false,
    needsModelSelection: false,
    availableModels: [],
    needsRunningConfirmation: false,
    unsupportedReason: null,
    resolvedTargetProjectId: ProjectId.make("boat-proj-1"),
  };

  expect(preflightNeedsDialog(wakePreflight)).toBe(true);
  expect(preflightNeedsDialog({ ...wakePreflight, warnings: [] })).toBe(false);

  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _preflight = answerRpc(WS_METHODS.sessionTransferPreflight, () =>
    Effect.succeed(wakePreflight),
  );
  using _start = answerRpc(WS_METHODS.sessionTransferStart, (input: SessionTransferStartInput) => {
    startCalls.push(input);
    return Effect.succeed(
      makeTransferRecord({
        transferId: SessionTransferId.make("transfer-wake-1"),
        sourceThreadId: sourceThread.id,
        phase: "waking_target",
      }),
    );
  });

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/asleep-boat`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await warmBoatsCache(sourceThread.id, [
    makeMachine({ id: "machine-skiff", name: "skiff", state: "asleep" }),
  ]);

  await dispatchSessionTransferMenuAction({
    action: "move-to-boat:machine-skiff",
    context: {
      coordinatorId: ENVIRONMENT_ID,
      menuState: {
        sourceIsBoat: false,
        isTransferring: false,
        canMoveToLocal: false,
        boatTargets: [{ machineId: "machine-skiff", name: "skiff", state: "asleep" }],
      },
    },
    threadRef: { environmentId: ENVIRONMENT_ID, threadId: sourceThread.id },
    threadTitle: sourceThread.title,
  });

  await expect.element(page.getByRole("heading", { name: "Move session to skiff" })).toBeVisible();
  await expect.element(page.getByText(wakeWarning)).toBeVisible();
  // Must NOT auto-start until the user confirms.
  expect(startCalls).toHaveLength(0);

  await userEvent.click(page.getByRole("button", { name: "Move to Boat" }));
  await vi.waitFor(() => expect(startCalls).toHaveLength(1));
});

it("shows live progress toasts, sidebar transferring badge, cancel, retry, and completion navigation", async () => {
  const sourceThread = threadWithHistory("gamma", 1);
  const destThread = threadWithHistory("dest-gamma", 1);
  using _environment = installFakeEnvironment([sourceThread, destThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let eventQueue: Queue.Queue<SessionTransferProgressEvent> | null = null;
  const cancelCalls: SessionTransferCancelInput[] = [];
  const retryCalls: SessionTransferRetryInput[] = [];

  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.unwrap(
      Effect.gen(function* () {
        const queue = yield* Queue.unbounded<SessionTransferProgressEvent>();
        eventQueue = queue;
        yield* Queue.offer(queue, { _tag: "snapshot", transfers: [] });
        return Stream.fromQueue(queue);
      }),
    ),
  );
  using _cancel = answerRpc(
    WS_METHODS.sessionTransferCancel,
    (input: SessionTransferCancelInput) => {
      cancelCalls.push(input);
      return Effect.succeed(
        makeTransferRecord({
          transferId: input.transferId,
          sourceThreadId: sourceThread.id,
          phase: "cancelled",
        }),
      );
    },
  );
  using _retry = answerRpc(WS_METHODS.sessionTransferRetry, (input: SessionTransferRetryInput) => {
    retryCalls.push(input);
    return Effect.succeed(
      makeTransferRecord({
        transferId: input.transferId,
        sourceThreadId: sourceThread.id,
        phase: "queued",
      }),
    );
  });

  const router = getRouter(createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/gamma`] }));
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await vi.waitFor(() => expect(eventQueue).not.toBeNull());
  const transferId = SessionTransferId.make("transfer-live-1");

  const emit = (transfer: SessionTransferRecord) => {
    Queue.offerUnsafe(eventQueue!, { _tag: "updated", transfer });
  };

  emit(
    makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "exporting_source",
    }),
  );

  await expect.element(page.getByText("Moving session to skiff")).toBeVisible();
  await expect.element(page.getByText("Exporting session history\u2026")).toBeVisible();
  await expect.element(page.getByTestId("sidebar-transferring-badge-gamma")).toBeVisible();

  await userEvent.click(page.getByRole("button", { name: "Cancel" }));
  await vi.waitFor(() => expect(cancelCalls).toEqual([{ transferId }]));

  emit(
    makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "failed",
      errorMessage: "Network dropped while uploading bundle.",
      updatedAt: IsoDateTime.make("2026-03-17T19:13:00.000Z"),
    }),
  );

  await expect.element(page.getByText("Failed to move session to skiff")).toBeVisible();
  await expect.element(page.getByText("Network dropped while uploading bundle.")).toBeVisible();
  await expect.element(page.getByRole("button", { name: "Resume here" })).toBeVisible();

  await userEvent.click(page.getByRole("button", { name: "Retry" }));
  await vi.waitFor(() => expect(retryCalls).toEqual([{ transferId }]));

  emit(
    makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "completed",
      completedAt: IsoDateTime.make("2026-03-17T19:14:00.000Z"),
      updatedAt: IsoDateTime.make("2026-03-17T19:14:00.000Z"),
    }),
  );

  await expect.element(page.getByText("Moved session to skiff")).toBeVisible();
  await vi.waitFor(() =>
    expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/dest-gamma`),
  );
});

it("handles empty replacement snapshots, removes Cancel on cancelled updates, and honors first live completion after empty snapshot", async () => {
  const sourceThread = threadWithHistory("delta", 1);
  const destThread = threadWithHistory("dest-delta", 1);
  using _environment = installFakeEnvironment([sourceThread, destThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let eventQueue: Queue.Queue<SessionTransferProgressEvent> | null = null;
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.unwrap(
      Effect.gen(function* () {
        const queue = yield* Queue.unbounded<SessionTransferProgressEvent>();
        eventQueue = queue;
        yield* Queue.offer(queue, { _tag: "snapshot", transfers: [] });
        return Stream.fromQueue(queue);
      }),
    ),
  );

  const router = getRouter(createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/delta`] }));
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await vi.waitFor(() => expect(eventQueue).not.toBeNull());

  // Case 1: Empty initial snapshot followed directly by first live `completed` update
  // must emit the completion toast AND trigger navigation.
  const firstTransferId = SessionTransferId.make("transfer-first-complete");
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId: firstTransferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "completed",
      completedAt: IsoDateTime.make("2026-03-17T19:15:00.000Z"),
      updatedAt: IsoDateTime.make("2026-03-17T19:15:00.000Z"),
    }),
  });

  await expect.element(page.getByText("Moved session to skiff")).toBeVisible();
  await vi.waitFor(() =>
    expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/dest-delta`),
  );

  // Case 2: Active in-progress toast with Cancel transitioned to `cancelled` must remove Cancel button.
  const cancelledTransferId = SessionTransferId.make("transfer-cancel-btn");
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId: cancelledTransferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "exporting_source",
      updatedAt: IsoDateTime.make("2026-03-17T19:16:00.000Z"),
    }),
  });
  await expect.element(page.getByText("Moving session to skiff")).toBeVisible();
  await expect.element(page.getByRole("button", { name: "Cancel" })).toBeVisible();

  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId: cancelledTransferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "cancelled",
      updatedAt: IsoDateTime.make("2026-03-17T19:16:05.000Z"),
    }),
  });
  await expect.element(page.getByText("Cancelled move to skiff")).toBeVisible();
  await vi.waitFor(() => expect(page.getByRole("button", { name: "Cancel" }).query()).toBeNull());

  // Case 3: Active in-progress toast with Cancel dismissed when an empty replacement snapshot arrives.
  const vanishedTransferId = SessionTransferId.make("transfer-vanished");
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId: vanishedTransferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "transferring_workspace",
      updatedAt: IsoDateTime.make("2026-03-17T19:17:00.000Z"),
    }),
  });
  await expect.element(page.getByRole("button", { name: "Cancel" })).toBeVisible();

  Queue.offerUnsafe(eventQueue!, { _tag: "snapshot", transfers: [] });
  await vi.waitFor(() => expect(page.getByRole("button", { name: "Cancel" }).query()).toBeNull());
});

it("renders provenance banners on moved source and imported destination threads with working navigation", async () => {
  const transferId = SessionTransferId.make("transfer-banner-1");
  const sourceThread = {
    ...threadWithHistory("src-thread", 1),
    archived: true,
    transferredTo: {
      transferId,
      environmentId: ENVIRONMENT_ID,
      environmentName: TrimmedNonEmptyString.make("skiff"),
      machineId: TrimmedNonEmptyString.make("skiff"),
      projectId: PROJECT_ID,
      threadId: ThreadId.make("dst-thread"),
      transferredAt: AT,
    },
  };
  const destThread = {
    ...threadWithHistory("dst-thread", 1),
    transferOrigin: {
      transferId,
      environmentId: ENVIRONMENT_ID,
      environmentName: TrimmedNonEmptyString.make("Local"),
      machineId: null,
      projectId: PROJECT_ID,
      threadId: ThreadId.make("src-thread"),
      transferredAt: AT,
    },
  };

  using _environment = installFakeEnvironment([sourceThread, destThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/src-thread`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await expect.element(page.getByTestId("session-transfer-banner-destination")).toBeVisible();
  await expect.element(page.getByText("Moved to skiff")).toBeVisible();

  await userEvent.click(page.getByRole("button", { name: "Open session" }));
  await vi.waitFor(() =>
    expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/dst-thread`),
  );

  await expect.element(page.getByTestId("session-transfer-banner-origin")).toBeVisible();
  await expect.element(page.getByText("Moved from Local")).toBeVisible();

  await userEvent.click(page.getByRole("button", { name: "View original" }));
  await vi.waitFor(() =>
    expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/src-thread`),
  );
});

it("invokes Boat pairing instead of navigating to Thread unavailable when destination Boat is unpaired", async () => {
  const unpairedEnvId = EnvironmentId.make("env-unpaired-skiff");
  const transferId = SessionTransferId.make("transfer-unpaired-1");
  const sourceThread = {
    ...threadWithHistory("src-unpaired", 1),
    archived: true,
    transferredTo: {
      transferId,
      environmentId: unpairedEnvId,
      environmentName: TrimmedNonEmptyString.make("skiff"),
      machineId: TrimmedNonEmptyString.make("machine-skiff"),
      projectId: PROJECT_ID,
      threadId: ThreadId.make("dst-unpaired"),
      transferredAt: AT,
    },
  };

  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  const boatsInvocations: Array<{ readonly command: string; readonly args?: unknown }> = [];
  let failPairMachine = false;

  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _boatsInvoke = answerRpc(
    WS_METHODS.boatsInvoke,
    (input: { readonly command: string; readonly args?: unknown }) => {
      boatsInvocations.push(input);
      if (input.command === "open_machine") {
        // open_machine returns a thread deep link for an environment not yet in the client catalog.
        return Effect.succeed({
          data: null,
          openUrl: `sail://threads/${unpairedEnvId}/dst-unpaired`,
        });
      }
      if (input.command === "pair_machine") {
        if (failPairMachine) {
          return Effect.fail(new BoatError({ message: "Boat machine is unreachable." }));
        }
        return Effect.succeed({
          data: null,
          openUrl: "https://skiff.boat.example/pair#token=pair-secret",
        });
      }
      return Effect.succeed({ data: null });
    },
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/src-unpaired`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await expect.element(page.getByTestId("session-transfer-banner-destination")).toBeVisible();
  await userEvent.click(page.getByRole("button", { name: "Open session" }));

  // Must invoke open_machine and then pair_machine -> canonical pairing confirmation dialog,
  // NEVER navigating directly into "Thread unavailable".
  await expect
    .element(page.getByText("Add the backend at https://skiff.boat.example?"))
    .toBeVisible();
  expect(boatsInvocations).toEqual([
    { command: "open_machine", args: { id: "machine-skiff", thread: "dst-unpaired" } },
    { command: "pair_machine", args: { id: "machine-skiff" } },
  ]);
  expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/src-unpaired`);
  expect(page.getByText("Thread unavailable").query()).toBeNull();

  // Dismiss pairing confirmation; still on source thread.
  await userEvent.click(page.getByRole("button", { name: "Cancel" }));
  expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/src-unpaired`);

  // If pairing fails, surface an error toast and still NEVER navigate to "Thread unavailable".
  failPairMachine = true;
  await userEvent.click(page.getByRole("button", { name: "Open session" }));
  await expect.element(page.getByText("Could not open transferred session")).toBeVisible();
  await expect.element(page.getByText("Boat machine is unreachable.")).toBeVisible();
  expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/src-unpaired`);
});

it("updates an open Chat Header menu in place when get_state resolves, refreshes Boats on reopen without blocking, and reacts to live hasConfiguredBoats config updates", async () => {
  const sourceThread = threadWithHistory("reactive-boats", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let boatsSubscribed = false;
  const boatsCommands: unknown[] = [];
  const preflightCalls: SessionTransferPreflightInput[] = [];
  const getStateGate1 = Promise.withResolvers<{
    readonly data: { readonly machines: unknown[] };
  }>();
  const getStateGate2 = Promise.withResolvers<{
    readonly data: { readonly machines: unknown[] };
  }>();
  const getStateGate3 = Promise.withResolvers<{
    readonly data: { readonly machines: unknown[] };
  }>();
  let getStateCallCount = 0;

  using _boatsSub = answerRpc(WS_METHODS.subscribeBoats, () => {
    boatsSubscribed = true;
    return Stream.never;
  });
  using _boatsInvoke = answerRpc(WS_METHODS.boatsInvoke, (input: unknown) => {
    boatsCommands.push(input);
    getStateCallCount += 1;
    if (getStateCallCount === 1) return Effect.promise(() => getStateGate1.promise);
    if (getStateCallCount === 2) return Effect.promise(() => getStateGate2.promise);
    return Effect.promise(() => getStateGate3.promise);
  });
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _preflight = answerRpc(
    WS_METHODS.sessionTransferPreflight,
    (input: SessionTransferPreflightInput) => {
      preflightCalls.push(input);
      return Effect.succeed({
        ready: true,
        warnings: ["Confirm transfer to Boat B."],
        needsProjectSelection: false,
        candidateProjects: [],
        needsCloneDestination: false,
        needsModelSelection: false,
        availableModels: [],
        needsRunningConfirmation: false,
        unsupportedReason: null,
      } satisfies SessionTransferPreflightResult);
    },
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/reactive-boats`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  // 1. Hold Chat Header menu OPEN while get_state #1 is pending -> sees disabled "Loading Boats…".
  await userEvent.click(
    page.getByRole("button", { name: "Thread actions for Thread reactive-boats" }),
  );
  const loadingItem = page.getByRole("menuitem", { name: /Move to Boat.*Loading Boats/i });
  await expect.element(loadingItem).toBeVisible();
  await expect.element(loadingItem).toHaveAttribute("aria-disabled", "true");
  expect(boatsCommands).toHaveLength(1);

  // Resolve get_state #1 with Boat A (creating) WITHOUT closing the Chat Header menu.
  getStateGate1.resolve({
    data: {
      machines: [
        makeMachine({
          id: "machine-boat-a",
          environmentId: "env-boat-a",
          name: "Boat A",
          state: "creating",
        }),
      ],
    },
  });

  // The already-open Chat Header menu MUST update in place to enabled "Move to Boat".
  const moveToBoat = page.getByRole("menuitem", { name: "Move to Boat" });
  await expect.element(moveToBoat).toBeVisible();
  await expect.element(moveToBoat).not.toHaveAttribute("aria-disabled", "true");
  await userEvent.click(moveToBoat);
  const boatAItem = page.getByRole("menuitem", { name: "Boat A, Creating" });
  await expect.element(boatAItem).toBeVisible();
  await expect.element(boatAItem).toHaveAttribute("aria-disabled", "true");
  await userEvent.keyboard("{Escape}");

  // 2. Reopen Chat Header menu while get_state #2 (Boat B, idle) is pending:
  // menu opens immediately without blocking, triggers background refresh, and updates in place.
  await userEvent.click(
    page.getByRole("button", { name: "Thread actions for Thread reactive-boats" }),
  );
  await expect.element(page.getByRole("menuitem", { name: "Move to Boat" })).toBeVisible();
  expect(boatsCommands).toHaveLength(2);

  getStateGate2.resolve({
    data: {
      machines: [
        makeMachine({
          id: "machine-boat-b",
          environmentId: "env-boat-b",
          name: "Boat B",
          state: "idle",
        }),
      ],
    },
  });

  await userEvent.click(page.getByRole("menuitem", { name: "Move to Boat" }));
  const boatBItem = page.getByRole("menuitem", { name: "Boat B, Idle" });
  await expect.element(boatBItem).toBeVisible();
  expect(page.getByRole("menuitem", { name: /Boat A/i }).query()).toBeNull();

  await userEvent.click(boatBItem);
  await vi.waitFor(() => expect(preflightCalls).toHaveLength(1));
  expect(preflightCalls[0]).toMatchObject({
    target: {
      kind: "boat",
      machineId: "machine-boat-b",
      machineName: "Boat B",
      environmentId: EnvironmentId.make("env-boat-b"),
    },
  });
  await expect.element(page.getByRole("heading", { name: "Move session to Boat B" })).toBeVisible();
  await userEvent.click(page.getByRole("button", { name: "Cancel" }));

  // 3. Live config update flipping hasConfiguredBoats to false clears cache and issues zero RPCs;
  // flipping back to true immediately re-enables Boat discovery.
  emitServerConfigOverrides({ hasConfiguredBoats: false });
  await vi.waitFor(() => {
    expect(
      appAtomRegistry.get(environmentServerConfigsAtom).get(ENVIRONMENT_ID)?.hasConfiguredBoats,
    ).toBe(false);
  });

  const countBeforeDisabledOpen = boatsCommands.length;
  await userEvent.click(
    page.getByRole("button", { name: "Thread actions for Thread reactive-boats" }),
  );
  await expect.element(page.getByRole("menuitem", { name: "Archive thread" })).toBeVisible();
  expect(page.getByRole("menuitem", { name: /Move to Boat/i }).query()).toBeNull();
  expect(boatsCommands).toHaveLength(countBeforeDisabledOpen);
  await userEvent.keyboard("{Escape}");

  emitServerConfigOverrides({ hasConfiguredBoats: true });
  await vi.waitFor(() => {
    expect(
      appAtomRegistry.get(environmentServerConfigsAtom).get(ENVIRONMENT_ID)?.hasConfiguredBoats,
    ).toBe(true);
  });

  await userEvent.click(
    page.getByRole("button", { name: "Thread actions for Thread reactive-boats" }),
  );
  await expect
    .element(page.getByRole("menuitem", { name: /Move to Boat.*Loading Boats/i }))
    .toBeVisible();
  expect(boatsCommands).toHaveLength(countBeforeDisabledOpen + 1);
  getStateGate3.resolve({
    data: {
      machines: [
        makeMachine({
          id: "machine-boat-c",
          environmentId: "env-boat-c",
          name: "Boat C",
          state: "idle",
        }),
      ],
    },
  });
  await expect.element(page.getByRole("menuitem", { name: "Move to Boat" })).toBeVisible();
  await userEvent.click(page.getByRole("menuitem", { name: "Move to Boat" }));
  await expect.element(page.getByRole("menuitem", { name: "Boat C, Idle" })).toBeVisible();
  expect(boatsSubscribed).toBe(false);
});

it("keeps a newer preflight B alive when an older dialog A start resolves first, and ignores stale start errors", async () => {
  const sourceThread = threadWithHistory("race-r2", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  const preflightB = Promise.withResolvers<SessionTransferPreflightResult>();
  const startA = Promise.withResolvers<SessionTransferRecord>();
  const startB = Promise.withResolvers<SessionTransferRecord>();
  let startASettled = false;
  let startBSettled = false;

  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _preflight = answerRpc(
    WS_METHODS.sessionTransferPreflight,
    (input: SessionTransferPreflightInput) => {
      if (input.target.kind === "boat" && input.target.machineId === "machine-cutter") {
        return Effect.promise(() => preflightB.promise);
      }
      return Effect.succeed({
        ready: true,
        warnings: [
          `Confirm transfer to ${input.target.kind === "boat" ? input.target.machineName : "Local"}.`,
        ],
        needsProjectSelection: false,
        candidateProjects: [],
        needsCloneDestination: false,
        needsModelSelection: false,
        availableModels: [],
        needsRunningConfirmation: false,
        unsupportedReason: null,
      } satisfies SessionTransferPreflightResult);
    },
  );
  using _start = answerRpc(WS_METHODS.sessionTransferStart, (input: SessionTransferStartInput) => {
    if (input.target.kind === "boat" && input.target.machineId === "machine-skiff") {
      return Effect.promise(() => startA.promise).pipe(
        Effect.ensuring(
          Effect.sync(() => {
            startASettled = true;
          }),
        ),
      );
    }
    return Effect.tryPromise({
      try: () => startB.promise,
      catch: (cause) =>
        new BoatError({ message: cause instanceof Error ? cause.message : String(cause) }),
    }).pipe(
      Effect.ensuring(
        Effect.sync(() => {
          startBSettled = true;
        }),
      ),
    );
  });

  const router = getRouter(createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/race-r2`] }));
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await warmBoatsCache(sourceThread.id, [
    makeMachine({ id: "machine-skiff", name: "skiff", state: "asleep" }),
    makeMachine({ id: "machine-cutter", name: "cutter", state: "asleep" }),
  ]);

  const threadRef = { environmentId: ENVIRONMENT_ID, threadId: sourceThread.id };
  const context: ResolvedSessionTransferMenuContext = {
    coordinatorId: ENVIRONMENT_ID,
    menuState: {
      sourceIsBoat: false,
      isTransferring: false,
      canMoveToLocal: false,
      boatTargets: [
        { machineId: "machine-skiff", name: "skiff", state: "asleep" },
        { machineId: "machine-cutter", name: "cutter", state: "asleep" },
      ],
    },
  };

  // Open dialog A (skiff) and submit it while holding startA.
  await dispatchSessionTransferMenuAction({
    action: "move-to-boat:machine-skiff",
    context,
    threadRef,
    threadTitle: sourceThread.title,
  });
  await expect.element(page.getByRole("heading", { name: "Move session to skiff" })).toBeVisible();
  await userEvent.click(page.getByRole("button", { name: "Move to Boat" }));

  // While startA is in flight, initiate transfer B (cutter) whose preflight is pending.
  const preflightBDispatch = dispatchSessionTransferMenuAction({
    action: "move-to-boat:machine-cutter",
    context,
    threadRef,
    threadTitle: sourceThread.title,
  });

  // Resolve startA BEFORE preflightB resolves. Dialog A closes without discarding preflightB.
  startA.resolve(
    makeTransferRecord({
      transferId: SessionTransferId.make("transfer-a-r2"),
      sourceThreadId: sourceThread.id,
      phase: "queued",
    }),
  );
  await vi.waitFor(() => expect(startASettled).toBe(true));
  await vi.waitFor(() =>
    expect(page.getByRole("heading", { name: "Move session to skiff" }).query()).toBeNull(),
  );

  // Now resolve preflightB -> dialog B MUST open cleanly.
  preflightB.resolve({
    ready: true,
    warnings: ["Confirm transfer to cutter."],
    needsProjectSelection: false,
    candidateProjects: [],
    needsCloneDestination: false,
    needsModelSelection: false,
    availableModels: [],
    needsRunningConfirmation: false,
    unsupportedReason: null,
  });
  await preflightBDispatch;
  await expect.element(page.getByRole("heading", { name: "Move session to cutter" })).toBeVisible();

  // Also verify a stale start rejection does not write an error into a newer dialog.
  await userEvent.click(page.getByRole("button", { name: "Move to Boat" }));
  openSessionTransferDialog({
    coordinatorId: ENVIRONMENT_ID,
    direction: "local_to_boat",
    sourceThreadRef: threadRef,
    sourceThreadTitle: sourceThread.title,
    target: {
      kind: "boat",
      machineId: TrimmedNonEmptyString.make("machine-sloop"),
      machineName: TrimmedNonEmptyString.make("sloop"),
    },
    targetLabel: "sloop",
    preflight: {
      ready: true,
      warnings: ["Confirm transfer to sloop."],
      needsProjectSelection: false,
      candidateProjects: [],
      needsCloneDestination: false,
      needsModelSelection: false,
      availableModels: [],
      needsRunningConfirmation: false,
      unsupportedReason: null,
    },
  });
  await expect.element(page.getByRole("heading", { name: "Move session to sloop" })).toBeVisible();

  startB.reject(new Error("Stale cutter start failure"));
  await vi.waitFor(() => expect(startBSettled).toBe(true));
  await Promise.resolve();

  await expect.element(page.getByRole("heading", { name: "Move session to sloop" })).toBeVisible();
  expect(page.getByText("Stale cutter start failure").query()).toBeNull();
});

it("emits toast and navigates when empty snapshot and live completed arrive before mount, and ignores historical completed transfers in resubscription snapshots", async () => {
  const sourceThread1 = threadWithHistory("hist-src-1", 1);
  const destThread1 = threadWithHistory("hist-dest-1", 1);
  const sourceThread2 = threadWithHistory("hist-src-2", 1);
  const destThread2 = threadWithHistory("hist-dest-2", 1);
  using _environment = installFakeEnvironment(
    [sourceThread1, destThread1, sourceThread2, destThread2],
    {
      serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
    },
  );
  await using _stage = await mountDesktopStage();
  setupSettings();

  let eventQueue: Queue.Queue<SessionTransferProgressEvent> | null = null;
  const earlyLiveCompleted = makeTransferRecord({
    transferId: SessionTransferId.make("transfer-early-live"),
    sourceThreadId: sourceThread1.id,
    destinationThreadId: destThread1.id,
    destinationEnvironmentName: TrimmedNonEmptyString.make("skiff"),
    phase: "completed",
    completedAt: IsoDateTime.make("2026-03-17T19:20:00.000Z"),
    updatedAt: IsoDateTime.make("2026-03-17T19:20:00.000Z"),
  });

  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.unwrap(
      Effect.gen(function* () {
        const queue = yield* Queue.unbounded<SessionTransferProgressEvent>();
        eventQueue = queue;
        // Emit BOTH the empty initial snapshot AND the live completed update back-to-back
        // before SessionTransferToasts's first useEffect runs.
        yield* Queue.offer(queue, { _tag: "snapshot", transfers: [] });
        yield* Queue.offer(queue, { _tag: "updated", transfer: earlyLiveCompleted });
        return Stream.fromQueue(queue);
      }),
    ),
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/hist-src-1`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  // Live completion arriving right after empty snapshot MUST emit toast and auto-navigate.
  await expect.element(page.getByText("Moved session to skiff")).toBeVisible();
  await vi.waitFor(() =>
    expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/hist-dest-1`),
  );

  // Now move to sourceThread2 while host is mounted and initialized, then deliver a
  // resubscription snapshot containing an unseen historical completed transfer for sourceThread2.
  await router.navigate({
    to: "/$environmentId/$threadId",
    params: { environmentId: ENVIRONMENT_ID, threadId: sourceThread2.id },
  });
  await vi.waitFor(() =>
    expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/hist-src-2`),
  );
  await vi.waitFor(() => expect(eventQueue).not.toBeNull());

  Queue.offerUnsafe(eventQueue!, {
    _tag: "snapshot",
    transfers: [
      makeTransferRecord({
        transferId: SessionTransferId.make("transfer-resub-history"),
        sourceThreadId: sourceThread2.id,
        destinationThreadId: destThread2.id,
        destinationEnvironmentName: TrimmedNonEmptyString.make("dinghy"),
        destinationMachineId: TrimmedNonEmptyString.make("machine-dinghy"),
        phase: "completed",
        completedAt: IsoDateTime.make("2026-03-17T19:10:00.000Z"),
        updatedAt: IsoDateTime.make("2026-03-17T19:10:00.000Z"),
      }),
    ],
  });

  await vi.waitFor(() => {
    const state = AsyncResult.getOrElse(
      appAtomRegistry.get(
        sessionTransferEnvironment.transfers({ environmentId: ENVIRONMENT_ID, input: {} }),
      ),
      () => null,
    );
    expect(state?.byId.has(SessionTransferId.make("transfer-resub-history"))).toBe(true);
  });
  // Emit an unrelated live active transfer to prove SessionTransferToasts flushed after the snapshot.
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId: SessionTransferId.make("transfer-sentinel-live"),
      sourceThreadId: sourceThread1.id,
      destinationThreadId: destThread1.id,
      destinationEnvironmentName: TrimmedNonEmptyString.make("sloop"),
      phase: "exporting_source",
      updatedAt: IsoDateTime.make("2026-03-17T19:21:00.000Z"),
    }),
  });
  await expect.element(page.getByText("Moving session to sloop")).toBeVisible();
  expect(page.getByText("Moved session to dinghy").query()).toBeNull();
  expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/hist-src-2`);
});

it("waits for delayed environment catalog registration after pairing, never yanks user out of Settings during auto-navigation, and surfaces timeout error on manual open", async () => {
  const destEnvA = EnvironmentId.make("env-delayed-a");
  const destEnvB = EnvironmentId.make("env-delayed-b");
  const destEnvC = EnvironmentId.make("env-delayed-c");
  const destEnvTimeout = EnvironmentId.make("env-timeout-d");

  const srcDelay = threadWithHistory("src-delay", 1);
  const srcSettings = threadWithHistory("src-settings", 1);
  const srcManual = {
    ...threadWithHistory("src-manual", 1),
    archived: true,
    transferredTo: {
      transferId: SessionTransferId.make("transfer-manual-c"),
      environmentId: destEnvC,
      environmentName: TrimmedNonEmptyString.make("skiff-c"),
      machineId: TrimmedNonEmptyString.make("machine-c"),
      projectId: PROJECT_ID,
      threadId: ThreadId.make("dst-manual"),
      transferredAt: AT,
    },
  };
  const srcTimeout = {
    ...threadWithHistory("src-timeout", 1),
    archived: true,
    transferredTo: {
      transferId: SessionTransferId.make("transfer-timeout-d"),
      environmentId: destEnvTimeout,
      environmentName: TrimmedNonEmptyString.make("skiff-d"),
      machineId: TrimmedNonEmptyString.make("machine-d"),
      projectId: PROJECT_ID,
      threadId: ThreadId.make("dst-timeout"),
      transferredAt: AT,
    },
  };

  using _environment = installFakeEnvironment([srcDelay, srcSettings, srcManual, srcTimeout], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let eventQueue: Queue.Queue<SessionTransferProgressEvent> | null = null;
  const cleanups: Array<() => Promise<void>> = [];

  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.unwrap(
      Effect.gen(function* () {
        const queue = yield* Queue.unbounded<SessionTransferProgressEvent>();
        eventQueue = queue;
        yield* Queue.offer(queue, { _tag: "snapshot", transfers: [] });
        return Stream.fromQueue(queue);
      }),
    ),
  );
  using _boatsInvoke = answerRpc(
    WS_METHODS.boatsInvoke,
    (input: {
      readonly command: string;
      readonly args?: { readonly id?: string; readonly thread?: string };
    }) => {
      if (input.command === "open_machine") {
        return Effect.succeed({
          data: null,
          openUrl: `sail://threads/unpaired/${input.args?.thread ?? "dst"}`,
        });
      }
      if (input.command === "pair_machine") {
        return Effect.succeed({
          data: null,
          openUrl: `https://${input.args?.id ?? "boat"}.boat.example/pair#token=pair-secret`,
        });
      }
      return Effect.succeed({ data: null });
    },
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/src-delay`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });
  await vi.waitFor(() => expect(eventQueue).not.toBeNull());

  try {
    // 1. Controlled catalog timing on auto-navigation: pairing resolves BEFORE destEnvA appears
    // in environmentCatalog; destEnvA registers on a later tick and navigation succeeds.
    testHooks.pairFromLinkOverride = async (_pairingUrl, expectedEnvId) => {
      if (expectedEnvId === destEnvA) {
        scheduleNextTurn(() => {
          void registerCatalogEnvironment(destEnvA, { enabled: true }).then((cleanup) => {
            cleanups.push(cleanup);
          });
        });
      }
      return "paired";
    };

    Queue.offerUnsafe(eventQueue!, {
      _tag: "updated",
      transfer: makeTransferRecord({
        transferId: SessionTransferId.make("transfer-delay-a"),
        sourceThreadId: srcDelay.id,
        destinationEnvironmentId: destEnvA,
        destinationEnvironmentName: TrimmedNonEmptyString.make("skiff-a"),
        destinationMachineId: TrimmedNonEmptyString.make("machine-a"),
        destinationThreadId: ThreadId.make("dst-delay"),
        phase: "completed",
        completedAt: IsoDateTime.make("2026-03-17T19:25:00.000Z"),
        updatedAt: IsoDateTime.make("2026-03-17T19:25:00.000Z"),
      }),
    });

    await vi.waitFor(() => expect(router.state.location.pathname).toBe(`/${destEnvA}/dst-delay`));

    // 2. User navigates to /settings while pairing is in flight; resolving pairing + catalog
    // MUST NOT yank the user out of /settings!
    await router.navigate({
      to: "/$environmentId/$threadId",
      params: { environmentId: ENVIRONMENT_ID, threadId: srcSettings.id },
    });
    await vi.waitFor(() =>
      expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/src-settings`),
    );

    const pairGateB = Promise.withResolvers<PairFromLinkOutcome>();
    let pairBStarted = false;
    testHooks.pairFromLinkOverride = async () => {
      pairBStarted = true;
      return await pairGateB.promise;
    };

    Queue.offerUnsafe(eventQueue!, {
      _tag: "updated",
      transfer: makeTransferRecord({
        transferId: SessionTransferId.make("transfer-settings-b"),
        sourceThreadId: srcSettings.id,
        destinationEnvironmentId: destEnvB,
        destinationEnvironmentName: TrimmedNonEmptyString.make("skiff-b"),
        destinationMachineId: TrimmedNonEmptyString.make("machine-b"),
        destinationThreadId: ThreadId.make("dst-settings"),
        phase: "completed",
        completedAt: IsoDateTime.make("2026-03-17T19:26:00.000Z"),
        updatedAt: IsoDateTime.make("2026-03-17T19:26:00.000Z"),
      }),
    });

    await vi.waitFor(() => expect(pairBStarted).toBe(true));

    await router.navigate({ to: "/settings" });
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/settings/general"));

    cleanups.push(await registerCatalogEnvironment(destEnvB, { enabled: true }));
    await vi.waitFor(() =>
      expect(appAtomRegistry.get(environmentCatalog.catalogValueAtom).entries.has(destEnvB)).toBe(
        true,
      ),
    );
    pairGateB.resolve("paired");
    await pairGateB.promise;
    // Wait one macrotask turn so any post-pairing continuation settles, then assert still on Settings.
    await new Promise<void>((resolve) => scheduleNextTurn(resolve));
    await expect.element(page.getByText("Moved session to skiff-b")).toBeVisible();
    expect(router.state.location.pathname).toBe("/settings/general");

    // 3. Manual "Open session" navigates after delayed catalog registration.
    await router.navigate({
      to: "/$environmentId/$threadId",
      params: { environmentId: ENVIRONMENT_ID, threadId: srcManual.id },
    });
    await expect.element(page.getByTestId("session-transfer-banner-destination")).toBeVisible();

    testHooks.pairFromLinkOverride = async () => {
      scheduleNextTurn(() => {
        void registerCatalogEnvironment(destEnvC, { enabled: true }).then((cleanup) => {
          cleanups.push(cleanup);
        });
      });
      return "paired";
    };

    await userEvent.click(
      page
        .getByTestId("session-transfer-banner-destination")
        .getByRole("button", { name: "Open session" }),
    );
    await vi.waitFor(() => expect(router.state.location.pathname).toBe(`/${destEnvC}/dst-manual`));

    // 4. Manual "Open session" surfaces an error toast when destination never appears in catalog.
    await router.navigate({
      to: "/$environmentId/$threadId",
      params: { environmentId: ENVIRONMENT_ID, threadId: srcTimeout.id },
    });
    await expect.element(page.getByTestId("session-transfer-banner-destination")).toBeVisible();

    using _shortTimeout = __setSessionTransferCatalogWaitTimeoutForTests(60);
    testHooks.pairFromLinkOverride = async () => "paired";

    await userEvent.click(
      page
        .getByTestId("session-transfer-banner-destination")
        .getByRole("button", { name: "Open session" }),
    );
    await expect.element(page.getByText("Could not open transferred session")).toBeVisible();
    expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/src-timeout`);
  } finally {
    testHooks.pairFromLinkOverride = null;
    for (const cleanup of cleanups) {
      await cleanup();
    }
  }
});

it("updates open Electron menus via desktopBridge.updateContextMenu on cold cache for ChatHeader and Sidebar and dispatches real machineId", async () => {
  const sourceThread = threadWithHistory("electron-cold", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  const preflightCalls: SessionTransferPreflightInput[] = [];
  const getStateGate1 = Promise.withResolvers<{
    readonly data: { readonly machines: unknown[] };
  }>();
  const getStateGate2 = Promise.withResolvers<{
    readonly data: { readonly machines: unknown[] };
  }>();
  let getStateCount = 0;

  using _boatsInvoke = answerRpc(WS_METHODS.boatsInvoke, () => {
    getStateCount += 1;
    return Effect.promise(() =>
      getStateCount === 1 ? getStateGate1.promise : getStateGate2.promise,
    );
  });
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _preflight = answerRpc(
    WS_METHODS.sessionTransferPreflight,
    (input: SessionTransferPreflightInput) => {
      preflightCalls.push(input);
      return Effect.succeed({
        ready: true,
        warnings: ["Confirm Electron transfer."],
        needsProjectSelection: false,
        candidateProjects: [],
        needsCloneDestination: false,
        needsModelSelection: false,
        availableModels: [],
        needsRunningConfirmation: false,
        unsupportedReason: null,
      } satisfies SessionTransferPreflightResult);
    },
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/electron-cold`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await expect.element(page.getByText("Thread electron-cold").first()).toBeVisible();

  const previousBridge = window.desktopBridge;
  let activeMenuChoice: ReturnType<typeof Promise.withResolvers<string | null>> | null = null;
  const shownMenus: Array<readonly ContextMenuItem[]> = [];
  const shownMenuIds: Array<string | undefined> = [];
  const updatedMenus: Array<readonly ContextMenuItem[]> = [];
  const updatedMenuIds: Array<string | undefined> = [];

  window.desktopBridge = {
    showContextMenu: vi.fn(
      async (
        items: readonly ContextMenuItem[],
        _position?: { x: number; y: number },
        _source?: unknown,
        menuId?: string,
      ) => {
        shownMenus.push(items);
        shownMenuIds.push(menuId);
        activeMenuChoice = Promise.withResolvers<string | null>();
        return await activeMenuChoice.promise;
      },
    ),
    updateContextMenu: vi.fn(async (items: readonly ContextMenuItem[], menuId?: string) => {
      updatedMenus.push(items);
      updatedMenuIds.push(menuId);
    }),
  } as unknown as DesktopBridge;

  try {
    // 1. ChatHeader with cold cache on Electron -> initial "Loading Boats…" -> updateContextMenu with real Boat.
    clearSessionTransferBoatsCache();
    await userEvent.click(
      page.getByRole("button", { name: "Thread actions for Thread electron-cold" }),
    );
    await vi.waitFor(() => expect(shownMenus).toHaveLength(1));
    expect(shownMenus[0]!.find((item) => item.id === "move-session")).toMatchObject({
      id: "move-session",
      label: "Move to Boat",
      detail: "Loading Boats\u2026",
      disabled: true,
    });

    getStateGate1.resolve({
      data: {
        machines: [
          makeMachine({
            id: "machine-electron-skiff",
            environmentId: "env-electron-skiff",
            name: "Electron Skiff",
            state: "idle",
          }),
        ],
      },
    });

    await vi.waitFor(() => expect(updatedMenus).toHaveLength(1));
    expect(typeof shownMenuIds[0]).toBe("string");
    expect(updatedMenuIds[0]).toBe(shownMenuIds[0]);
    expect(updatedMenus[0]!.find((item) => item.id === "move-session")).toMatchObject({
      id: "move-session",
      label: "Move to Boat",
      disabled: false,
      children: [
        {
          id: "move-to-boat:machine-electron-skiff",
          label: "Electron Skiff",
          icon: "ship",
          detail: "Idle",
          disabled: false,
        },
      ],
    });

    activeMenuChoice!.resolve("move-to-boat:machine-electron-skiff");
    await vi.waitFor(() => expect(preflightCalls).toHaveLength(1));
    expect(preflightCalls[0]).toMatchObject({
      direction: "local_to_boat",
      target: {
        kind: "boat",
        machineId: "machine-electron-skiff",
        machineName: "Electron Skiff",
        environmentId: EnvironmentId.make("env-electron-skiff"),
      },
    });
    await expect
      .element(page.getByRole("heading", { name: "Move session to Electron Skiff" }))
      .toBeVisible();
    await userEvent.click(page.getByRole("button", { name: "Cancel" }));

    // 2. Sidebar with cold cache on Electron -> initial "Loading Boats…" -> updateContextMenu with real Boat.
    clearSessionTransferBoatsCache();
    await userEvent.click(page.getByText("Thread electron-cold").first(), { button: "right" });
    await vi.waitFor(() => expect(shownMenus).toHaveLength(2));
    expect(shownMenus[1]!.find((item) => item.id === "move-session")).toMatchObject({
      id: "move-session",
      label: "Move to Boat",
      detail: "Loading Boats\u2026",
      disabled: true,
    });

    getStateGate2.resolve({
      data: {
        machines: [
          makeMachine({
            id: "machine-electron-cutter",
            environmentId: "env-electron-cutter",
            name: "Electron Cutter",
            state: "idle",
          }),
        ],
      },
    });

    await vi.waitFor(() => expect(updatedMenus).toHaveLength(2));
    expect(typeof shownMenuIds[1]).toBe("string");
    expect(shownMenuIds[1]).not.toBe(shownMenuIds[0]);
    expect(updatedMenuIds[1]).toBe(shownMenuIds[1]);
    expect(updatedMenus[1]!.find((item) => item.id === "move-session")).toMatchObject({
      id: "move-session",
      label: "Move to Boat",
      disabled: false,
      children: [
        {
          id: "move-to-boat:machine-electron-cutter",
          label: "Electron Cutter",
          icon: "ship",
          detail: "Idle",
          disabled: false,
        },
      ],
    });

    activeMenuChoice!.resolve("move-to-boat:machine-electron-cutter");
    await vi.waitFor(() => expect(preflightCalls).toHaveLength(2));
    expect(preflightCalls[1]).toMatchObject({
      direction: "local_to_boat",
      target: {
        kind: "boat",
        machineId: "machine-electron-cutter",
        machineName: "Electron Cutter",
        environmentId: EnvironmentId.make("env-electron-cutter"),
      },
    });
  } finally {
    if (previousBridge === undefined) {
      Reflect.deleteProperty(window, "desktopBridge");
    } else {
      window.desktopBridge = previousBridge;
    }
  }
});

it("drops Boat B live from an open menu when hasConfiguredBoats flips false and blocks stale local_to_boat dispatches while keeping boat_to_local working", async () => {
  const sourceThread = threadWithHistory("deleted-boat", 1);
  using _environment = installFakeEnvironment([sourceThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  const preflightCalls: SessionTransferPreflightInput[] = [];
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.concat(Stream.make({ _tag: "snapshot" as const, transfers: [] }), Stream.never),
  );
  using _preflight = answerRpc(
    WS_METHODS.sessionTransferPreflight,
    (input: SessionTransferPreflightInput) => {
      preflightCalls.push(input);
      return Effect.succeed({
        ready: true,
        warnings: ["Confirm transfer."],
        needsProjectSelection: false,
        candidateProjects: [],
        needsCloneDestination: false,
        needsModelSelection: false,
        availableModels: [],
        needsRunningConfirmation: false,
        unsupportedReason: null,
      } satisfies SessionTransferPreflightResult);
    },
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/deleted-boat`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });

  await warmBoatsCache(sourceThread.id, [
    makeMachine({
      id: "machine-boat-b",
      environmentId: "env-boat-b",
      name: "Boat B",
      state: "idle",
    }),
  ]);

  const staleBoatBContext = resolveSessionTransferMenuContext({
    environmentId: ENVIRONMENT_ID,
    threadId: sourceThread.id,
  });
  expect(staleBoatBContext?.menuState.boatTargets).toHaveLength(1);

  // Open ChatHeader menu with Boat B visible in submenu (use pending refresh so cache stays Boat B).
  const pendingRefresh = Promise.withResolvers<{
    readonly data: { readonly machines: unknown[] };
  }>();
  using _pendingBoatsInvoke = answerRpc(WS_METHODS.boatsInvoke, () =>
    Effect.promise(() => pendingRefresh.promise),
  );

  await userEvent.click(
    page.getByRole("button", { name: "Thread actions for Thread deleted-boat" }),
  );
  const moveToBoat = page.getByRole("menuitem", { name: "Move to Boat" });
  await expect.element(moveToBoat).toBeVisible();
  await userEvent.click(moveToBoat);
  await expect.element(page.getByRole("menuitem", { name: "Boat B, Idle" })).toBeVisible();

  // Push hasConfiguredBoats: false while the menu is OPEN -> Boat B & Move to Boat vanish immediately!
  emitServerConfigOverrides({ hasConfiguredBoats: false });
  await vi.waitFor(() => {
    expect(
      appAtomRegistry.get(environmentServerConfigsAtom).get(ENVIRONMENT_ID)?.hasConfiguredBoats,
    ).toBe(false);
    expect(page.getByRole("menuitem", { name: /Move to Boat/i }).query()).toBeNull();
    expect(page.getByRole("menuitem", { name: /Boat B/i }).query()).toBeNull();
  });
  await expect.element(page.getByRole("menuitem", { name: "Archive thread" })).toBeVisible();
  await userEvent.keyboard("{Escape}");

  // Direct dispatch with stale captured Boat B context while hasConfiguredBoats === false -> ZERO preflights.
  const threadRef = { environmentId: ENVIRONMENT_ID, threadId: sourceThread.id };
  await dispatchSessionTransferMenuAction({
    action: "move-to-boat:machine-boat-b",
    context: staleBoatBContext,
    threadRef,
    threadTitle: sourceThread.title,
  });
  expect(preflightCalls).toHaveLength(0);

  // Flip hasConfiguredBoats back to true with only Boat A in live cache -> stale Boat B dispatch STILL sends ZERO preflights.
  emitServerConfigOverrides({ hasConfiguredBoats: true });
  await vi.waitFor(() => {
    expect(
      appAtomRegistry.get(environmentServerConfigsAtom).get(ENVIRONMENT_ID)?.hasConfiguredBoats,
    ).toBe(true);
  });
  await warmBoatsCache(sourceThread.id, [
    makeMachine({
      id: "machine-boat-a",
      environmentId: "env-boat-a",
      name: "Boat A",
      state: "idle",
    }),
  ]);
  await dispatchSessionTransferMenuAction({
    action: "move-to-boat:machine-boat-b",
    context: staleBoatBContext,
    threadRef,
    threadTitle: sourceThread.title,
  });
  expect(preflightCalls).toHaveLength(0);

  // boat_to_local (move-to-local) stays unaffected even when hasConfiguredBoats is false and Boats cache is empty.
  emitServerConfigOverrides({ hasConfiguredBoats: false });
  await vi.waitFor(() => {
    expect(
      appAtomRegistry.get(environmentServerConfigsAtom).get(ENVIRONMENT_ID)?.hasConfiguredBoats,
    ).toBe(false);
  });
  clearSessionTransferBoatsCache();
  await dispatchSessionTransferMenuAction({
    action: "move-to-local",
    context: {
      coordinatorId: ENVIRONMENT_ID,
      menuState: {
        sourceIsBoat: true,
        isTransferring: false,
        canMoveToLocal: true,
        boatTargets: [],
      },
    },
    threadRef: {
      environmentId: EnvironmentId.make("env-boat-b"),
      threadId: ThreadId.make("boat-thread-1"),
    },
    threadTitle: "Boat thread",
  });
  expect(preflightCalls).toHaveLength(1);
  expect(preflightCalls[0]).toMatchObject({
    direction: "boat_to_local",
    target: { kind: "local", environmentId: ENVIRONMENT_ID },
  });
});

it("does not recreate dismissed terminal toasts on route changes after Resume here, Open session, or manual close, while still toasting subsequent retries", async () => {
  const sourceThread = threadWithHistory("toast-src", 1);
  const destThread = threadWithHistory("toast-dest", 1);
  using _environment = installFakeEnvironment([sourceThread, destThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let eventQueue: Queue.Queue<SessionTransferProgressEvent> | null = null;
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.unwrap(
      Effect.gen(function* () {
        const queue = yield* Queue.unbounded<SessionTransferProgressEvent>();
        eventQueue = queue;
        yield* Queue.offer(queue, { _tag: "snapshot", transfers: [] });
        return Stream.fromQueue(queue);
      }),
    ),
  );

  const addToastSpy = vi.spyOn(toastManager, "add");
  try {
    const router = getRouter(
      createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/toast-src`] }),
    );
    await router.load();
    await using _app = await render(<AppRoot router={router} />, { router: false });
    await vi.waitFor(() => expect(eventQueue).not.toBeNull());

    const failedId = SessionTransferId.make("transfer-resume-here");
    Queue.offerUnsafe(eventQueue!, {
      _tag: "updated",
      transfer: makeTransferRecord({
        transferId: failedId,
        sourceThreadId: sourceThread.id,
        destinationThreadId: destThread.id,
        phase: "failed",
        errorMessage: "Destination disk full.",
        updatedAt: IsoDateTime.make("2026-03-17T19:30:00.000Z"),
      }),
    });

    await expect.element(page.getByText("Failed to move session to skiff")).toBeVisible();
    await expect.element(page.getByRole("button", { name: "Resume here" })).toBeVisible();
    const addCountAfterFail = addToastSpy.mock.calls.length;

    // Navigate to Settings while persistent failure toast is open.
    await router.navigate({ to: "/settings" });
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/settings/general"));
    await expect.element(page.getByRole("button", { name: "Resume here" })).toBeVisible();
    expect(addToastSpy.mock.calls.length).toBe(addCountAfterFail);

    // Click "Resume here" -> navigates back to source thread and MUST NOT recreate the toast!
    await userEvent.click(page.getByRole("button", { name: "Resume here" }));
    await vi.waitFor(() =>
      expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/toast-src`),
    );
    await vi.waitFor(() =>
      expect(page.getByText("Failed to move session to skiff").query()).toBeNull(),
    );
    await new Promise<void>((resolve) => scheduleNextTurn(resolve));
    expect(addToastSpy.mock.calls.length).toBe(addCountAfterFail);
    expect(page.getByText("Failed to move session to skiff").query()).toBeNull();

    // Additional route changes still must not recreate the dismissed failure toast.
    await router.navigate({ to: "/settings" });
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/settings/general"));
    await new Promise<void>((resolve) => scheduleNextTurn(resolve));
    expect(addToastSpy.mock.calls.length).toBe(addCountAfterFail);

    // Subsequent retry (queued -> failed with new timestamp) MUST show fresh progress & failure toasts.
    Queue.offerUnsafe(eventQueue!, {
      _tag: "updated",
      transfer: makeTransferRecord({
        transferId: failedId,
        sourceThreadId: sourceThread.id,
        destinationThreadId: destThread.id,
        phase: "queued",
        updatedAt: IsoDateTime.make("2026-03-17T19:31:00.000Z"),
      }),
    });
    await expect.element(page.getByText("Moving session to skiff")).toBeVisible();

    Queue.offerUnsafe(eventQueue!, {
      _tag: "updated",
      transfer: makeTransferRecord({
        transferId: failedId,
        sourceThreadId: sourceThread.id,
        destinationThreadId: destThread.id,
        phase: "failed",
        errorMessage: "Retry failed.",
        updatedAt: IsoDateTime.make("2026-03-17T19:31:05.000Z"),
      }),
    });
    await expect.element(page.getByText("Retry failed.")).toBeVisible();
    const addCountAfterRetry = addToastSpy.mock.calls.length;
    expect(addCountAfterRetry).toBeGreaterThan(addCountAfterFail);

    // Manual close (onClose) + route change must not recreate the failure toast.
    const retryToastId = addToastSpy.mock.results.at(-1)?.value as ReturnType<
      typeof toastManager.add
    >;
    toastManager.close(retryToastId);
    await vi.waitFor(() => expect(page.getByText("Retry failed.").query()).toBeNull());
    await router.navigate({
      to: "/$environmentId/$threadId",
      params: { environmentId: ENVIRONMENT_ID, threadId: sourceThread.id },
    });
    await vi.waitFor(() =>
      expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/toast-src`),
    );
    await new Promise<void>((resolve) => scheduleNextTurn(resolve));
    expect(addToastSpy.mock.calls.length).toBe(addCountAfterRetry);
    expect(page.getByText("Retry failed.").query()).toBeNull();

    // Clicking "Open session" on a live completed toast + route change must not recreate it.
    await router.navigate({ to: "/settings" });
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/settings/general"));

    const completedId = SessionTransferId.make("transfer-open-session-dismiss");
    Queue.offerUnsafe(eventQueue!, {
      _tag: "updated",
      transfer: makeTransferRecord({
        transferId: completedId,
        sourceThreadId: sourceThread.id,
        destinationThreadId: destThread.id,
        phase: "completed",
        completedAt: IsoDateTime.make("2026-03-17T19:32:00.000Z"),
        updatedAt: IsoDateTime.make("2026-03-17T19:32:00.000Z"),
      }),
    });
    await expect.element(page.getByText("Moved session to skiff")).toBeVisible();
    const addCountAfterCompleted = addToastSpy.mock.calls.length;

    await userEvent.click(page.getByRole("button", { name: "Open session" }));
    await vi.waitFor(() =>
      expect(router.state.location.pathname).toBe(`/${ENVIRONMENT_ID}/toast-dest`),
    );
    await vi.waitFor(() => expect(page.getByText("Moved session to skiff").query()).toBeNull());
    await new Promise<void>((resolve) => scheduleNextTurn(resolve));
    expect(addToastSpy.mock.calls.length).toBe(addCountAfterCompleted);
    expect(page.getByText("Moved session to skiff").query()).toBeNull();
  } finally {
    addToastSpy.mockRestore();
  }
});

it("emits a new failure toast on back-to-back same-timestamp queued -> failed retry after Resume here dismissal", async () => {
  const sourceThread = threadWithHistory("same-ts-retry-src", 1);
  const destThread = threadWithHistory("same-ts-retry-dest", 1);
  using _environment = installFakeEnvironment([sourceThread, destThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let eventQueue: Queue.Queue<SessionTransferProgressEvent> | null = null;
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.unwrap(
      Effect.gen(function* () {
        const queue = yield* Queue.unbounded<SessionTransferProgressEvent>();
        eventQueue = queue;
        yield* Queue.offer(queue, { _tag: "snapshot", transfers: [] });
        return Stream.fromQueue(queue);
      }),
    ),
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/same-ts-retry-src`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });
  await vi.waitFor(() => expect(eventQueue).not.toBeNull());

  const transferId = SessionTransferId.make("transfer-same-ts-retry");
  const sameTs = IsoDateTime.make("2026-03-17T19:40:00.000Z");

  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "failed",
      errorMessage: "Initial failure.",
      updatedAt: sameTs,
    }),
  });

  await expect.element(page.getByText("Initial failure.")).toBeVisible();
  await userEvent.click(page.getByRole("button", { name: "Resume here" }));
  await vi.waitFor(() => expect(page.getByText("Initial failure.").query()).toBeNull());

  // Deliver queued -> failed back-to-back without awaiting an intermediate render,
  // using the exact same transferId and timestamp.
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "queued",
      updatedAt: sameTs,
    }),
  });
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "failed",
      errorMessage: "Back-to-back same-ms retry failure.",
      updatedAt: sameTs,
    }),
  });

  await expect.element(page.getByText("Back-to-back same-ms retry failure.")).toBeVisible();
});

it("emits a new failure toast when a resubscription snapshot observes a queued retry followed immediately by a same-timestamp live failure after Resume here dismissal", async () => {
  const sourceThread = threadWithHistory("snapshot-retry-src", 1);
  const destThread = threadWithHistory("snapshot-retry-dest", 1);
  using _environment = installFakeEnvironment([sourceThread, destThread], {
    serverConfigOverrides: { hasConfiguredBoats: true, sessionTransfer: true },
  });
  await using _stage = await mountDesktopStage();
  setupSettings();

  let eventQueue: Queue.Queue<SessionTransferProgressEvent> | null = null;
  using _transfersSub = answerRpc(WS_METHODS.subscribeSessionTransfers, () =>
    Stream.unwrap(
      Effect.gen(function* () {
        const queue = yield* Queue.unbounded<SessionTransferProgressEvent>();
        eventQueue = queue;
        yield* Queue.offer(queue, { _tag: "snapshot", transfers: [] });
        return Stream.fromQueue(queue);
      }),
    ),
  );

  const router = getRouter(
    createMemoryHistory({ initialEntries: [`/${ENVIRONMENT_ID}/snapshot-retry-src`] }),
  );
  await router.load();
  await using _app = await render(<AppRoot router={router} />, { router: false });
  await vi.waitFor(() => expect(eventQueue).not.toBeNull());

  const transferId = SessionTransferId.make("transfer-snapshot-same-ts-retry");
  const sameTs = IsoDateTime.make("2026-03-17T19:45:00.000Z");

  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "failed",
      errorMessage: "Initial failure before reconnect.",
      updatedAt: sameTs,
    }),
  });

  await expect.element(page.getByText("Initial failure before reconnect.")).toBeVisible();
  await userEvent.click(page.getByRole("button", { name: "Resume here" }));
  await vi.waitFor(() =>
    expect(page.getByText("Initial failure before reconnect.").query()).toBeNull(),
  );

  // In the same turn (without awaiting an intermediate render), enqueue a resubscription
  // snapshot observing the transfer as queued, followed immediately by a live failed update
  // with the exact same transferId and timestamp.
  Queue.offerUnsafe(eventQueue!, {
    _tag: "snapshot",
    transfers: [
      makeTransferRecord({
        transferId,
        sourceThreadId: sourceThread.id,
        destinationThreadId: destThread.id,
        phase: "queued",
        updatedAt: sameTs,
      }),
    ],
  });
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId,
      sourceThreadId: sourceThread.id,
      destinationThreadId: destThread.id,
      phase: "failed",
      errorMessage: "Snapshot-observed same-ms retry failure.",
      updatedAt: sameTs,
    }),
  });

  await expect.element(page.getByText("Snapshot-observed same-ms retry failure.")).toBeVisible();

  // Dismiss the retry failure toast, then verify a resubscription snapshot keeping it in `failed`
  // at the same timestamp stays suppressed.
  await userEvent.click(page.getByRole("button", { name: "Resume here" }));
  await vi.waitFor(() =>
    expect(page.getByText("Snapshot-observed same-ms retry failure.").query()).toBeNull(),
  );

  Queue.offerUnsafe(eventQueue!, {
    _tag: "snapshot",
    transfers: [
      makeTransferRecord({
        transferId,
        sourceThreadId: sourceThread.id,
        destinationThreadId: destThread.id,
        phase: "failed",
        errorMessage: "Snapshot-observed same-ms retry failure.",
        updatedAt: sameTs,
      }),
    ],
  });
  Queue.offerUnsafe(eventQueue!, {
    _tag: "updated",
    transfer: makeTransferRecord({
      transferId: SessionTransferId.make("transfer-snapshot-sentinel"),
      sourceThreadId: destThread.id,
      destinationThreadId: sourceThread.id,
      destinationEnvironmentName: TrimmedNonEmptyString.make("sloop"),
      phase: "exporting_source",
      updatedAt: IsoDateTime.make("2026-03-17T19:46:00.000Z"),
    }),
  });

  await expect.element(page.getByText("Moving session to sloop")).toBeVisible();
  expect(page.getByText("Snapshot-observed same-ms retry failure.").query()).toBeNull();
});
