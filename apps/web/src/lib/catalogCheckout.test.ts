import { EnvironmentId, LogicalProjectId, ProjectId } from "@t3tools/contracts";
import { AsyncResult } from "effect/reactivity";
import { expect, it, vi } from "vite-plus/test";

import {
  canCreateForCatalogCheckout,
  catalogCheckoutPlan,
  prepareCatalogCheckout,
} from "./catalogCheckout";

const mock = vi.hoisted(() => ({
  query: vi.fn(),
  command: vi.fn(),
  readEnvironment: vi.fn(),
  register: { label: "register" },
  prepare: { label: "prepare" },
}));
vi.mock("@t3tools/client-runtime/state/runtime", async (original) => ({
  ...(await original<typeof import("@t3tools/client-runtime/state/runtime")>()),
  executeAtomQuery: mock.query,
  runAtomCommand: mock.command,
}));
vi.mock("../rpc/atomRegistry", () => ({ appAtomRegistry: {} }));
vi.mock("../state/environments", () => ({ readEnvironment: mock.readEnvironment }));
vi.mock("../state/boats", () => ({
  boatsEnvironment: {
    logicalProjects: () => ({}),
    registerLogicalProject: mock.register,
    prepareLogicalProject: mock.prepare,
  },
}));

const manager = EnvironmentId.make("manager");
const boat = EnvironmentId.make("boat");
const source = {
  id: ProjectId.make("source"),
  environmentId: manager,
  title: "Example",
  workspaceRoot: "/repo/packages/web",
  repositoryIdentity: {
    canonicalKey: "github.com/example/app",
    rootPath: "/repo",
    locator: {
      source: "git-remote" as const,
      remoteName: "origin",
      remoteUrl: "https://github.com/example/app.git",
    },
  },
};
const logicalId = LogicalProjectId.make("source");
const prepared = {
  environmentId: boat,
  projectId: ProjectId.make("boat-checkout"),
  cwd: "/repo/packages/web",
};

it("requires preparation permission and additional import permission only for an unregistered local checkout", () => {
  const bound = catalogCheckoutPlan(manager, source, [
    { id: logicalId, checkouts: [{ environmentId: manager, projectId: source.id }] },
  ]);
  const needsImport = catalogCheckoutPlan(manager, source, []);
  expect(canCreateForCatalogCheckout(null, true, true)).toBe(false);
  expect(canCreateForCatalogCheckout(bound, false, true)).toBe(false);
  expect(canCreateForCatalogCheckout(bound, true, false)).toBe(true);
  expect(canCreateForCatalogCheckout(needsImport, true, false)).toBe(false);
  expect(canCreateForCatalogCheckout(needsImport, true, true)).toBe(true);
});

function setup(
  checkouts: readonly { environmentId: EnvironmentId; projectId: ProjectId }[] | null,
) {
  mock.query
    .mockReset()
    .mockResolvedValue(
      AsyncResult.success(checkouts === null ? [] : [{ id: logicalId, checkouts }]),
    );
  mock.readEnvironment
    .mockReset()
    .mockReturnValue({ serverConfig: { logicalProjectCatalog: true } });
  mock.command
    .mockReset()
    .mockImplementation(async (registry, command) =>
      AsyncResult.success(command === mock.register ? { id: logicalId } : prepared),
    );
}

it("uses the existing project registration when the user selects a Boat", async () => {
  setup([{ environmentId: manager, projectId: source.id }]);
  await expect(prepareCatalogCheckout(manager, source, "machine")).resolves.toEqual({
    environmentId: boat,
    projectId: prepared.projectId,
  });
  expect(mock.command.mock.calls.map((call) => call[1])).toEqual([mock.prepare]);
});

it("registers an existing managing-host checkout once without copying its files", async () => {
  setup(null);
  await expect(prepareCatalogCheckout(manager, source, "machine")).resolves.toEqual({
    environmentId: boat,
    projectId: prepared.projectId,
  });
  expect(mock.command.mock.calls.map((call) => call.slice(1, 3))).toEqual([
    [
      mock.register,
      {
        environmentId: manager,
        input: {
          sourceProjectId: source.id,
          title: source.title,
          remoteUrl: source.repositoryIdentity.locator.remoteUrl,
          relativePath: "packages/web",
        },
      },
    ],
    [mock.prepare, { environmentId: manager, input: { id: logicalId, machineId: "machine" } }],
  ]);
});

it("does not register an unassociated checkout from another server", async () => {
  setup(null);
  await expect(
    prepareCatalogCheckout(manager, { ...source, environmentId: boat }, "machine"),
  ).resolves.toBeNull();
  expect(mock.command).not.toHaveBeenCalled();
});
