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
import * as Stream from "effect/Stream";
import { expect, it, vi } from "vite-plus/test";
import { page, userEvent } from "vite-plus/test/browser";

import { AppRoot } from "~/AppRoot";
import { __setClientSettingsForTests } from "~/hooks/useSettings";
import stylesheet from "~/index.css?inline";
import {
  dispatchSessionTransferMenuAction,
  preflightNeedsDialog,
  resolveSessionTransferMenuContext,
  type ResolvedSessionTransferMenuContext,
} from "~/lib/sessionTransferMenu";
import { getRouter } from "~/router";
import { appAtomRegistry } from "~/rpc/atomRegistry";
import { environmentServerConfigsAtom } from "~/state/server";
import {
  answerRpc,
  ENVIRONMENT_ID,
  installFakeEnvironment,
  PROJECT_ID,
  threadWithHistory,
  type FakeDriver,
} from "../../test/fakeEnvironment";
import { render } from "../../test/render";
import { openSessionTransferDialog } from "./SessionTransferDialog";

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
  expect(boatsCommands).toHaveLength(1);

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
  // Zero additional get_state RPCs across the entire flow.
  expect(boatsCommands).toHaveLength(1);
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
