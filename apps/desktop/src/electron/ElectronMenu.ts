import type { ContextMenuItem, ContextMenuSource } from "@t3tools/contracts";
import * as HostProcess from "@t3tools/shared/HostProcess";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Schema from "effect/Schema";

import * as Electron from "electron";

export interface ElectronMenuPosition {
  readonly x: number;
  readonly y: number;
}

export interface ElectronMenuContextInput {
  readonly window: Electron.BrowserWindow;
  readonly items: readonly ContextMenuItem[];
  readonly position: Option.Option<ElectronMenuPosition>;
  readonly source: Option.Option<ContextMenuSource>;
  readonly menuId?: string | undefined;
}

export interface ElectronMenuUpdateContextInput {
  readonly window: Electron.BrowserWindow;
  readonly items: readonly ContextMenuItem[];
  readonly menuId?: string | undefined;
}

export interface ElectronMenuTemplateInput {
  readonly window: Electron.BrowserWindow;
  readonly template: readonly Electron.MenuItemConstructorOptions[];
  readonly frame?: Electron.WebFrameMain;
}

const ElectronMenuOperation = Schema.Literals([
  "set-application-menu",
  "popup-template",
  "show-context-menu",
  "update-context-menu",
]);

export class ElectronMenuOperationError extends Schema.TaggedError<ElectronMenuOperationError>()(
  "ElectronMenuOperationError",
  {
    operation: ElectronMenuOperation,
    platform: Schema.String,
    windowId: Schema.NullOr(Schema.Number),
    itemCount: Schema.Number,
    cause: Schema.Defect(),
  },
) {
  override get message(): string {
    const window = this.windowId === null ? "" : ` for window ${this.windowId}`;
    return `Electron menu operation ${JSON.stringify(this.operation)} failed${window} with ${this.itemCount} items on ${this.platform}.`;
  }
}

export class ElectronMenu extends Context.Service<
  ElectronMenu,
  {
    readonly setApplicationMenu: (
      template: readonly Electron.MenuItemConstructorOptions[],
    ) => Effect.Effect<void>;
    readonly pasteAndMatchStyle: Effect.Effect<void>;
    readonly showContextMenu: (
      input: ElectronMenuContextInput,
    ) => Effect.Effect<Option.Option<string>>;
    readonly updateContextMenu: (input: ElectronMenuUpdateContextInput) => Effect.Effect<void>;
    readonly popupTemplate: (input: ElectronMenuTemplateInput) => Effect.Effect<void>;
  }
>()("@t3tools/desktop/electron/ElectronMenu") {}

interface ActiveContextMenu {
  readonly menuId: string | symbol;
  menu: Electron.Menu;
  readonly popupOptions: Omit<Electron.PopupOptions, "callback">;
  readonly complete: (selectedItemId: Option.Option<string>) => void;
}

function isWindowDestroyed(window: Electron.BrowserWindow): boolean {
  try {
    return window.isDestroyed?.() === true || window.webContents?.isDestroyed?.() === true;
  } catch {
    return true;
  }
}

function readWindowId(window: Electron.BrowserWindow): number | null {
  try {
    return typeof window.id === "number" ? window.id : null;
  } catch {
    return null;
  }
}

function doesMenuUpdateMatchActive(
  activeMenuId: string | symbol,
  incomingMenuId: string | undefined,
): boolean {
  if (incomingMenuId !== undefined) {
    return activeMenuId === incomingMenuId;
  }
  return typeof activeMenuId !== "string";
}

