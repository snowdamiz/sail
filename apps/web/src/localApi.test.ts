import {
  type ConfirmDialogOptions,
  type ContextMenuItem,
  type DesktopBridge,
} from "@t3tools/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";

const showContextMenuFallbackMock =
  vi.fn<
    <T extends string>(
      items: readonly ContextMenuItem<T>[],
      position?: { x: number; y: number },
    ) => Promise<T | null>
  >();
const updateContextMenuFallbackMock =
  vi.fn<<T extends string>(items: readonly ContextMenuItem<T>[]) => boolean>();
const dismissContextMenuMock = vi.fn<() => void>();

const requestConfirmDialogMock =
  vi.fn<(message: string, options?: ConfirmDialogOptions) => Promise<boolean> | undefined>();

vi.mock("./contextMenuFallback", () => ({
  showContextMenuFallback: showContextMenuFallbackMock,
  updateContextMenuFallback: updateContextMenuFallbackMock,
  dismissContextMenu: dismissContextMenuMock,
}));

vi.mock("./confirmDialog", () => ({
  requestConfirmDialog: requestConfirmDialogMock,
}));

function createLocalStorageStub(): Storage {
  const values = new Map<string, string>();
  return {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => {
      values.set(key, value);
    },
    removeItem: (key) => {
      values.delete(key);
    },
    clear: () => values.clear(),
    key: (index) => [...values.keys()][index] ?? null,
    get length() {
      return values.size;
    },
  };
}

function testWindow(): Window & typeof globalThis {
  return globalThis.window ?? (globalThis as unknown as Window & typeof globalThis);
}

beforeEach(() => {
  vi.resetModules();
  vi.clearAllMocks();
  if (globalThis.window === undefined) {
    Object.defineProperty(globalThis, "window", {
      configurable: true,
      value: globalThis,
    });
  }
  Reflect.deleteProperty(testWindow(), "desktopBridge");
  Object.defineProperty(testWindow(), "localStorage", {
    configurable: true,
    value: createLocalStorageStub(),
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("LocalApi", () => {
  it("fails closed in a browser when no themed host is available", async () => {
    requestConfirmDialogMock.mockReturnValue(undefined);
    const { createLocalApi } = await import("./localApi");

    await expect(createLocalApi().dialogs.confirm("Delete this thread?")).resolves.toBe(false);
  });

  it("forwards contextMenu.update to desktopBridge.updateContextMenu when desktopBridge is present", async () => {
    const updateContextMenu = vi.fn(async () => undefined);
    testWindow().desktopBridge = {
      updateContextMenu,
    } as unknown as DesktopBridge;
    const { createLocalApi } = await import("./localApi");
    const items: readonly ContextMenuItem[] = [
      { id: "move-to-boat:skiff", label: "skiff", icon: "ship" },
    ];

    await createLocalApi().contextMenu.update(items);

    expect(updateContextMenu).toHaveBeenCalledExactlyOnceWith(items);
    expect(updateContextMenuFallbackMock).not.toHaveBeenCalled();
  });

  it("forwards contextMenu.update to updateContextMenuFallback when desktopBridge is absent", async () => {
    updateContextMenuFallbackMock.mockReturnValue(true);
    const { createLocalApi } = await import("./localApi");
    const items: readonly ContextMenuItem[] = [
      { id: "move-to-boat:skiff", label: "skiff", icon: "ship" },
    ];

    await createLocalApi().contextMenu.update(items);

    expect(updateContextMenuFallbackMock).toHaveBeenCalledExactlyOnceWith(items);
  });
});
