import type { ContextMenuItem } from "@t3tools/contracts";
import type { SnoozePreset } from "@t3tools/client-runtime/state/thread-settled";
import { msg } from "gt-react";

import { m, type MessageResolver } from "../i18n/messages";

export type ThreadActionMenuId =
  | "find"
  | "new-thread-on-branch"
  | "filter-by-project"
  | "turn-into-project"
  | "project-settings"
  | "pin"
  | "unpin"
  | "settle"
  | "unsettle"
  | "auto-settle"
  | "auto-settle:enabled"
  | "auto-settle:disabled"
  | "snooze"
  | `snooze:${string}`
  | "unsnooze"
  | "rename"
  | "regenerate-title"
  | "mark-unread"
  | "share-guest"
  | "move-session"
  | "move-to-local"
  | `move-to-boat:${string}`
  | "copy"
  | "copy-path"
  | "copy-branch"
  | "copy-thread"
  | "copy-thread-id"
  | "archive"
  | "delete";

export type ThreadActionMenuBoatMachineState =
  | "idle"
  | "working"
  | "asleep"
  | "sleeping"
  | "waking"
  | "creating"
  | "error"
  | "missing"
  | "unknown";

export interface ThreadActionMenuBoatTarget {
  readonly machineId: string;
  readonly name: string;
  readonly state: ThreadActionMenuBoatMachineState;
  readonly environmentId?: string | null;
}

export interface ThreadActionMenuSessionTransferState {
  readonly sourceIsBoat: boolean;
  readonly isTransferring: boolean;
  readonly canMoveToLocal: boolean;
  readonly boatTargets: ReadonlyArray<ThreadActionMenuBoatTarget>;
  readonly isLoadingBoats?: boolean;
}

export type DraftActionMenuId =
  | "copy"
  | "copy-path"
  | "copy-branch"
  | "project-settings"
  | "discard";

export function buildDraftActionMenuItems(
  options: {
    readonly hasPath: boolean;
    readonly hasBranch: boolean;
    readonly hasProject: boolean;
  },
  resolve: MessageResolver = m,
): ReadonlyArray<ContextMenuItem<DraftActionMenuId>> {
  return [
    {
      id: "copy",
      label: resolve(msg("Copy", { $context: "submenu of things to copy" })),
      icon: "copy",
      disabled: !options.hasPath && !options.hasBranch,
      children: [
        ...(options.hasPath
          ? [
              {
                id: "copy-path" as const,
                label: resolve(msg("Path", { $context: "copy the file path" })),
                icon: "folder",
              },
            ]
          : []),
        ...(options.hasBranch
          ? [
              {
                id: "copy-branch" as const,
                label: resolve(msg("Branch", { $context: "copy the git branch name" })),
                icon: "git-branch",
              },
            ]
          : []),
      ],
    },
    ...(options.hasProject
      ? [
          {
            id: "project-settings" as const,
            label: resolve(msg("Project settings")),
            icon: "settings",
          },
        ]
      : []),
    {
      id: "discard",
      label: resolve(msg("Discard draft")),
      icon: "trash",
      destructive: true,
      separatorBefore: true,
    },
  ];
}

export interface ThreadActionMenuState {
  readonly canOperate: boolean;
  /** Settle, snooze and their undo stay available until the host denies the operate scope. */
  readonly canTriage?: boolean;
  readonly canFind?: boolean;
  /** False where no inline title editor is rendered, such as sidebar search results. */
  readonly canRename?: boolean;
  readonly branch: string | null;
  readonly projectFilter: {
    readonly label: string;
    readonly isActive: boolean;
  } | null;
  readonly isPinned: boolean;
  readonly isSettled: boolean;
  readonly autoSettleEnabled: boolean;
  readonly isSnoozed: boolean;
  readonly canSnoozeNow: boolean;
  readonly isRegeneratingTitle: boolean;
  /** Archive rejects attached providers, so disable it while running. */
  readonly isRunning: boolean;
  /** The server marks unread against the latest run's completion, so in-flight runs cannot be. */
  readonly hasCompletedRun: boolean;
  readonly supports: {
    readonly settlement: boolean;
    readonly autoSettleOptOut: boolean;
    readonly snooze: boolean;
    readonly pinning: boolean;
    readonly titleRegeneration: boolean;
  };
  readonly snoozePresets: ReadonlyArray<SnoozePreset>;
  /** Guest links need their own grant, so the caller checks it instead of `canOperate`. */
  readonly canShareWithGuest?: boolean;
  /** A No project thread with its own folder, on a server that can promote it. */
  readonly canTurnIntoProject?: boolean;
  /** Bidirectional Local <-> Boat session transfer options; omit when no Boat targets exist. */
  readonly sessionTransfer?: ThreadActionMenuSessionTransferState | null;
}

