import { RegistryContext, useAtomValue } from "@effect/atom-react";
import { scopeProjectRef } from "@t3tools/client-runtime/environment";
import { thrownErrorMessage } from "@t3tools/client-runtime/errors";
import type { EnvironmentProject } from "@t3tools/client-runtime/state/models";
import { executeAtomQuery, squashAtomCommandFailure } from "@t3tools/client-runtime/state/runtime";
import {
  ProjectId,
  AuthSettingsWriteScope,
  AuthProvidersManageScope,
  AuthTerminalOperateScope,
  environmentSupportsLocalSessions,
  type EnvironmentId,
  type LogicalProject,
} from "@t3tools/contracts";
import { cloneUrlRepositoryPath } from "@t3tools/shared/cloneUrl";
import { Link } from "@tanstack/react-router";
import { T, useGT } from "gt-react";
import { useContext, useEffect, useRef, useState } from "react";
import { create } from "zustand";

import { openCommandPalette } from "../commandPaletteBus";
import { useNewThreadHandler } from "../hooks/useHandleNewThread";
import { m } from "../i18n/messages";
import { boatServerIdAtom, boatsEnvironment } from "../state/boats";
import { useProjects, waitForProject } from "../state/entities";
import { useEnvironments, usePrimaryEnvironmentId } from "../state/environments";
import { useEnvironmentQuery } from "../state/query";
import { useEnvironmentScope } from "../state/session";
import { useAtomCommand } from "../state/use-atom-command";
import { useBoatsPage } from "./boats/api";
import { BoatSessionPickerDialog } from "./boats/BoatSessionPickerDialog";
import { ProjectCredentialBookmarksSettings } from "./settings/ProjectCredentialBookmarksSettings";
import { Button } from "./ui/button";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "./ui/collapsible";
import {
  Dialog,
  DialogDescription,
  DialogHeader,
  DialogPanel,
  DialogPopup,
  DialogTitle,
} from "./ui/dialog";
import { Input } from "./ui/input";
import { Label } from "./ui/label";

type DialogIntent =
  | { kind: "add" }
  | { kind: "select" }
  | { kind: "start"; project: LogicalProject; destination: "choice" | "boat" }
  | { kind: "manage"; project: LogicalProject };

type DialogRequest = { id: number; manager: EnvironmentId; intent: DialogIntent };
const useDialog = create<{ request: DialogRequest | null; sequence: number }>(() => ({
  request: null,
  sequence: 0,
}));

function openDialog(manager: EnvironmentId, intent: DialogIntent) {
  useDialog.setState(({ sequence }) => ({
    sequence: sequence + 1,
    request: { id: sequence + 1, manager, intent },
  }));
}

export function openLogicalProjectsDialog(manager: EnvironmentId) {
  openDialog(manager, { kind: "add" });
}

export function openLogicalProjectList(manager: EnvironmentId) {
  openDialog(manager, { kind: "select" });
}

export function openLogicalProjectStart(manager: EnvironmentId, project: LogicalProject) {
  openDialog(manager, { kind: "start", project, destination: "choice" });
}

export function useLogicalProjects(manager: EnvironmentId | null) {
  return useEnvironmentQuery(
    manager === null
      ? null
      : boatsEnvironment.logicalProjects({ environmentId: manager, input: {} }),
  );
}

export function unpreparedLogicalProjects(
  projects: readonly LogicalProject[],
  checkouts: readonly EnvironmentProject[],
) {
  return projects.filter(
    (project) =>
      !project.configuration.archived &&
      !project.checkouts.some((binding) =>
        checkouts.some(
          (checkout) =>
            checkout.archivedAt == null &&
            checkout.environmentId === binding.environmentId &&
            checkout.id === binding.projectId,
        ),
      ),
  );
}

export function useLogicalProjectManager(): EnvironmentId | null {
  const boatServer = useAtomValue(boatServerIdAtom);
  const primary = usePrimaryEnvironmentId();
  const { environments } = useEnvironments();
  for (const id of [boatServer, primary]) {
    const environment = environments.find((candidate) => candidate.environmentId === id);
    if (
      environment?.connection.phase === "connected" &&
      environment.serverConfig?.logicalProjectCatalog === true
    )
      return environment.environmentId;
  }
  return null;
}

export function useLogicalProjectDialogOpen() {
  return useDialog((state) => state.request !== null);
}

export function LogicalProjectsDialogHost() {
  const request = useDialog((state) => state.request);
  if (request === null) return null;
  return <LogicalProjectsDialog key={request.id} request={request} />;
}

