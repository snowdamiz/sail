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
const registeredProject = {
  id: logicalId,
  repository: {
    canonicalKey: source.repositoryIdentity.canonicalKey,
    remoteUrl: source.repositoryIdentity.locator.remoteUrl,
    relativePath: "packages/web",
  },
  configuration: { title: source.title, icon: null, pinned: false, archived: false, scripts: [] },
  checkouts: [{ environmentId: manager, projectId: source.id }],
};
const prepared = {
  environmentId: boat,
  projectId: ProjectId.make("boat-checkout"),
  cwd: "/repo/packages/web",
};

it("requires preparation permission and additional import permission only for an unregistered local checkout", () => {
  const bound = catalogCheckoutPlan(manager, source, [registeredProject]);
  const needsImport = catalogCheckoutPlan(manager, source, []);
  expect(catalogCheckoutPlan(manager, source, [{ ...registeredProject, checkouts: [] }]).kind).toBe(
    "import",
  );
  expect(canCreateForCatalogCheckout(null, true, true)).toBe(false);
  expect(canCreateForCatalogCheckout(bound, false, true)).toBe(false);
  expect(canCreateForCatalogCheckout(bound, true, false)).toBe(true);
  expect(canCreateForCatalogCheckout(needsImport, true, false)).toBe(false);
  expect(canCreateForCatalogCheckout(needsImport, true, true)).toBe(true);
});

it("blocks paid creation for an archived project and a repository already registered under another identity", async () => {
  const archived = {
    ...registeredProject,
    configuration: { ...registeredProject.configuration, archived: true },
  };
  const duplicate = { ...registeredProject, id: LogicalProjectId.make("other"), checkouts: [] };
  for (const [project, reason] of [
    [archived, "archived"],
    [duplicate, "registered"],
  ] as const) {
    const plan = catalogCheckoutPlan(manager, source, [project]);
    expect(plan).toEqual({ kind: "blocked", reason });
    expect(canCreateForCatalogCheckout(plan, true, true)).toBe(false);
    setup(null);
    mock.query.mockResolvedValue(AsyncResult.success([project]));
    await expect(prepareCatalogCheckout(manager, source, "machine")).rejects.toThrow();
    expect(mock.command).not.toHaveBeenCalled();
  }
});

function setup(
  checkouts: readonly { environmentId: EnvironmentId; projectId: ProjectId }[] | null,
) {
  mock.query
    .mockReset()
    .mockResolvedValue(
      AsyncResult.success(checkouts === null ? [] : [{ ...registeredProject, checkouts }]),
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