// 32x32 (@2x for 16pt) monochrome PNGs rasterized from Lucide `ship` and `laptop` paths.
// Mid-gray pixels stay legible on both light and dark menus on Windows/Linux, while
// `setTemplateImage(true)` lets macOS tint them from the alpha channel.
const BUILTIN_MENU_ICON_DATA_URLS: Readonly<Record<string, string>> = {
  ship: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAMAAABEpIrGAAABXFBMVEVMaXF/f3+AgICBgYGBgYGAgIB/f3+AgIB/f39/f3+qqqp/f3+AgICFhYWAgICAgICAgICAgICAgIB/f3+JiYl/f39/f39/f3+BgYGAgIB/f39/f3+AgICAgIB/f3+CgoKBgYGDg4N/f3+AgICAgICAgIB/f39/f39/f39/f39/f3+BgYGAgIB/f3+Dg4OAgIB/f3+ZmZl/f39/f39/f3+BgYF/f3+FhYWAgIB/f39/f39/f39/f3+AgICAgICAgICBgYF/f3+CgoKAgICAgICAgIB/f39/f3+AgIB/f39/f39/f3+IiIh/f3+AgIB/f39/f3+AgIB/f39/f3+AgIB/f3+RkZGDg4N/f39/f39/f3+AgICAgIB/f3+AgICAgICAgIB/f39/f3+AgIB/f3+BgYF/f39/f39/f3+BgYGAgICBgYF/f39/f3+BgYGAgIB/f39/f3+AgIC91W5iAAAAc3RSTlMA+n9JVZGCqQSqAxDzF/3j7fmnIg3G2v5F2aS0+otILUcjfp19d6KuhDzKHD2tiB1tBgVSXAyEEijv/A7UlmfO/jdiL2l1XxQun6As4A+c5CQ6oWYy8fQHH3bm5FuXpmXJk7aKYTZBGszOTbM5kmA/owJegIZcKQAAAAlwSFlzAAALEwAACxMBAJqcGAAAAXJJREFUOMudk2VzwkAQhkMgQIO7Fy/udXd3d3dv3/8/09yRDEHKDOyXvHv7XPZud49hOjNtMqltCygBZVtABai6BJZZa49gDsBBvlY2WB+fV6DBLJPyeLApLhBrMoAFZnn5Dv4KiMh8K8DX5+SBS5mrARpPDWi6AXRFp7Oo+xewcXpyfD1nawmkckbphsZcqhlIk4jJC3hNRKXrgLEpuvHlt0x68fPqoO74kDQDAZLamMjWmpVNkHT6QHU2QoL2+8JUV4AKFWGfX1jupdoN7OrEvxk8HoModStAiKp9IN5qAhaAGSoKwEUroA9YqqozeFoBTqzX0OPm+BywKspzIN8McNIlGOboFAcbDPN45725t4trtsFRjAxX66Q0nAATmVtaPpObrJVjFuIoWFIpNcx7W5g+FBvl4gql92epbWoKiHb9UMpwLtExL9oH+s0U0EboSLtitPBu2ku8PdG6KqvN2I5Ho5s74unsnx/f+a8O3vsfSWB7hRtalSUAAAAASUVORK5CYII=",
  laptop:
    "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAMAAABEpIrGAAAAbFBMVEVMaXGZmZl/f39/f39/f39/f39/f39/f3+AgIB/f39/f3+qqqqBgYGAgIB/f39/f39/f3+AgICBgYEAAACAgICAgIB/f39/f39/f39/f3+CgoJ/f3+AgIB/f39/f3+BgYF/f3+AgICAgICAgID3PQiQAAAAI3RSTlMABQSs6Dy8qqmQ/ANFo772fLNRAdXp1Ci0Uid+f46AP8bHvRUnET8AAAAJcEhZcwAACxMAAAsTAQCanBgAAACJSURBVDjL7ZPHDsMgEAVdsDHu6b3O//+jLWKhyCyH3BIpc3rozQoObBT9DKuD0TPM8q2P9wgsYiecEOmdsEYd57fuNmzdoST135VSugyFLxTwFz4UKgJUk1CHhHoSWsi1Rw7tq8/GXvpmT7jZ0EAmCeNgY8ODTot03K1wJcjZColRcq0uyXcs3QD9qB+6hy8K7gAAAABJRU5ErkJggg==",
};

function normalizeContextMenuItems(source: readonly ContextMenuItem[]): ContextMenuItem[] {
  const normalizedItems: ContextMenuItem[] = [];

  for (const sourceItem of source) {
    if (typeof sourceItem.id !== "string" || typeof sourceItem.label !== "string") {
      continue;
    }

    // Native menus cannot display the web fallback's decorative headers.
    if (sourceItem.header === true) {
      continue;
    }

    const detail =
      typeof sourceItem.detail === "string" && sourceItem.detail.trim().length > 0
        ? sourceItem.detail.trim()
        : undefined;

    const normalizedItem: ContextMenuItem = {
      id: sourceItem.id,
      label: sourceItem.label,
      ...(detail !== undefined ? { detail } : {}),
      destructive: sourceItem.destructive === true,
      disabled: sourceItem.disabled === true,
      ...(sourceItem.separatorBefore === true ? { separatorBefore: true } : {}),
      ...(typeof sourceItem.checked === "boolean" ? { checked: sourceItem.checked } : {}),
      ...(typeof sourceItem.icon === "string" ? { icon: sourceItem.icon } : {}),
      ...(typeof sourceItem.iconImage === "string" ? { iconImage: sourceItem.iconImage } : {}),
    };

    if (sourceItem.children) {
      const normalizedChildren = normalizeContextMenuItems(sourceItem.children);
      if (normalizedChildren.length === 0) {
        continue;
      }
      normalizedItem.children = normalizedChildren;
    }

    normalizedItems.push(normalizedItem);
  }

  return normalizedItems;
}

