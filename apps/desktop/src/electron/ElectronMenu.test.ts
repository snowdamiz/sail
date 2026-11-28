import { assert, describe, it } from "@effect/vitest";
import * as HostProcess from "@t3tools/shared/HostProcess";
import type * as Electron from "electron";
import * as Effect from "effect/Effect";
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

const { menu, nativeImages } = vi.hoisted(() => ({
  menu: {
    template: [] as Electron.MenuItemConstructorOptions[],
    onPopup: null as ((template: Electron.MenuItemConstructorOptions[]) => void) | null,
  },
  nativeImages: [] as Array<{ dataURL: string; scaleFactor: number }>,
}));

vi.mock("electron", () => ({
  Menu: {
    buildFromTemplate: (template: Electron.MenuItemConstructorOptions[]) => {
      menu.template = template;
      return {
        popup: (options: Electron.PopupOptions) => {
          menu.onPopup?.(template);
          options.callback?.();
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
      const electronMenu = yield* ElectronMenu.make;
      yield* electronMenu.showContextMenu({
        window: { webContents: { getZoomFactor: () => 1 } } as Electron.BrowserWindow,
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
        menu.onPopup = (template) => {
          const moveSubmenu = template[1]!.submenu as Electron.MenuItemConstructorOptions[];
          moveSubmenu[0]!.click?.({} as Electron.MenuItem, undefined, {} as Electron.KeyboardEvent);
        };
        const electronMenu = yield* ElectronMenu.make;
        const selected = yield* electronMenu.showContextMenu({
          window: { webContents: { getZoomFactor: () => 1 } } as Electron.BrowserWindow,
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
      const electronMenu = yield* ElectronMenu.make;
      yield* electronMenu.showContextMenu({
        window: { webContents: { getZoomFactor: () => 1 } } as Electron.BrowserWindow,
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
});
