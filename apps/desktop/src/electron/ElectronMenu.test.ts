import { assert, describe, it } from "@effect/vitest";
import * as HostProcess from "@t3tools/shared/HostProcess";
import type * as Electron from "electron";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Option from "effect/Option";
import { vi } from "vite-plus/test";

interface MockNativeImage {
  readonly dataURL: string | null;
  readonly scaleFactor: number | null;
  templateImage: boolean;
  addRepresentation: (rep: { dataURL: string; scaleFactor: number }) => void;
  setTemplateImage: (flag: boolean) => void;
  isEmpty: () => boolean;
}

interface MockPopupInstance {
  readonly template: Electron.MenuItemConstructorOptions[];
  popupOptions: Electron.PopupOptions | null;
  closedWindows: Array<Electron.BrowserWindow | undefined>;
  triggerClose: () => void;
}

const { menu, nativeImages } = vi.hoisted(() => ({
  menu: {
    template: [] as Electron.MenuItemConstructorOptions[],
    onPopup: null as ((template: Electron.MenuItemConstructorOptions[]) => void) | null,
    autoCloseOnPopup: true,
    syncCallbackOnClosePopup: true,
    popups: [] as MockPopupInstance[],
  },
  nativeImages: [] as Array<{ dataURL: string; scaleFactor: number }>,
}));

vi.mock("electron", () => ({
  Menu: {
    buildFromTemplate: (template: Electron.MenuItemConstructorOptions[]) => {
      menu.template = template;
      const instance: MockPopupInstance = {
        template,
        popupOptions: null,
        closedWindows: [],
        triggerClose: () => {
          instance.popupOptions?.callback?.();
        },
      };
      return {
        popup: (options: Electron.PopupOptions) => {
          instance.popupOptions = options;
          menu.popups.push(instance);
          menu.onPopup?.(template);
          if (menu.autoCloseOnPopup) {
            options.callback?.();
          }
        },
        closePopup: (browserWindow?: Electron.BrowserWindow) => {
          instance.closedWindows.push(browserWindow);
          if (menu.syncCallbackOnClosePopup) {
            instance.popupOptions?.callback?.();
          }
        },
      };
    },
  },
  nativeImage: {
    createEmpty: () => {
      let empty = true;
      let latestDataURL: string | null = null;
      let latestScaleFactor: number | null = null;
      const image: MockNativeImage = {
        get dataURL() {
          return latestDataURL;
        },
        get scaleFactor() {
          return latestScaleFactor;
        },
        templateImage: false,
        addRepresentation: (rep: { dataURL: string; scaleFactor: number }) => {
          nativeImages.push(rep);
          latestDataURL = rep.dataURL;
          latestScaleFactor = rep.scaleFactor;
          empty = !rep.dataURL.startsWith("data:image/png;base64,");
        },
        setTemplateImage: (flag: boolean) => {
          image.templateImage = flag;
        },
        isEmpty: () => empty,
      };
      return image;
    },
  },
}));

import * as ElectronMenu from "./ElectronMenu.ts";