/** Local navigation, read markers, and copying remain available to read-only clients. */
export function threadActionRequiresOperate(action: ThreadActionMenuId): boolean {
  return ![
    "find",
    "new-thread-on-branch",
    "project-settings",
    "mark-unread",
    "share-guest",
    "copy",
    "copy-path",
    "copy-branch",
    "copy-thread",
    "copy-thread-id",
  ].includes(action);
}

export function isThreadTriageAction(action: string): boolean {
  return (
    action === "settle" ||
    action === "unsettle" ||
    action === "snooze" ||
    action === "unsnooze" ||
    action.startsWith("snooze:")
  );
}

function boatTargetMenuPresentation(
  state: ThreadActionMenuBoatMachineState,
  resolve: MessageResolver,
): { readonly detail: string | undefined; readonly disabled: boolean } {
  switch (state) {
    case "idle":
      return {
        detail: resolve(msg("Idle", { $context: "Boat machine status" })),
        disabled: false,
      };
    case "working":
      return {
        detail: resolve(msg("Working", { $context: "Boat machine status" })),
        disabled: false,
      };
    case "asleep":
    case "sleeping":
      return {
        detail: resolve(msg("Asleep", { $context: "Boat machine status" })),
        disabled: false,
      };
    case "waking":
      return {
        detail: resolve(msg("Waking", { $context: "Boat machine status" })),
        disabled: false,
      };
    case "creating":
      return {
        detail: resolve(msg("Creating", { $context: "Boat machine status" })),
        disabled: true,
      };
    case "error":
      return {
        detail: resolve(msg("Error", { $context: "Boat machine status" })),
        disabled: true,
      };
    case "missing":
      return {
        detail: resolve(msg("Missing", { $context: "Boat machine status" })),
        disabled: true,
      };
    case "unknown":
      return { detail: undefined, disabled: false };
  }
}

function buildSessionTransferMenuItems(
  state: ThreadActionMenuState,
  resolve: MessageResolver,
): ReadonlyArray<ContextMenuItem<ThreadActionMenuId>> {
  const transfer = state.sessionTransfer;
  if (!transfer) return [];

  // Session transfer supports Local <-> Boat only: Boat threads can move to Local,
  // while Local threads can move to a configured Boat.
  const showMoveToLocal = transfer.sourceIsBoat && transfer.canMoveToLocal;
  const showMoveToBoat = !transfer.sourceIsBoat && transfer.boatTargets.length > 0;
  const showLoadingBoats =
    !transfer.sourceIsBoat && !showMoveToBoat && transfer.isLoadingBoats === true;
  if (!showMoveToLocal && !showMoveToBoat && !showLoadingBoats) return [];

  const parentDetail = transfer.isTransferring
    ? resolve(msg("Moving\u2026", { $context: "session transfer in progress" }))
    : state.isRunning
      ? resolve(msg("Pauses and resumes"))
      : undefined;

  const moveItems: ContextMenuItem<ThreadActionMenuId>[] = [];

  if (showMoveToLocal) {
    moveItems.push({
      id: "move-to-local",
      label: resolve(msg("Move to Local")),
      icon: "laptop",
      disabled: transfer.isTransferring,
      separatorBefore: true,
      ...(parentDetail !== undefined ? { detail: parentDetail } : {}),
    });
  }

  if (showMoveToBoat) {
    moveItems.push({
      id: "move-session",
      label: resolve(msg("Move to Boat")),
      icon: "ship",
      disabled: transfer.isTransferring,
      separatorBefore: moveItems.length === 0,
      ...(parentDetail !== undefined ? { detail: parentDetail } : {}),
      children: transfer.boatTargets.map((boat) => {
        const presentation = boatTargetMenuPresentation(boat.state, resolve);
        return {
          id: `move-to-boat:${boat.machineId}` as const,
          label: boat.name,
          icon: "ship",
          disabled: transfer.isTransferring || presentation.disabled,
          ...(presentation.detail !== undefined ? { detail: presentation.detail } : {}),
        };
      }),
    });
  } else if (showLoadingBoats) {
    moveItems.push({
      id: "move-session",
      label: resolve(msg("Move to Boat")),
      detail: resolve(msg("Loading Boats\u2026")),
      icon: "ship",
      disabled: true,
      separatorBefore: moveItems.length === 0,
    });
  }

  return moveItems;
}

