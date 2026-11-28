import {
  AuthOrchestrationOperateScope,
  EnvironmentId,
  ThreadId,
  type ContextMenuItem,
} from "@t3tools/contracts";
import { AsyncResult } from "effect/reactivity";
import { beforeEach, describe, expect, it, vi } from "vite-plus/test";

import type { ThreadActionMenuId } from "../components/threadActionMenu.logic";
import type { ResolvedSessionTransferMenuContext } from "../lib/sessionTransferMenu";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
}

const state = vi.hoisted(() => ({
  granted: new Set<string>(),
  effects: [] as string[],
  completed: deferred<void>(),
  sessionTransferContext: null as ResolvedSessionTransferMenuContext | null,
  transferMenuListeners: new Set<() => void>(),
  show: vi.fn<
    (
      items: ReadonlyArray<ContextMenuItem<ThreadActionMenuId>>,
      position: { x: number; y: number },
      source?: unknown,
      menuId?: string,
    ) => Promise<ThreadActionMenuId | null>
  >(),
  update:
    vi.fn<
      (items: ReadonlyArray<ContextMenuItem<ThreadActionMenuId>>, menuId?: string) => Promise<void>
    >(),
  dispatchTransfer:
    vi.fn<
      (input: {
        readonly action: ThreadActionMenuId;
        readonly context: ResolvedSessionTransferMenuContext | null;
        readonly threadRef: { readonly environmentId: EnvironmentId; readonly threadId: ThreadId };
        readonly threadTitle: string;
      }) => Promise<boolean>
    >(),
}));

function recordEffect(action: string) {
  state.effects.push(action);
  state.completed.resolve();
}

function emitTransferMenuUpdate() {
  for (const listener of state.transferMenuListeners) {
    listener();
  }
}

vi.mock("../components/CustomSnoozeDialog", () => ({ requestCustomSnooze: vi.fn() }));
vi.mock("../lib/sessionTransferMenu", () => ({
  resolveSessionTransferMenuContext: () => state.sessionTransferContext,
  subscribeSessionTransferMenuUpdates: (listener: () => void) => {
    state.transferMenuListeners.add(listener);
    return () => {
      state.transferMenuListeners.delete(listener);
    };
  },
  isSessionTransferMenuAction: (action: string) =>
    action === "move-to-local" || action.startsWith("move-to-boat:"),
  dispatchSessionTransferMenuAction: (input: {
    readonly action: ThreadActionMenuId;
    readonly context: ResolvedSessionTransferMenuContext | null;
    readonly threadRef: { readonly environmentId: EnvironmentId; readonly threadId: ThreadId };
    readonly threadTitle: string;
  }) => state.dispatchTransfer(input),
}));
vi.mock("react", () => ({
  useCallback: (callback: unknown) => callback,
  useEffect: () => {},
  useMemo: (factory: () => unknown) => factory(),
  useRef: <T>(initial: T) => ({ current: initial }),
}));
vi.mock("@tanstack/react-router", () => ({
  useRouter: () => ({ navigate: async () => recordEffect("project-settings") }),
}));
vi.mock("../state/session", () => ({
  readEnvironmentScope: (environmentId: string, scope: string) =>
    scope === AuthOrchestrationOperateScope && state.granted.has(environmentId),
  readEnvironmentScopeDenied: (environmentId: string) => !state.granted.has(environmentId),
}));
vi.mock("../state/entities", () => ({
  readEnvironmentServerConfigLoaded: () => true,
  readEnvironmentSupportsAutoSettleOptOut: () => true,
  readThreadShell: () => ({
    id: "thread",
    environmentId: "secondary",
    projectId: "project",
    title: "Thread",
    branch: "main",
    worktreePath: null,
    runtime: null,
    latestRun: null,
  }),
  useProjects: () => [{ id: "project", environmentId: "secondary" }],
}));
vi.mock("../state/environments", () => ({ usePrimaryEnvironmentId: () => "primary" }));
vi.mock("../state/threads", () => ({ threadEnvironment: { updateMetadata: "metadata" } }));
vi.mock("../state/use-atom-command", () => ({
  useAtomCommand: () => async () => {
    recordEffect("metadata");
    return AsyncResult.success(undefined);
  },
}));
vi.mock("../localApi", () => ({
  readLocalApi: () => ({
    contextMenu: { show: state.show, update: state.update, close: () => {} },
    dialogs: {
      confirm: async () => {
        recordEffect("confirm");
        return false;
      },
    },
  }),
}));
vi.mock("@t3tools/client-runtime/state/project-grouping", () => ({
  deriveLogicalProjectKeyFromSettings: () => "project",
  derivePhysicalProjectKey: () => "project",
  selectProjectGroupingSettings: () => ({}),
}));
vi.mock("../sidebarProjectGrouping", () => ({
  buildPhysicalToLogicalProjectKeyMap: () => new Map(),
}));
vi.mock("../uiStateStore", () => ({
  useUiStateStore: (select: (store: unknown) => unknown) =>
    select({
      markThreadUnread: () => recordEffect("mark-unread"),
    }),
}));
vi.mock("../components/ui/toast", () => ({
  stackedThreadToast: (toast: unknown) => toast,
  toastManager: { add: () => state.completed.resolve() },
}));
vi.mock("../components/Sidebar.snooze", () => ({
  resolveSnoozePresets: () => [
    { id: "hour", label: "In 1 hour", whenLabel: "3 PM", snoozedUntil: "2099-01-01T00:00:00Z" },
  ],
  snoozeWakeDescription: () => "later",
}));
vi.mock("./useCopyToClipboard", () => ({
  useCopyToClipboard: () => ({ copyToClipboard: () => recordEffect("copy") }),
}));
vi.mock("./useHandleNewThread", () => ({
  useNewThreadHandler: () => async () => recordEffect("draft"),
}));
vi.mock("./useSettings", () => ({
  useClientSettings: (select: (settings: unknown) => unknown) =>
    select({
      confirmThreadDelete: true,
      confirmThreadArchive: true,
      timestampFormat: "12-hour",
    }),
}));
vi.mock("./useThreadActions", () => ({
  canTurnThreadIntoProject: () => false,
  useThreadActions: () =>
    Object.fromEntries(
      [
        "markThreadUnread",
        "settleThread",
        "unsettleThread",
        "snoozeThread",
        "unsnoozeThread",
        "pinThread",
        "confirmAndUnpinThread",
        "archiveThread",
        "deleteThread",
      ].map((action) => [
        action,
        async () => {
          recordEffect(action === "markThreadUnread" ? "mark-unread" : action);
          return AsyncResult.success(undefined);
        },
      ]),
    ),
}));

