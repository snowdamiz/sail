import { EnvironmentId, ProjectId } from "@t3tools/contracts";
import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import { describe, expect, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as SqlitePersistence from "../persistence/Sqlite.ts";
import { LogicalProjectCatalog, layer, repositorySource } from "./LogicalProjectCatalog.ts";

const catalogLayer = layer.pipe(
  Layer.provideMerge(Layer.merge(SqlitePersistence.layerMemory, NodeCrypto.layer)),
);
const source = {
  title: "My app",
  remoteUrl: "https://github.com/example/app.git",
  relativePath: "",
};

describe("logical project catalog", () => {
  it("does not store embedded credentials or allow paths outside the checkout", () => {
    expect(
      repositorySource({
        ...source,
        remoteUrl: "https://user:secret@github.com/example/app.git?token=secret",
      })?.remoteUrl,
    ).toBe(source.remoteUrl);
    for (const relativePath of ["../other", "/absolute", "x/../../other", "C:\\file", "x//y"]) {
      expect(repositorySource({ ...source, relativePath })).toBeNull();
    }
    expect(repositorySource({ ...source, remoteUrl: "/local/repo" })).toBeNull();
  });

  it.effect(
    "imports a local project under the same credential identity and preserves its configuration",
    () =>
      Effect.gen(function* () {
        const catalog = yield* LogicalProjectCatalog;
        const checkout = {
          environmentId: EnvironmentId.make("local"),
          projectId: ProjectId.make("preexisting-checkout"),
        };
        const configuration = {
          title: "Existing name",
          icon: null,
          pinned: true,
          archived: false,
          scripts: [],
        };
        const imported = yield* catalog.register(source, configuration, checkout);
        expect(imported.id).toBe(checkout.projectId);
        expect(imported.checkouts).toEqual([checkout]);
        expect(imported.configuration).toEqual(configuration);
        expect(
          yield* catalog.register(source, { ...configuration, title: "Stale name" }, checkout),
        ).toEqual(imported);
        expect(
          (yield* Effect.flip(
            catalog.register(source, configuration, {
              ...checkout,
              projectId: ProjectId.make("different-checkout"),
            }),
          )).message,
        ).toContain("another project identity");
      }).pipe(Effect.provide(catalogLayer)),
  );

  it.effect(
    "registers without a checkout, prevents stale edits, and keeps distinct physical bindings",
    () =>
      Effect.gen(function* () {
        const catalog = yield* LogicalProjectCatalog;
        const first = yield* catalog.register(source);
        expect(first.checkouts).toEqual([]);
        expect(
          (yield* catalog.register({ ...source, remoteUrl: "git@github.com:example/app.git" })).id,
        ).toBe(first.id);
        const nested = yield* catalog.register({ ...source, relativePath: "packages/api" });
        expect(nested.id).not.toBe(first.id);
        const local = {
          environmentId: EnvironmentId.make("local"),
          projectId: ProjectId.make("local-checkout"),
        };
        const boat = {
          environmentId: EnvironmentId.make("boat"),
          projectId: ProjectId.make("boat-checkout"),
        };
        yield* catalog.bind(first.id, local);
        yield* catalog.bind(first.id, boat);
        expect((yield* catalog.bind(first.id, boat)).checkouts).toEqual([boat, local]);
        expect((yield* Effect.flip(catalog.bind(nested.id, boat))).message).toContain(
          "another logical project",
        );
        const updated = yield* catalog.update({
          id: first.id,
          expectedRevision: first.revision,
          configuration: { ...first.configuration, title: "Renamed on Boat" },
        });
        expect(updated.revision).toBe(1);
        expect(
          (yield* Effect.flip(
            catalog.update({
              id: first.id,
              expectedRevision: 0,
              configuration: first.configuration,
            }),
          )).message,
        ).toContain("Reload");
        expect((yield* catalog.list).find(({ id }) => id === first.id)).toEqual(updated);
      }).pipe(Effect.provide(catalogLayer)),
  );
});