export function buildThreadActionMenuItems(
  state: ThreadActionMenuState,
  resolve: MessageResolver = m,
): ReadonlyArray<ContextMenuItem<ThreadActionMenuId>> {
  const items: ReadonlyArray<ContextMenuItem<ThreadActionMenuId>> = [
    ...(state.canFind
      ? [{ id: "find" as const, label: resolve(msg("Find in thread")), icon: "text-search" }]
      : []),
    ...(state.branch
      ? [
          {
            id: "new-thread-on-branch" as const,
            label: resolve(msg("New thread on {branch}", { branch: state.branch })),
            icon: "message-square-plus",
          },
        ]
      : []),
    ...(state.supports.pinning
      ? [
          state.isPinned
            ? { id: "unpin" as const, label: resolve(msg("Unpin thread")), icon: "pin-off" }
            : { id: "pin" as const, label: resolve(msg("Pin thread")), icon: "pin" },
        ]
      : []),
    ...(state.supports.settlement
      ? [
          state.isSettled
            ? {
                id: "unsettle" as const,
                label: resolve(msg("Un-settle thread")),
                icon: "circle-check",
              }
            : { id: "settle" as const, label: resolve(msg("Settle thread")), icon: "circle-check" },
        ]
      : []),
    ...(state.supports.snooze
      ? [
          state.isSnoozed
            ? { id: "unsnooze" as const, label: resolve(msg("Wake thread")), icon: "clock" }
            : {
                id: "snooze" as const,
                label: resolve(msg("Snooze", { $context: "verb, snooze the thread" })),
                icon: "clock",
                disabled: !state.canSnoozeNow,
                children: [
                  ...state.snoozePresets.map((preset) => ({
                    id: `snooze:${preset.id}` as const,
                    label: preset.label,
                    detail: preset.whenLabel,
                  })),
                  {
                    id: "snooze:custom" as const,
                    label: resolve(msg("Custom\u2026")),
                    separatorBefore: state.snoozePresets.length > 0,
                  },
                ],
              },
        ]
      : []),
    {
      id: "rename",
      label: resolve(msg("Rename thread")),
      icon: "pencil",
      disabled: state.canRename === false,
      separatorBefore: true,
    },
    ...(state.supports.titleRegeneration
      ? [
          {
            id: "regenerate-title" as const,
            label: state.isRegeneratingTitle
              ? resolve(msg("Regenerating\u2026"))
              : resolve(msg("Regenerate title")),
            icon: "refresh-cw",
            disabled: state.isRegeneratingTitle,
          },
        ]
      : []),
    ...(state.hasCompletedRun && !state.isRunning
      ? [{ id: "mark-unread" as const, label: resolve(msg("Mark unread")), icon: "mail-open" }]
      : []),
    ...(state.canShareWithGuest
      ? [{ id: "share-guest" as const, label: resolve(msg("Share with guest")), icon: "user-plus" }]
      : []),
    ...(state.projectFilter
      ? [
          {
            id: "filter-by-project" as const,
            label: state.projectFilter.isActive
              ? resolve(msg("Show all projects"))
              : resolve(msg("Filter by {project}", { project: state.projectFilter.label })),
            icon: "folder-tree",
          },
        ]
      : []),
    ...(state.canTurnIntoProject
      ? [
          {
            id: "turn-into-project" as const,
            label: resolve(msg("Turn into project")),
            icon: "folder-plus",
            disabled: state.isRunning,
          },
        ]
      : []),
    ...(state.supports.autoSettleOptOut
      ? [
          {
            id: "auto-settle" as const,
            label: resolve(msg("Auto-settle behavior")),
            icon: "timer",
            children: [
              {
                id: "auto-settle:enabled" as const,
                label: resolve(msg("Follow settings")),
                checked: state.autoSettleEnabled,
              },
              {
                id: "auto-settle:disabled" as const,
                label: resolve(msg("Never", { $context: "auto-settle never" })),
                checked: !state.autoSettleEnabled,
              },
            ],
          },
        ]
      : []),
    {
      id: "copy",
      label: resolve(msg("Copy", { $context: "submenu of things to copy" })),
      icon: "copy",
      separatorBefore: true,
      children: [
        {
          id: "copy-path",
          label: resolve(msg("Path", { $context: "copy the file path" })),
          icon: "folder",
        },
        ...(state.branch
          ? [
              {
                id: "copy-branch" as const,
                label: resolve(msg("Branch", { $context: "copy the git branch name" })),
                icon: "git-branch",
              },
            ]
          : []),
        {
          id: "copy-thread",
          label: resolve(msg("Thread", { $context: "copy the thread contents" })),
          icon: "message-square",
        },
        { id: "copy-thread-id", label: resolve(msg("Thread ID")), icon: "hash" },
      ],
    },
    { id: "project-settings", label: resolve(msg("Project settings")), icon: "settings" },
    ...buildSessionTransferMenuItems(state, resolve),
    {
      id: "archive",
      label: resolve(msg("Archive thread")),
      icon: "archive",
      disabled: state.isRunning,
      separatorBefore: true,
    },
    {
      id: "delete",
      label: resolve(msg("Delete", { $context: "verb, delete the thread" })),
      destructive: true,
      icon: "trash",
    },
  ];
  return state.canOperate
    ? items
    : items.map((item) =>
        threadActionRequiresOperate(item.id) &&
        !(state.canTriage === true && isThreadTriageAction(item.id))
          ? {
              ...item,
              disabled: true,
              ...(item.children
                ? { children: item.children.map((child) => ({ ...child, disabled: true })) }
                : {}),
            }
          : item,
      );
}
