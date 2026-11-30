import { scopeProjectRef } from "@t3tools/client-runtime/environment";
import type { EnvironmentProject } from "@t3tools/client-runtime/state/models";
import {
  executeAtomQuery,
  runAtomCommand,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import type {
  EnvironmentId,
  LogicalProject,
  LogicalProjectId,
  LogicalProjectRegisterInput,
  ScopedProjectRef,
} from "@t3tools/contracts";
import { msg } from "gt-react";
import { m } from "../i18n/messages";

import { appAtomRegistry } from "../rpc/atomRegistry";
import { boatsEnvironment } from "../state/boats";
import { readEnvironment } from "../state/environments";

export type CatalogCheckoutSource = Pick<
  EnvironmentProject,
  "environmentId" | "id" | "title" | "workspaceRoot" | "repositoryIdentity" | "archivedAt"
>;

export type CatalogCheckoutPlan =
  | { kind: "bound"; id: LogicalProjectId }
  | { kind: "import"; input: LogicalProjectRegisterInput }
  | { kind: "blocked"; reason: "archived" | "registered" }
  | { kind: "legacy" };

export function catalogCheckoutBlockedMessage(reason: "archived" | "registered") {
  return reason === "archived"
    ? m(msg("Unarchive this project before starting a Boat."))
    : m(msg("This repository is already registered. Select it from Projects."));
}

export function catalogCheckoutPlan(
  manager: EnvironmentId,
  source: CatalogCheckoutSource,
  projects: readonly Pick<LogicalProject, "id" | "checkouts" | "repository" | "configuration">[],
): CatalogCheckoutPlan {
  if (source.archivedAt != null) return { kind: "blocked", reason: "archived" };
  const project = projects.find((logical) =>
    logical.checkouts.some(
      (binding) =>
        binding.environmentId === source.environmentId && binding.projectId === source.id,
    ),
  );
  if (project)
    return project.configuration.archived
      ? { kind: "blocked", reason: "archived" }
      : { kind: "bound", id: project.id };
  const identity = source.repositoryIdentity;
  if (source.environmentId !== manager || !identity?.rootPath) return { kind: "legacy" };
  const root = identity.rootPath.replaceAll("\\", "/").replace(/\/$/u, "");
  const cwd = source.workspaceRoot.replaceAll("\\", "/").replace(/\/$/u, "");
  if (cwd !== root && !cwd.startsWith(`${root}/`)) return { kind: "legacy" };
  const relativePath = cwd === root ? "" : cwd.slice(root.length + 1);
  const registered = projects.find(
    (candidate) =>
      candidate.repository.canonicalKey === identity.canonicalKey &&
      candidate.repository.relativePath === relativePath,
  );
  if (registered?.configuration.archived) return { kind: "blocked", reason: "archived" };
  if (registered && registered.id !== String(source.id))
    return { kind: "blocked", reason: "registered" };
  return {
    kind: "import",
    input: {
      sourceProjectId: source.id,
      title: source.title,
      remoteUrl: identity.locator.remoteUrl,
      relativePath,
    },
  };
}

export function canCreateForCatalogCheckout(
  plan: CatalogCheckoutPlan | null,
  canPrepare: boolean,
  canImport: boolean,
): boolean {
  return (
    plan !== null && plan.kind !== "blocked" && canPrepare && (plan.kind !== "import" || canImport)
  );
}

export async function prepareCatalogCheckout(
  manager: EnvironmentId,
  source: CatalogCheckoutSource,
  machineId: string,
): Promise<ScopedProjectRef | null> {
  if (readEnvironment(manager)?.serverConfig?.logicalProjectCatalog !== true) return null;
  const catalog = await executeAtomQuery(
    appAtomRegistry,
    boatsEnvironment.logicalProjects({ environmentId: manager, input: {} }),
    { refresh: true, reportFailure: false },
  );
  if (catalog._tag === "Failure") throw squashAtomCommandFailure(catalog);
  const plan = catalogCheckoutPlan(manager, source, catalog.value);
  if (plan.kind === "legacy") return null;
  if (plan.kind === "blocked") throw new Error(catalogCheckoutBlockedMessage(plan.reason));
  let id: LogicalProjectId;
  if (plan.kind === "import") {
    const registered = await runAtomCommand(
      appAtomRegistry,
      boatsEnvironment.registerLogicalProject,
      {
        environmentId: manager,
        input: plan.input,
      },
      { reportFailure: false },
    );
    if (registered._tag === "Failure") throw squashAtomCommandFailure(registered);
    id = registered.value.id;
  } else id = plan.id;
  const prepared = await runAtomCommand(
    appAtomRegistry,
    boatsEnvironment.prepareLogicalProject,
    { environmentId: manager, input: { id, machineId } },
    { reportFailure: false },
  );
  if (prepared._tag === "Failure") throw squashAtomCommandFailure(prepared);
  return scopeProjectRef(prepared.value.environmentId, prepared.value.projectId);
}
