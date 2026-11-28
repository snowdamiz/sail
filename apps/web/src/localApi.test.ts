import {
  type ConfirmDialogOptions,
  type ContextMenuItem,
  type ContextMenuSource,
  type DesktopBridge,
} from "@t3tools/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";

const showContextMenuFallbackMock =
  vi.fn<
    <T extends string>(
      items: readonly ContextMenuItem<T>[],
      position?: { x: number; y: number },
      source?: ContextMenuSource,
      menuId?: string,
    ) => Promise<T | null>
  >();
const updateContextMenuFallbackMock =
  vi.fn<<T extends string>(items: readonly ContextMenuItem<T>[], menuId?: string) => boolean>();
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

  it("forwards contextMenu.show and contextMenu.update (with menuId) to desktopBridge when present", async () => {
    const showContextMenu = vi.fn(async () => "move-to-boat:skiff");
    const updateContextMenu = vi.fn(async () => undefined);
    testWindow().desktopBridge = {
      showContextMenu,
      updateContextMenu,
    } as unknown as DesktopBridge;
    const { createLocalApi } = await import("./localApi");
    const api = createLocalApi();
    const items: readonly ContextMenuItem[] = [
      { id: "move-to-boat:skiff", label: "skiff", icon: "ship" },
    ];

    await expect(
      api.contextMenu.show(items, { x: 12, y: 34 }, "mouse", "menu-token-1"),
    ).resolves.toBe("move-to-boat:skiff");
    await api.contextMenu.update(items, "menu-token-1");

    expect(showContextMenu).toHaveBeenCalledExactlyOnceWith(
      items,
      { x: 12, y: 34 },
      "mouse",
      "menu-token-1",
    );
    expect(updateContextMenu).toHaveBeenCalledExactlyOnceWith(items, "menu-token-1");
    expect(showContextMenuFallbackMock).not.toHaveBeenCalled();
    expect(updateContextMenuFallbackMock).not.toHaveBeenCalled();
  });

  it("forwards contextMenu.show and contextMenu.update (with menuId) to web fallback when desktopBridge is absent", async () => {
    showContextMenuFallbackMock.mockResolvedValue("move-to-boat:skiff");
    updateContextMenuFallbackMock.mockReturnValue(true);
    const { createLocalApi } = await import("./localApi");
    const api = createLocalApi();
    const items: readonly ContextMenuItem[] = [
      { id: "move-to-boat:skiff", label: "skiff", icon: "ship" },
    ];

    await expect(
      api.contextMenu.show(items, { x: 12, y: 34 }, "keyboard", "menu-token-2"),
    ).resolves.toBe("move-to-boat:skiff");
    await api.contextMenu.update(items, "menu-token-2");

    expect(showContextMenuFallbackMock).toHaveBeenCalledExactlyOnceWith(
      items,
      { x: 12, y: 34 },
      "keyboard",
      "menu-token-2",
    );
    expect(updateContextMenuFallbackMock).toHaveBeenCalledExactlyOnceWith(items, "menu-token-2");
  });
});