import { useThreadActionMenu } from "./useThreadActionMenu";

const target = {
  environmentId: EnvironmentId.make("secondary"),
  threadId: ThreadId.make("thread"),
};
const position = { x: 10, y: 20 };
const createMenu = (options: { readonly onFind?: (threadRef: typeof target) => void } = {}) =>
  useThreadActionMenu({
    threadRef: target,
    projectCwd: "/project",
    onStartRename: () => recordEffect("rename"),
    onFind: options.onFind,
    canShareWithGuest: false,
  });

beforeEach(() => {
  state.granted = new Set(["primary"]);
  state.effects = [];
  state.completed = deferred<void>();
  state.sessionTransferContext = null;
  state.transferMenuListeners.clear();
  state.show.mockReset().mockResolvedValue(null);
  state.update.mockReset().mockResolvedValue(undefined);
  state.dispatchTransfer.mockReset().mockImplementation(async (input) => {
    recordEffect(input.action);
    return true;
  });
});

describe("thread menu permissions", () => {
  it.each([
    "rename",
    "regenerate-title",
    "delete",
    "pin",
    "settle",
    "archive",
    "move-to-local",
    "move-to-boat:skiff",
  ] as const)("%s rechecks after the native menu closes", async (action) => {
    state.granted.add("secondary");
    const choice = deferred<ThreadActionMenuId | null>();
    state.show.mockReturnValue(choice.promise);
    createMenu().openMenu(position);
    state.granted.delete("secondary");
    choice.resolve(action);
    await state.completed.promise;
    expect(state.effects).toEqual([]);
  });

  it("offers find only to a header that can open it, without task permission", async () => {
    createMenu().openMenu(position);
    expect(state.show.mock.calls[0]![0].some((item) => item.id === "find")).toBe(false);
    state.show.mockResolvedValue("find");
    const onFind = vi.fn(() => recordEffect("find"));
    createMenu({ onFind }).openMenu(position);
    await state.completed.promise;
    const items = state.show.mock.calls[1]![0];
    expect(items[0]).toMatchObject({ id: "find", label: "Find in thread" });
    expect(items[0]?.disabled).not.toBe(true);
    expect(state.effects).toEqual(["find"]);
    expect(onFind).toHaveBeenCalledExactlyOnceWith(target);
  });

  it("includes Move to Boat targets from sessionTransferContext and dispatches selection synchronously without blocking", async () => {
    state.granted.add("secondary");
    state.sessionTransferContext = {
      coordinatorId: EnvironmentId.make("primary"),
      menuState: {
        sourceIsBoat: false,
        isTransferring: false,
        canMoveToLocal: false,
        boatTargets: [
          {
            machineId: "machine-skiff-123",
            name: "skiff",
            state: "idle",
            environmentId: "env-skiff-different",
          },
        ],
      },
    };
    state.show.mockResolvedValue("move-to-boat:machine-skiff-123");
    createMenu().openMenu(position);
    // Menu must open synchronously on the same tick without awaiting Boats RPCs.
    expect(state.show).toHaveBeenCalledTimes(1);
    await state.completed.promise;
    const items = state.show.mock.calls[0]![0];
    expect(items.find((item) => item.id === "move-session")?.children).toEqual([
      {
        id: "move-to-boat:machine-skiff-123",
        label: "skiff",
        icon: "ship",
        detail: "Idle",
        disabled: false,
      },
    ]);
    expect(state.dispatchTransfer).toHaveBeenCalledWith({
      action: "move-to-boat:machine-skiff-123",
      context: state.sessionTransferContext,
      threadRef: target,
      threadTitle: "Thread",
    });
  });

  it("calls contextMenu.update when Boats resolve or vanish while open and unsubscribes on close", async () => {
    state.granted.add("secondary");
    state.sessionTransferContext = {
      coordinatorId: EnvironmentId.make("primary"),
      menuState: {
        sourceIsBoat: false,
        isTransferring: false,
        canMoveToLocal: false,
        boatTargets: [],
        isLoadingBoats: true,
      },
    };
    const choice = deferred<ThreadActionMenuId | null>();
    state.show.mockReturnValue(choice.promise);

    createMenu().openMenu(position);
    expect(state.show).toHaveBeenCalledTimes(1);
    expect(state.show.mock.calls[0]![0].find((item) => item.id === "move-session")).toMatchObject({
      id: "move-session",
      label: "Move to Boat",
      detail: "Loading Boats\u2026",
      disabled: true,
    });
    expect(state.transferMenuListeners.size).toBe(1);

    // Resolve Boats while open -> pushes updated Boat target via api.contextMenu.update.
    const resolvedContext: ResolvedSessionTransferMenuContext = {
      coordinatorId: EnvironmentId.make("primary"),
      menuState: {
        sourceIsBoat: false,
        isTransferring: false,
        canMoveToLocal: false,
        boatTargets: [{ machineId: "machine-boat-b", name: "Boat B", state: "idle" }],
      },
    };
    state.sessionTransferContext = resolvedContext;
    emitTransferMenuUpdate();

    const menuId = state.show.mock.calls[0]![3];
    expect(typeof menuId).toBe("string");
    expect(menuId!.length).toBeGreaterThan(0);

    expect(state.update).toHaveBeenCalledTimes(1);
    expect(state.update.mock.calls[0]![1]).toBe(menuId);
    expect(state.update.mock.calls[0]![0].find((item) => item.id === "move-session")).toMatchObject(
      {
        id: "move-session",
        label: "Move to Boat",
        disabled: false,
        children: [
          {
            id: "move-to-boat:machine-boat-b",
            label: "Boat B",
            icon: "ship",
            detail: "Idle",
            disabled: false,
          },
        ],
      },
    );

    // Live config drop (hasConfiguredBoats -> false) removes Move to Boat from the open menu.
    state.sessionTransferContext = null;
    emitTransferMenuUpdate();

    expect(state.update).toHaveBeenCalledTimes(2);
    expect(state.update.mock.calls[1]![1]).toBe(menuId);
    expect(
      state.update.mock.calls[1]![0].find((item) => item.id === "move-session"),
    ).toBeUndefined();

    // Restore Boat target and select it -> dispatches with the latest context and cleans up listener.
    state.sessionTransferContext = resolvedContext;
    emitTransferMenuUpdate();
    choice.resolve("move-to-boat:machine-boat-b");
    await state.completed.promise;

    expect(state.dispatchTransfer).toHaveBeenCalledWith({
      action: "move-to-boat:machine-boat-b",
      context: resolvedContext,
      threadRef: target,
      threadTitle: "Thread",
    });
    expect(state.transferMenuListeners.size).toBe(0);
  });

  it("offers only Move to Local for a Boat thread even when another Boat exists", () => {
    state.granted.add("secondary");
    state.sessionTransferContext = {
      coordinatorId: EnvironmentId.make("primary"),
      menuState: {
        sourceIsBoat: true,
        isTransferring: false,
        canMoveToLocal: true,
        boatTargets: [{ machineId: "machine-b", name: "Boat B", state: "idle" }],
      },
    };
    createMenu().openMenu(position);
    const items = state.show.mock.calls[0]![0];
    expect(items.find((item) => item.id === "move-to-local")).toMatchObject({
      id: "move-to-local",
      label: "Move to Local",
      icon: "laptop",
      disabled: false,
    });
    expect(items.find((item) => item.id === "move-session")).toBeUndefined();
  });
});