// popup() takes window points; renderer CSS coordinates must account for page zoom.
const normalizePosition = (
  position: Option.Option<ElectronMenuPosition>,
  zoomFactor: number,
): Option.Option<ElectronMenuPosition> =>
  Option.filter(
    position,
    ({ x, y }) =>
      Number.isFinite(x) && Number.isFinite(y) && x >= 0 && y >= 0 && Number.isFinite(zoomFactor),
  ).pipe(
    Option.map(({ x, y }) => ({ x: Math.floor(x * zoomFactor), y: Math.floor(y * zoomFactor) })),
  );

// Renderer icons are 32px PNGs; a 2x representation keeps them 16pt and sharp on Retina.
function menuIconImage(dataUrl: string): Option.Option<Electron.NativeImage> {
  try {
    const image = Electron.nativeImage.createEmpty();
    image.addRepresentation({ scaleFactor: 2, dataURL: dataUrl });
    return image.isEmpty() ? Option.none() : Option.some(image);
  } catch {
    return Option.none();
  }
}

/** @public */
export const make = Effect.gen(function* () {
  const platform = yield* HostProcess.Platform;
  let destructiveMenuIconCache: Option.Option<Electron.NativeImage> | undefined;
  const builtInMenuIconCache = new Map<string, Option.Option<Electron.NativeImage>>();
  const activeContextMenusByWindowId = new Map<number, ActiveContextMenu>();
  const windowIdByWindow = new WeakMap<Electron.BrowserWindow, number>();

  const getBuiltInMenuIcon = (iconName: string): Option.Option<Electron.NativeImage> => {
    const cached = builtInMenuIconCache.get(iconName);
    if (cached !== undefined) {
      return cached;
    }
    const dataUrl = BUILTIN_MENU_ICON_DATA_URLS[iconName];
    if (dataUrl === undefined) {
      return Option.none();
    }
    const image = menuIconImage(dataUrl);
    if (Option.isSome(image) && platform === "darwin") {
      image.value.setTemplateImage(true);
    }
    builtInMenuIconCache.set(iconName, image);
    return image;
  };

  const getDestructiveMenuIcon = (): Option.Option<Electron.NativeImage> => {
    if (platform !== "darwin") {
      return Option.none();
    }
    if (destructiveMenuIconCache !== undefined) {
      return destructiveMenuIconCache;
    }

    try {
      const icon = Electron.nativeImage.createFromNamedImage("trash").resize({
        width: 12,
        height: 12,
      });
      icon.setTemplateImage(true);
      destructiveMenuIconCache = icon.isEmpty() ? Option.none() : Option.some(icon);
    } catch {
      destructiveMenuIconCache = Option.none();
    }

    return destructiveMenuIconCache;
  };

  const buildTemplate = (
    entries: readonly ContextMenuItem[],
    complete: (selectedItemId: Option.Option<string>) => void,
  ): Electron.MenuItemConstructorOptions[] => {
    const template: Electron.MenuItemConstructorOptions[] = [];
    let hasInsertedDestructiveSeparator = false;
    let sectionStartedByExplicitSeparator = false;
    const appendSeparator = () => {
      if (template.length === 0 || template.at(-1)?.type === "separator") return;
      template.push({ type: "separator" });
    };

    for (const item of entries) {
      if (item.separatorBefore) {
        appendSeparator();
        sectionStartedByExplicitSeparator = true;
      }
      if (
        item.destructive &&
        !hasInsertedDestructiveSeparator &&
        !sectionStartedByExplicitSeparator &&
        template.length > 0
      ) {
        appendSeparator();
        hasInsertedDestructiveSeparator = true;
      }

      const detail = item.detail;
      const formattedLabel =
        detail !== undefined && platform !== "darwin" ? `${item.label} (${detail})` : item.label;
      const itemOption: Electron.MenuItemConstructorOptions = {
        // Electron reads a single & as a mnemonic marker and drops it.
        label: formattedLabel.replaceAll("&", "&&"),
        ...(detail !== undefined && platform === "darwin" ? { sublabel: detail } : {}),
        enabled: !item.disabled,
        ...(typeof item.checked === "boolean" ? { type: "checkbox", checked: item.checked } : {}),
      };
      if (item.children && item.children.length > 0) {
        itemOption.submenu = buildTemplate(item.children, complete);
      } else {
        itemOption.click = () => complete(Option.some(item.id));
      }
      if (item.iconImage !== undefined) {
        const image = menuIconImage(item.iconImage);
        if (Option.isSome(image)) {
          itemOption.icon = image.value;
        }
      } else if (item.icon !== undefined) {
        const builtInIcon = getBuiltInMenuIcon(item.icon);
        if (Option.isSome(builtInIcon)) {
          itemOption.icon = builtInIcon.value;
        }
      }
      if (item.destructive && (!item.children || item.children.length === 0)) {
        const destructiveIcon = getDestructiveMenuIcon();
        if (Option.isSome(destructiveIcon)) {
          itemOption.icon = destructiveIcon.value;
        }
      }

      template.push(itemOption);
    }

    return template;
  };

  return ElectronMenu.of({
    pasteAndMatchStyle: Effect.sync(() => {
      const focused = Electron.webContents.getFocusedWebContents();
      // A mounted guest can report focus while the host owns the focused frame.
      const target = focused?.hostWebContents ?? focused;
      if (target && !target.isDestroyed()) {
        target.pasteAndMatchStyle();
      }
    }),
    setApplicationMenu: Effect.fn("ElectronMenu.setApplicationMenu")(function (template) {
      return Effect.try({
        try: () => {
          Electron.Menu.setApplicationMenu(Electron.Menu.buildFromTemplate([...template]));
        },
        catch: (cause) =>
          new ElectronMenuOperationError({
            operation: "set-application-menu",
            platform,
            windowId: null,
            itemCount: template.length,
            cause,
          }),
      }).pipe(Effect.orDie);
    }),
    popupTemplate: Effect.fn("ElectronMenu.popupTemplate")(function (input) {
      return input.template.length === 0
        ? Effect.void
        : Effect.try({
            try: () =>
              Electron.Menu.buildFromTemplate([...input.template]).popup({
                window: input.window,
                ...(input.frame ? { frame: input.frame } : {}),
              }),
            catch: (cause) =>
              new ElectronMenuOperationError({
                operation: "popup-template",
                platform,
                windowId: input.window.id,
                itemCount: input.template.length,
                cause,
              }),
          }).pipe(Effect.orDie);
    }),
    showContextMenu: Effect.fn("ElectronMenu.showContextMenu")(function (input) {
      return Effect.callback<Option.Option<string>>((resume) => {
        const normalizedItems = normalizeContextMenuItems(input.items);
        if (normalizedItems.length === 0 || isWindowDestroyed(input.window)) {
          resume(Effect.succeedNone);
          return;
        }

        const windowId = input.window.id;
        const webContents = input.window.webContents;
        windowIdByWindow.set(input.window, windowId);
        const previousActive = activeContextMenusByWindowId.get(windowId);
        if (previousActive !== undefined) {
          try {
            previousActive.menu.closePopup?.(input.window);
          } finally {
            previousActive.complete(Option.none());
          }
        }

        let completed = false;
        let active: ActiveContextMenu | null = null;
        const onWindowClosed = () => {
          complete(Option.none());
        };
        const onWebContentsDestroyed = () => {
          complete(Option.none());
        };
        const detachWindowListeners = () => {
          try {
            if (!input.window.isDestroyed?.()) {
              input.window.removeListener?.("closed", onWindowClosed);
            }
          } catch {
            // Ignore teardown errors if the native BrowserWindow is already destroyed.
          }
          try {
            if (!webContents?.isDestroyed?.()) {
              webContents?.removeListener?.("destroyed", onWebContentsDestroyed);
            }
          } catch {
            // Ignore teardown errors if the native WebContents is already destroyed.
          }
        };
        const cleanupEntry = () => {
          detachWindowListeners();
          if (active !== null && activeContextMenusByWindowId.get(windowId) === active) {
            activeContextMenusByWindowId.delete(windowId);
          }
        };
        const complete = (selectedItemId: Option.Option<string>) => {
          if (completed) {
            return;
          }
          completed = true;
          cleanupEntry();
          resume(Effect.succeed(selectedItemId));
        };

        try {
          const menu = Electron.Menu.buildFromTemplate(buildTemplate(normalizedItems, complete));
          const popupPosition = normalizePosition(input.position, webContents.getZoomFactor());
          const popupOptions: Omit<Electron.PopupOptions, "callback"> = Option.match(
            popupPosition,
            {
              onNone: () => ({
                window: input.window,
                ...(Option.isSome(input.source) ? { sourceType: input.source.value } : {}),
              }),
              onSome: (position) => ({
                window: input.window,
                x: position.x,
                y: position.y,
                ...(Option.isSome(input.source) ? { sourceType: input.source.value } : {}),
              }),
            },
          );
          const activeEntry: ActiveContextMenu = {
            menuId: input.menuId ?? Symbol("context-menu"),
            menu,
            popupOptions,
            complete,
          };
          active = activeEntry;
          activeContextMenusByWindowId.set(windowId, activeEntry);
          input.window.once?.("closed", onWindowClosed);
          webContents?.once?.("destroyed", onWebContentsDestroyed);
          if (isWindowDestroyed(input.window)) {
            complete(Option.none());
            return;
          }
          menu.popup({
            ...popupOptions,
            callback: () => {
              if (activeEntry.menu !== menu) return;
              complete(Option.none());
            },
          });
        } catch (cause) {
          if (completed) {
            return;
          }
          completed = true;
          cleanupEntry();
          resume(
            Effect.die(
              new ElectronMenuOperationError({
                operation: "show-context-menu",
                platform,
                windowId: typeof windowId === "number" ? windowId : null,
                itemCount: normalizedItems.length,
                cause,
              }),
            ),
          );
          return;
        }

        return Effect.sync(() => {
          if (completed) {
            return;
          }
          completed = true;
          cleanupEntry();
          if (active !== null && !isWindowDestroyed(input.window)) {
            try {
              active.menu.closePopup?.(input.window);
            } catch {
              // Ignore popup close failures while interrupting or destroying the window.
            }
          }
        });
      });
    }),
    updateContextMenu: Effect.fn("ElectronMenu.updateContextMenu")(function (input) {
      return Effect.try({
        try: () => {
          const windowId = windowIdByWindow.get(input.window) ?? readWindowId(input.window);
          if (windowId === null) {
            return;
          }
          const active = activeContextMenusByWindowId.get(windowId);
          if (active === undefined) {
            return;
          }
          if (isWindowDestroyed(input.window)) {
            active.complete(Option.none());
            return;
          }
          if (!doesMenuUpdateMatchActive(active.menuId, input.menuId)) {
            return;
          }
          const normalizedItems = normalizeContextMenuItems(input.items);
          if (normalizedItems.length === 0) {
            active.menu.closePopup(input.window);
            active.complete(Option.none());
            return;
          }
          const nextMenu = Electron.Menu.buildFromTemplate(
            buildTemplate(normalizedItems, active.complete),
          );
          const previousMenu = active.menu;
          // Swap active.menu BEFORE closing previousMenu so its dismissal callback
          // (synchronous or asynchronous) is ignored and showContextMenu stays pending.
          active.menu = nextMenu;
          previousMenu.closePopup(input.window);
          nextMenu.popup({
            ...active.popupOptions,
            callback: () => {
              if (active.menu !== nextMenu) return;
              active.complete(Option.none());
            },
          });
        },
        catch: (cause) => {
          const windowId = windowIdByWindow.get(input.window) ?? readWindowId(input.window);
          const active = windowId === null ? undefined : activeContextMenusByWindowId.get(windowId);
          if (active !== undefined) {
            active.complete(Option.none());
          }
          return new ElectronMenuOperationError({
            operation: "update-context-menu",
            platform,
            windowId,
            itemCount: input.items.length,
            cause,
          });
        },
      }).pipe(Effect.orDie);
    }),
  });
});

export const layer = Layer.effect(ElectronMenu, make);