export function useOpenAddProject() {
  const manager = useLogicalProjectManager();
  return () =>
    manager !== null
      ? openLogicalProjectsDialog(manager)
      : openCommandPalette({ open: "add-project" });
}

function LogicalProjectsDialog({ request }: { readonly request: DialogRequest }) {
  const { manager } = request;
  const gt = useGT();
  const registry = useContext(RegistryContext);
  const isCurrent = () => useDialog.getState().request?.id === request.id;
  const close = () =>
    useDialog.setState((state) => (state.request?.id === request.id ? { request: null } : state));
  const handleNewThread = useNewThreadHandler();
  const { environments } = useEnvironments();
  const managerConnected = environments.some(
    (environment) =>
      environment.environmentId === manager &&
      environment.connection.phase === "connected" &&
      environment.serverConfig?.logicalProjectCatalog === true,
  );
  const checkouts = useProjects();
  const hasCheckoutHost = environments.some(
    (environment) =>
      environment.connection.phase === "connected" &&
      environmentSupportsLocalSessions(environment.serverConfig),
  );
  const query = useLogicalProjects(manager);
  const refresh = query.refresh;
  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- revalidates the server catalog when this dialog opens or reconnects
  useEffect(() => {
    if (managerConnected) refresh();
  }, [managerConnected, refresh]);
  const register = useAtomCommand(boatsEnvironment.registerLogicalProject, {
    reportFailure: false,
  });
  const update = useAtomCommand(boatsEnvironment.updateLogicalProject, { reportFailure: false });
  const prepare = useAtomCommand(boatsEnvironment.prepareLogicalProject, { reportFailure: false });
  const registerAllowed = useAtomValue(
    boatsEnvironment.registerLogicalProject.permissionAtom(manager),
  );
  const updateAllowed = useAtomValue(boatsEnvironment.updateLogicalProject.permissionAtom(manager));
  const prepareAllowed = useAtomValue(
    boatsEnvironment.prepareLogicalProject.permissionAtom(manager),
  );
  const canRegister = managerConnected && registerAllowed;
  const canUpdate = managerConnected && updateAllowed;
  const canPrepare = managerConnected && prepareAllowed;
  const canWriteSettings = useEnvironmentScope(manager, AuthSettingsWriteScope);
  const canManageProviders = useEnvironmentScope(manager, AuthProvidersManageScope);
  const canRunTerminal = useEnvironmentScope(manager, AuthTerminalOperateScope);
  const canImportSettings = canWriteSettings && canManageProviders && canRunTerminal;
  const { page } = useBoatsPage(manager);
  const machines = page.kind === "ready" ? page.state.machines : [];
  const [intent, setIntent] = useState(request.intent);
  const boatAttempt = useRef(0);
  const [recentProjects, setRecentProjects] = useState<readonly LogicalProject[]>([]);
  const projects = [
    ...(query.data ?? []).map(
      (project) =>
        recentProjects.find(
          (recent) => recent.id === project.id && recent.revision > project.revision,
        ) ?? project,
    ),
    ...recentProjects.filter((project) => !query.data?.some((entry) => entry.id === project.id)),
  ];
  const selected =
    intent.kind === "start" || intent.kind === "manage"
      ? (projects.find(
          (project) =>
            project.id === intent.project.id && project.revision >= intent.project.revision,
        ) ?? intent.project)
      : null;
  const importable = checkouts.flatMap((checkout) => {
    if (
      checkout.environmentId !== manager ||
      checkout.repositoryIdentity?.rootPath === undefined ||
      projects.some((logical) =>
        logical.checkouts.some(
          (binding) => binding.environmentId === manager && binding.projectId === checkout.id,
        ),
      )
    )
      return [];
    const root = checkout.repositoryIdentity.rootPath.replaceAll("\\", "/").replace(/\/$/u, "");
    const cwd = checkout.workspaceRoot.replaceAll("\\", "/").replace(/\/$/u, "");
    if (cwd !== root && !cwd.startsWith(`${root}/`)) return [];
    return [
      {
        id: checkout.id,
        title: checkout.title,
        remoteUrl: checkout.repositoryIdentity.locator.remoteUrl,
        relativePath: cwd === root ? "" : cwd.slice(root.length + 1),
      },
    ];
  });
  const existingLocals =
    selected === null
      ? []
      : checkouts.filter((checkout) => {
          const environment = environments.find(
            (candidate) => candidate.environmentId === checkout.environmentId,
          );
          const root = checkout.repositoryIdentity?.rootPath
            ?.replaceAll("\\", "/")
            .replace(/\/$/u, "");
          const cwd = checkout.workspaceRoot.replaceAll("\\", "/").replace(/\/$/u, "");
          return (
            environment?.connection.phase === "connected" &&
            environmentSupportsLocalSessions(environment.serverConfig) &&
            checkout.environmentId === manager &&
            selected.checkouts.some(
              (binding) => binding.environmentId === manager && binding.projectId === checkout.id,
            ) &&
            !machines.some((machine) => machine.environmentId === checkout.environmentId) &&
            checkout.repositoryIdentity?.canonicalKey === selected.repository.canonicalKey &&
            root !== undefined &&
            cwd ===
              (selected.repository.relativePath === ""
                ? root
                : `${root}/${selected.repository.relativePath}`)
          );
        });
  const localCheckout = existingLocals.length === 1 ? existingLocals[0] : undefined;
  const [url, setUrl] = useState("");
  const [title, setTitle] = useState("");
  const [relativePath, setRelativePath] = useState("");
  const repositoryName = cloneUrlRepositoryPath(url.trim())?.split("/").at(-1) ?? "";
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [editTitle, setEditTitle] = useState("");

  function select(project: LogicalProject) {
    setIntent({ kind: "start", project, destination: "choice" });
    setError(null);
  }

  function remember(project: LogicalProject) {
    setRecentProjects((previous) => [
      ...previous.filter((entry) => entry.id !== project.id),
      project,
    ]);
  }

  async function run(operation: () => Promise<void>, propagateError = false) {
    if (busy) {
      if (propagateError) throw new Error(gt("Could not update the project."));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await operation();
    } catch (cause) {
      setError(thrownErrorMessage(cause, m) ?? gt("Could not update the project."));
      setBusy(false);
      if (propagateError) throw cause;
      return;
    }
    setBusy(false);
  }

  const registerProject = () =>
    run(async () => {
      const result = await register({
        environmentId: manager,
        input: {
          remoteUrl: url.trim(),
          title: title.trim() || repositoryName,
          relativePath: relativePath.trim(),
        },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
      if (!isCurrent()) return;
      remember(result.value);
      select(result.value);
      setUrl("");
      setTitle("");
      setRelativePath("");
      query.refresh();
    });

  const saveConfiguration = (project: LogicalProject, archived: boolean) =>
    run(async () => {
      const result = await update({
        environmentId: manager,
        input: {
          id: project.id,
          expectedRevision: project.revision,
          configuration: { ...project.configuration, title: editTitle.trim(), archived },
        },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
      if (!isCurrent()) return;
      remember(result.value);
      setIntent({ kind: "manage", project: result.value });
      query.refresh();
    });

  const importCheckout = (checkout: (typeof importable)[number]) =>
    run(async () => {
      const result = await register({
        environmentId: manager,
        input: {
          title: checkout.title,
          remoteUrl: checkout.remoteUrl,
          relativePath: checkout.relativePath,
          sourceProjectId: checkout.id,
        },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
      if (!isCurrent()) return;
      remember(result.value);
      select(result.value);
      query.refresh();
    });

  const openOnBoat = (
    project: LogicalProject,
    machine: { id: string; environmentId: EnvironmentId },
  ) => {
    const attempt = ++boatAttempt.current;
    return run(async () => {
      const result = await prepare({
        environmentId: manager,
        input: { id: project.id, machineId: machine.id },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
      if (result.value.environmentId !== machine.environmentId)
        throw new Error(gt("The selected machine changed. Try again."));
      const ref = scopeProjectRef(result.value.environmentId, result.value.projectId);
      query.refresh();
      await waitForProject(ref, 20_000);
      if (!isCurrent() || boatAttempt.current !== attempt) return;
      if ((await handleNewThread(ref)) === null) throw new Error(gt("Couldn’t start a new thread"));
      if (boatAttempt.current === attempt) close();
    }, true);
  };

  const openLocally = (project: LogicalProject) =>
    run(async () => {
      if (localCheckout === undefined) throw new Error(gt("No matching local checkout."));
      const result = await prepare({
        environmentId: manager,
        input: { id: project.id, localProjectId: localCheckout.id },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
      if (!isCurrent()) return;
      const ref = scopeProjectRef(result.value.environmentId, result.value.projectId);
      query.refresh();
      if ((await handleNewThread(ref)) === null) throw new Error(gt("Couldn’t start a new thread"));
      close();
    });

  async function verifyProjectBeforePaidAction(project: LogicalProject) {
    const fresh = await executeAtomQuery(
      registry,
      boatsEnvironment.logicalProjects({ environmentId: manager, input: {} }),
      { refresh: true, reportFailure: false },
    );
    if (fresh._tag === "Failure") throw squashAtomCommandFailure(fresh);
    if (
      !isCurrent() ||
      !registry.get(boatsEnvironment.prepareLogicalProject.permissionAtom(manager))
    )
      throw new Error(gt("Could not update the project."));
    const current = fresh.value.find((entry) => entry.id === project.id);
    if (current === undefined || current.configuration.archived)
      throw new Error(gt("This project is archived or no longer available."));
  }

  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next && !busy) close();
      }}
    >
      <DialogPopup className="max-w-lg" showCloseButton={!busy}>
        <DialogHeader>
          <DialogTitle>
            {intent.kind === "add" ? (
              <T>Add project</T>
            ) : intent.kind === "select" ? (
              <T>Saved projects</T>
            ) : intent.kind === "manage" ? (
              <T>Project settings</T>
            ) : (
              selected?.configuration.title
            )}
          </DialogTitle>
          <DialogDescription>
            {intent.kind === "add" ? (
              <T>Register a Git repository to work on.</T>
            ) : intent.kind === "select" ? (
              <T>Choose a project to continue working on.</T>
            ) : intent.kind === "manage" ? (
              selected?.configuration.title
            ) : (
              <T>Choose where to start your project.</T>
            )}
          </DialogDescription>
        </DialogHeader>
        <DialogPanel>
          {!managerConnected ? (
            <p role="status" className="text-sm text-muted-foreground">
              <T>Waiting for the project server to reconnect.</T>
            </p>
          ) : null}
          {intent.kind === "add" ? (
            <>
              <form
                className="flex flex-col gap-3"
                onSubmit={(event) => {
                  event.preventDefault();
                  void registerProject();
                }}
              >
                <div className="space-y-2">
                  <Label htmlFor="logical-project-url">
                    <T>Git URL</T>
                  </Label>
                  <Input
                    id="logical-project-url"
                    value={url}
                    onChange={(event) => setUrl(event.currentTarget.value)}
                    placeholder="https://github.com/owner/repository.git"
                    disabled={busy}
                  />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="logical-project-name">
                    <T>Project name</T>
                  </Label>
                  <Input
                    id="logical-project-name"
                    value={title}
                    placeholder={repositoryName || gt("Optional")}
                    onChange={(event) => setTitle(event.currentTarget.value)}
                    disabled={busy}
                  />
                </div>
                <Collapsible>
                  <CollapsibleTrigger render={<Button type="button" variant="ghost" size="sm" />}>
                    <T>Advanced options</T>
                  </CollapsibleTrigger>
                  <CollapsiblePanel>
                    <div className="space-y-2 py-2">
                      <Label htmlFor="logical-project-relative">
                        <T>Repository subdirectory (optional)</T>
                      </Label>
                      <Input
                        id="logical-project-relative"
                        value={relativePath}
                        onChange={(event) => setRelativePath(event.currentTarget.value)}
                        disabled={busy}
                      />
                    </div>
                  </CollapsiblePanel>
                </Collapsible>
                <Button type="submit" disabled={busy || !canRegister || !repositoryName}>
                  <T>Add project</T>
                </Button>
              </form>
              <div className="flex flex-col gap-2 border-t pt-3">
                {projects.length > 0 ? (
                  <Button
                    variant="outline"
                    disabled={busy}
                    onClick={() => setIntent({ kind: "select" })}
                  >
                    <T>Saved projects</T>
                  </Button>
                ) : null}
                {importable.length > 0 ? (
                  <Collapsible>
                    <CollapsibleTrigger render={<Button variant="ghost" size="sm" />}>
                      <T>Import existing local projects</T>
                    </CollapsibleTrigger>
                    <CollapsiblePanel>
                      <div className="flex flex-col gap-1">
                        {importable.map((checkout) => (
                          <Button
                            key={checkout.id}
                            variant="outline"
                            size="sm"
                            disabled={busy || !canRegister || !canImportSettings}
                            onClick={() => void importCheckout(checkout)}
                          >
                            {checkout.title}
                          </Button>
                        ))}
                      </div>
                    </CollapsiblePanel>
                  </Collapsible>
                ) : null}
                {hasCheckoutHost ? (
                  <Button
                    variant="ghost"
                    disabled={busy}
                    onClick={() => {
                      close();
                      openCommandPalette({ open: "add-project" });
                    }}
                  >
                    <T>Open a local folder or checkout</T>
                  </Button>
                ) : (
                  <Button
                    variant="ghost"
                    disabled={busy}
                    render={<Link to="/settings/connections" />}
                    onClick={close}
                  >
                    <T>Connect a computer</T>
                  </Button>
                )}
              </div>
            </>
          ) : intent.kind === "select" ? (
            <div className="flex flex-col gap-2">
              {projects.map((project) => (
                <Button
                  key={project.id}
                  variant="outline"
                  className="justify-between"
                  onClick={() => select(project)}
                >
                  <span className="truncate">{project.configuration.title}</span>
                  <span className="truncate text-xs text-muted-foreground">
                    {project.configuration.archived
                      ? gt("Archived")
                      : project.repository.canonicalKey}
                  </span>
                </Button>
              ))}
              <Button variant="ghost" onClick={() => setIntent({ kind: "add" })}>
                <T>Add project</T>
              </Button>
            </div>
          ) : selected !== null && intent.kind === "start" ? (
            <div className="flex flex-col gap-3">
              <p className="truncate text-sm text-muted-foreground">
                {selected.repository.canonicalKey}
              </p>
              {selected.configuration.archived ? (
                <p className="text-sm text-muted-foreground">
                  <T>Archived</T>
                </p>
              ) : (
                <>
                  <p className="text-sm text-muted-foreground">
                    <T>
                      Run your agents on a cloud computer. Choose an existing Boat or create one
                      next.
                    </T>
                  </p>
                  <Button
                    disabled={busy || !canPrepare}
                    onClick={() =>
                      setIntent({ kind: "start", project: selected, destination: "boat" })
                    }
                  >
                    <T>Start on Boat</T>
                  </Button>
                  {localCheckout !== undefined ? (
                    <Button
                      variant="outline"
                      disabled={busy || !canPrepare}
                      onClick={() => void openLocally(selected)}
                    >
                      <T>Start locally</T>
                    </Button>
                  ) : null}
                </>
              )}
              <div className="flex flex-col gap-2 border-t pt-3">
                <Button
                  variant="ghost"
                  disabled={busy}
                  onClick={() => {
                    setEditTitle(selected.configuration.title);
                    setIntent({ kind: "manage", project: selected });
                  }}
                >
                  <T>Project settings</T>
                </Button>
                <Button
                  variant="ghost"
                  disabled={busy}
                  onClick={() => setIntent({ kind: "select" })}
                >
                  <T>Saved projects</T>
                </Button>
              </div>
              {intent.destination === "boat" ? (
                <BoatSessionPickerDialog
                  manager={manager}
                  canCreateForProject={canPrepare}
                  beforePaidAction={() => verifyProjectBeforePaidAction(selected)}
                  onNavigateToSetup={close}
                  onClose={() => {
                    boatAttempt.current += 1;
                    setIntent({ kind: "start", project: selected, destination: "choice" });
                  }}
                  onSelect={async (machine) => {
                    await openOnBoat(selected, machine);
                  }}
                />
              ) : null}
            </div>
          ) : selected !== null ? (
            <div className="flex flex-col gap-3">
              <Label htmlFor="logical-project-title">
                <T>Project name</T>
              </Label>
              <Input
                id="logical-project-title"
                value={editTitle}
                onChange={(event) => setEditTitle(event.currentTarget.value)}
                disabled={busy}
              />
              <div className="flex gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy || !canUpdate || !editTitle.trim()}
                  onClick={() => void saveConfiguration(selected, selected.configuration.archived)}
                >
                  <T>Save</T>
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy || !canUpdate || !editTitle.trim()}
                  onClick={() => void saveConfiguration(selected, !selected.configuration.archived)}
                >
                  {selected.configuration.archived ? gt("Unarchive") : gt("Archive")}
                </Button>
              </div>
              <ProjectCredentialBookmarksSettings
                key={selected.id}
                environmentId={manager}
                projectId={ProjectId.make(selected.id)}
              />
              <Button variant="outline" disabled={busy} onClick={() => select(selected)}>
                <T>Back</T>
              </Button>
            </div>
          ) : null}
          {query.error ? (
            <p role="alert" className="text-xs text-destructive-foreground">
              {query.error}
            </p>
          ) : null}
          {error !== null ? (
            <p role="alert" className="text-xs text-destructive-foreground">
              {error}
            </p>
          ) : null}
        </DialogPanel>
      </DialogPopup>
    </Dialog>
  );
}
