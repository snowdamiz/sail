import { scopeProjectRef } from "@t3tools/client-runtime/environment";
import type { EnvironmentProject } from "@t3tools/client-runtime/state/models";
import {
  executeAtomQuery,
  runAtomCommand,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import type { EnvironmentId, ScopedProjectRef } from "@t3tools/contracts";

import { appAtomRegistry } from "../rpc/atomRegistry";
import { boatsEnvironment } from "../state/boats";
import { readEnvironment } from "../state/environments";

export async function prepareCatalogCheckout(
  manager: EnvironmentId,
  source: Pick<
    EnvironmentProject,
    "environmentId" | "id" | "title" | "workspaceRoot" | "repositoryIdentity"
  >,
  machineId: string,
): Promise<ScopedProjectRef | null> {
  if (readEnvironment(manager)?.serverConfig?.logicalProjectCatalog !== true) return null;
  const catalog = await executeAtomQuery(
    appAtomRegistry,
    boatsEnvironment.logicalProjects({ environmentId: manager, input: {} }),
    { refresh: true, reportFailure: false },
  );
  if (catalog._tag === "Failure") throw squashAtomCommandFailure(catalog);
  let project = catalog.value.find((logical) =>
    logical.checkouts.some(
      (binding) =>
        binding.environmentId === source.environmentId && binding.projectId === source.id,
    ),
  );
  if (!project) {
    const identity = source.repositoryIdentity;
    if (source.environmentId !== manager || !identity?.rootPath) return null;
    const root = identity.rootPath.replaceAll("\\", "/").replace(/\/$/u, "");
    const cwd = source.workspaceRoot.replaceAll("\\", "/").replace(/\/$/u, "");
    if (cwd !== root && !cwd.startsWith(`${root}/`)) return null;
    const registered = await runAtomCommand(
      appAtomRegistry,
      boatsEnvironment.registerLogicalProject,
      {
        environmentId: manager,
        input: {
          sourceProjectId: source.id,
          title: source.title,
          remoteUrl: identity.locator.remoteUrl,
          relativePath: cwd === root ? "" : cwd.slice(root.length + 1),
        },
      },
      { reportFailure: false },
    );
    if (registered._tag === "Failure") throw squashAtomCommandFailure(registered);
    project = registered.value;
  }
  const prepared = await runAtomCommand(
    appAtomRegistry,
    boatsEnvironment.prepareLogicalProject,
    { environmentId: manager, input: { id: project.id, machineId } },
    { reportFailure: false },
  );
  if (prepared._tag === "Failure") throw squashAtomCommandFailure(prepared);
  return scopeProjectRef(prepared.value.environmentId, prepared.value.projectId);
}