describe("ElectronMenu", () => {
  it.effect("shows ampersands in labels instead of reading them as mnemonics", () =>
    Effect.gen(function* () {
      menu.onPopup = null;
      menu.autoCloseOnPopup = true;
      menu.popups.length = 0;
      const electronMenu = yield* ElectronMenu.make;
      yield* electronMenu.showContextMenu({
        window: { id: 1, webContents: { getZoomFactor: () => 1 } } as Electron.BrowserWindow,
        items: [
          { id: "filter", label: "Filter by R&D" },
          { id: "more", label: "A&B", children: [{ id: "child", label: "C && D" }] },
        ],
        position: Option.none(),
        source: Option.none(),
      });

      assert.deepEqual(
        menu.template.map((item) => item.label),
        ["Filter by R&&D", "A&&B"],
      );
      const submenu = menu.template[1]!.submenu as Electron.MenuItemConstructorOptions[];
      assert.equal(submenu[0]!.label, "C &&&& D");
    }).pipe(Effect.provideService(HostProcess.Platform, "win32")),
  );

  it.effect(
    "resolves renderer icon: 'ship' and icon: 'laptop' to non-empty native template icons on macOS",
    () =>
      Effect.gen(function* () {
        nativeImages.length = 0;
        menu.autoCloseOnPopup = true;
        menu.popups.length = 0;
        menu.onPopup = (template) => {
          const moveSubmenu = template[1]!.submenu as Electron.MenuItemConstructorOptions[];
          moveSubmenu[0]!.click?.({} as Electron.MenuItem, undefined, {} as Electron.KeyboardEvent);
        };
        const electronMenu = yield* ElectronMenu.make;
        const selected = yield* electronMenu.showContextMenu({
          window: { id: 2, webContents: { getZoomFactor: () => 1 } } as Electron.BrowserWindow,
          items: [
            {
              id: "move-to-local",
              label: "Move to Local",
              icon: "laptop",
              detail: "Pauses and resumes",
            },
            {
              id: "move-session",
              label: "Move to Boat",
              icon: "ship",
              detail: "Pauses and resumes",
              children: [
                {
                  id: "move-to-boat:skiff",
                  label: "skiff",
                  detail: "Idle",
                  icon: "ship",
                },
                {
                  id: "move-to-boat:dinghy",
                  label: "dinghy",
                  detail: "Creating",
                  icon: "ship",
                  disabled: true,
                },
                {
                  id: "move-to-boat:custom",
                  label: "custom",
                  icon: "ship",
                  iconImage: "data:image/png;base64,CUSTOM",
                },
              ],
            },
          ],
          position: Option.none(),
          source: Option.none(),
        });

        assert.deepEqual(selected, Option.some("move-to-boat:skiff"));

        const localItem = menu.template[0]!;
        assert.equal(localItem.label, "Move to Local");
        assert.equal(localItem.sublabel, "Pauses and resumes");
        const localIcon = localItem.icon as unknown as MockNativeImage;
        assert.isDefined(localIcon);
        assert.equal(localIcon.isEmpty(), false);
        assert.equal(localIcon.scaleFactor, 2);
        assert.equal(localIcon.templateImage, true);
        assert.isTrue(localIcon.dataURL?.startsWith("data:image/png;base64,") ?? false);

        const moveBoatItem = menu.template[1]!;
        assert.equal(moveBoatItem.label, "Move to Boat");
        assert.equal(moveBoatItem.sublabel, "Pauses and resumes");
        const shipIcon = moveBoatItem.icon as unknown as MockNativeImage;
        assert.isDefined(shipIcon);
        assert.equal(shipIcon.isEmpty(), false);
        assert.equal(shipIcon.scaleFactor, 2);
        assert.equal(shipIcon.templateImage, true);
        assert.isTrue(shipIcon.dataURL?.startsWith("data:image/png;base64,") ?? false);
        assert.notEqual(shipIcon.dataURL, localIcon.dataURL);

        const submenu = moveBoatItem.submenu as Electron.MenuItemConstructorOptions[];
        assert.equal(submenu.length, 3);
        assert.equal(submenu[0]!.label, "skiff");
        assert.equal(submenu[0]!.sublabel, "Idle");
        assert.equal(submenu[0]!.enabled, true);
        assert.equal(submenu[0]!.icon, moveBoatItem.icon);
        assert.equal(submenu[1]!.label, "dinghy");
        assert.equal(submenu[1]!.sublabel, "Creating");
        assert.equal(submenu[1]!.enabled, false);
        assert.equal(submenu[1]!.icon, moveBoatItem.icon);

        // Explicit iconImage still takes precedence over icon.
        const customIcon = submenu[2]!.icon as unknown as MockNativeImage;
        assert.equal(customIcon.dataURL, "data:image/png;base64,CUSTOM");
      }).pipe(Effect.provideService(HostProcess.Platform, "darwin")),
  );

  it.effect("appends detail to labels and resolves built-in icons on non-macOS platforms", () =>
    Effect.gen(function* () {
      menu.onPopup = null;
      menu.autoCloseOnPopup = true;
      menu.popups.length = 0;
      const electronMenu = yield* ElectronMenu.make;
      yield* electronMenu.showContextMenu({
        window: { id: 3, webContents: { getZoomFactor: () => 1 } } as Electron.BrowserWindow,
        items: [
          {
            id: "move-to-local",
            label: "Move to Local",
            icon: "laptop",
          },
          {
            id: "move-session",
            label: "Move to Boat",
            icon: "ship",
            detail: "Pauses & resumes",
            children: [
              { id: "move-to-boat:skiff", label: "skiff", icon: "ship", detail: "Working" },
              {
                id: "move-to-boat:broken",
                label: "broken",
                icon: "ship",
                detail: "Error",
                disabled: true,
              },
            ],
          },
        ],
        position: Option.none(),
        source: Option.none(),
      });

      const localIcon = menu.template[0]!.icon as unknown as MockNativeImage;
      assert.isDefined(localIcon);
      assert.equal(localIcon.isEmpty(), false);
      assert.equal(localIcon.templateImage, false);

      assert.equal(menu.template[1]!.label, "Move to Boat (Pauses && resumes)");
      assert.isUndefined(menu.template[1]!.sublabel);
      const shipIcon = menu.template[1]!.icon as unknown as MockNativeImage;
      assert.isDefined(shipIcon);
      assert.equal(shipIcon.isEmpty(), false);
      const submenu = menu.template[1]!.submenu as Electron.MenuItemConstructorOptions[];
      assert.equal(submenu[0]!.label, "skiff (Working)");
      assert.equal(submenu[0]!.enabled, true);
      assert.equal(submenu[0]!.icon, menu.template[1]!.icon);
      assert.equal(submenu[1]!.label, "broken (Error)");
      assert.equal(submenu[1]!.enabled, false);
    }).pipe(Effect.provideService(HostProcess.Platform, "linux")),
  );

  it.effect(
    "replaces an open native popup via updateContextMenu without prematurely resolving showContextMenu",
    () =>
      Effect.gen(function* () {
        menu.onPopup = null;
        menu.autoCloseOnPopup = false;
        menu.syncCallbackOnClosePopup = true;
        menu.popups.length = 0;

        const window = {
          id: 42,
          webContents: { getZoomFactor: () => 1.5 },
        } as Electron.BrowserWindow;
        const electronMenu = yield* ElectronMenu.make;

        const selectionDeferred = yield* Deferred.make<Option.Option<string>>();
        const fiber = yield* Effect.forkChild(
          electronMenu
            .showContextMenu({
              window,
              items: [
                {
                  id: "move-session",
                  label: "Move to Boat",
                  detail: "Loading Boats\u2026",
                  icon: "ship",
                  disabled: true,
                },
              ],
              position: Option.some({ x: 100, y: 200 }),
              source: Option.some("keyboard"),
            })
            .pipe(Effect.tap((selected) => Deferred.succeed(selectionDeferred, selected))),
        );

        yield* Effect.yieldNow;
        assert.equal(menu.popups.length, 1);
        const firstPopup = menu.popups[0]!;
        assert.equal(firstPopup.template[0]!.label, "Move to Boat");
        assert.equal(firstPopup.template[0]!.sublabel, "Loading Boats\u2026");
        assert.equal(firstPopup.template[0]!.enabled, false);
        assert.equal(firstPopup.popupOptions?.x, 150);
        assert.equal(firstPopup.popupOptions?.y, 300);
        assert.equal(firstPopup.popupOptions?.sourceType, "keyboard");

        // Update the open menu with real Boat targets (sync closePopup callback fires immediately).
        yield* electronMenu.updateContextMenu({
          window,
          items: [
            {
              id: "move-session",
              label: "Move to Boat",
              icon: "ship",
              children: [
                {
                  id: "move-to-boat:machine-skiff-42",
                  label: "skiff",
                  detail: "Idle",
                  icon: "ship",
                },
              ],
            },
          ],
        });

        // Previous popup was closed, and a late async dismissal callback is also ignored.
        assert.deepEqual(firstPopup.closedWindows, [window]);
        firstPopup.triggerClose();
        assert.equal(yield* Deferred.isDone(selectionDeferred), false);

        // Next popup opened at the exact same zoomed position and sourceType with ship icon.
        assert.equal(menu.popups.length, 2);
        const secondPopup = menu.popups[1]!;
        assert.equal(secondPopup.popupOptions?.window, window);
        assert.equal(secondPopup.popupOptions?.x, 150);
        assert.equal(secondPopup.popupOptions?.y, 300);
        assert.equal(secondPopup.popupOptions?.sourceType, "keyboard");
        const moveItem = secondPopup.template[0]!;
        assert.equal(moveItem.label, "Move to Boat");
        assert.equal(moveItem.enabled, true);
        const shipIcon = moveItem.icon as unknown as MockNativeImage;
        assert.isDefined(shipIcon);
        assert.equal(shipIcon.isEmpty(), false);
        assert.equal(shipIcon.templateImage, true);
        const submenu = moveItem.submenu as Electron.MenuItemConstructorOptions[];
        assert.equal(submenu.length, 1);
        assert.equal(submenu[0]!.label, "skiff");
        assert.equal(submenu[0]!.sublabel, "Idle");
        assert.equal(submenu[0]!.icon, moveItem.icon);

        // Clicking the updated Boat item resolves the ORIGINAL showContextMenu call.
        submenu[0]!.click?.({} as Electron.MenuItem, undefined, {} as Electron.KeyboardEvent);
        const selected = yield* Fiber.join(fiber);
        assert.deepEqual(selected, Option.some("move-to-boat:machine-skiff-42"));
      }).pipe(Effect.provideService(HostProcess.Platform, "darwin")),
  );

  it.effect("treats updateContextMenu as a no-op with no open menu and closes on empty items", () =>
    Effect.gen(function* () {
      menu.onPopup = null;
      menu.autoCloseOnPopup = false;
      menu.syncCallbackOnClosePopup = false;
      menu.popups.length = 0;

      const window = {
        id: 99,
        webContents: { getZoomFactor: () => 1 },
      } as Electron.BrowserWindow;
      const electronMenu = yield* ElectronMenu.make;

      // No open menu -> clean no-op.
      yield* electronMenu.updateContextMenu({
        window,
        items: [{ id: "rename", label: "Rename" }],
      });
      assert.equal(menu.popups.length, 0);

      // Open a menu, then update with empty items -> closes active popup and resolves Option.none().
      const fiber = yield* Effect.forkChild(
        electronMenu.showContextMenu({
          window,
          items: [{ id: "rename", label: "Rename" }],
          position: Option.none(),
          source: Option.none(),
        }),
      );
      yield* Effect.yieldNow;
      assert.equal(menu.popups.length, 1);

      yield* electronMenu.updateContextMenu({
        window,
        items: [],
      });

      assert.deepEqual(menu.popups[0]!.closedWindows, [window]);
      const selected = yield* Fiber.join(fiber);
      assert.deepEqual(selected, Option.none());
    }).pipe(Effect.provideService(HostProcess.Platform, "darwin")),
  );
});
