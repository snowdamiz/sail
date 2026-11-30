import { useAtomValue } from "@effect/atom-react";
import { scopeProjectRef } from "@t3tools/client-runtime/environment";
import { thrownErrorMessage } from "@t3tools/client-runtime/errors";
import { squashAtomCommandFailure } from "@t3tools/client-runtime/state/runtime";
import {
  ProjectId,
  AuthSettingsWriteScope,
  AuthProvidersManageScope,
  AuthTerminalOperateScope,
  environmentSupportsLocalSessions,
  type EnvironmentId,
  type LogicalProject,
  type LogicalProjectId,
} from "@t3tools/contracts";
import { T, useGT } from "gt-react";
import { useState } from "react";
import { create } from "zustand";

import { openCommandPalette } from "../commandPaletteBus";
import { useNewThreadHandler } from "../hooks/useHandleNewThread";
import { m } from "../i18n/messages";
import { boatCommandsAllowedAtom, boatServerIdAtom, boatsEnvironment } from "../state/boats";
import { useProjects, waitForProject } from "../state/entities";
import { useEnvironments, usePrimaryEnvironmentId } from "../state/environments";
import { useEnvironmentQuery } from "../state/query";
import { useEnvironmentScope } from "../state/session";
import { useAtomCommand } from "../state/use-atom-command";
import { useBoatsPage } from "./boats/api";
import { BoatSessionPickerDialog } from "./boats/BoatSessionPickerDialog";
import { ProjectCredentialBookmarksSettings } from "./settings/ProjectCredentialBookmarksSettings";
import { Button } from "./ui/button";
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

const useDialog = create<{ open: boolean }>(() => ({ open: false }));

export function openLogicalProjectsDialog() {
  useDialog.setState({ open: true });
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

export function LogicalProjectsDialogHost() {
  const open = useDialog((state) => state.open);
  const manager = useLogicalProjectManager();
  if (!open || manager === null) return null;
  return <LogicalProjectsDialog key={manager} manager={manager} />;
}

function LogicalProjectsDialog({ manager }: { readonly manager: EnvironmentId }) {
  const gt = useGT();
  const close = () => useDialog.setState({ open: false });
  const handleNewThread = useNewThreadHandler();
  const { environments } = useEnvironments();
  const checkouts = useProjects();
  const query = useEnvironmentQuery(
    boatsEnvironment.logicalProjects({ environmentId: manager, input: {} }),
  );
  const register = useAtomCommand(boatsEnvironment.registerLogicalProject, {
    reportFailure: false,
  });
  const update = useAtomCommand(boatsEnvironment.updateLogicalProject, { reportFailure: false });
  const prepare = useAtomCommand(boatsEnvironment.prepareLogicalProject, { reportFailure: false });
  const canRegister = useAtomValue(boatsEnvironment.registerLogicalProject.permissionAtom(manager));
  const canUpdate = useAtomValue(boatsEnvironment.updateLogicalProject.permissionAtom(manager));
  const canPrepare = useAtomValue(boatsEnvironment.prepareLogicalProject.permissionAtom(manager));
  const canWriteSettings = useEnvironmentScope(manager, AuthSettingsWriteScope);
  const canManageProviders = useEnvironmentScope(manager, AuthProvidersManageScope);
  const canRunTerminal = useEnvironmentScope(manager, AuthTerminalOperateScope);
  const canImportSettings = canWriteSettings && canManageProviders && canRunTerminal;
  const { page } = useBoatsPage(manager);
  const canCreateBoat = useAtomValue(boatCommandsAllowedAtom(manager)).has("create_machine");
  const [boatPickerOpen, setBoatPickerOpen] = useState(false);
  const machines = page.kind === "ready" ? page.state.machines : [];
  const eligible = machines.filter(
    (machine) =>
      machine.environmentId !== null &&
      ["idle", "working", "asleep", "sleeping"].includes(machine.state) &&
      environments.some((e) => e.environmentId === machine.environmentId),
  );
  const preferredBoat =
    eligible.find(({ state }) => state === "idle") ??
    eligible.find(({ state }) => state === "working") ??
    eligible[0];

  const [selectedId, setSelectedId] = useState<LogicalProjectId | null>(null);
  const selected = query.data?.find((project) => project.id === selectedId) ?? null;
  const importable = checkouts.flatMap((checkout) => {
    if (
      checkout.environmentId !== manager ||
      checkout.repositoryIdentity?.rootPath === undefined ||
      query.data?.some((logical) =>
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
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [editTitle, setEditTitle] = useState("");

  function select(project: LogicalProject) {
    setSelectedId(project.id);
    setEditTitle(project.configuration.title);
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
        input: { remoteUrl: url.trim(), title: title.trim(), relativePath: relativePath.trim() },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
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
      select(result.value);
      query.refresh();
    });

  const openOnBoat = (project: LogicalProject, machineId: string, propagateError = false) =>
    run(async () => {
      const result = await prepare({
        environmentId: manager,
        input: { id: project.id, machineId },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
      const ref = scopeProjectRef(result.value.environmentId, result.value.projectId);
      await waitForProject(ref, 20_000);
      await handleNewThread(ref);
      close();
    }, propagateError);

  const openLocally = (project: LogicalProject) =>
    run(async () => {
      if (localCheckout === undefined) throw new Error(gt("No matching local checkout."));
      const result = await prepare({
        environmentId: manager,
        input: { id: project.id, localProjectId: localCheckout.id },
      });
      if (result._tag === "Failure") throw squashAtomCommandFailure(result);
      const ref = scopeProjectRef(result.value.environmentId, result.value.projectId);
      close();
      await handleNewThread(ref);
    });

  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next && !busy) close();
      }}
    >
      <DialogPopup className="max-w-lg">
        <DialogHeader>
          <DialogTitle>
            <T>Projects</T>
          </DialogTitle>
          <DialogDescription>
            <T>Register a repository once and prepare its checkout when you need it.</T>
          </DialogDescription>
        </DialogHeader>
        <DialogPanel>
          <div className="flex flex-col gap-1">
            {query.data?.map((project) => (
              <Button
                key={project.id}
                variant={selectedId === project.id ? "secondary" : "ghost"}
                className="justify-between"
                disabled={busy}
                onClick={() => select(project)}
              >
                <span className="truncate">{project.configuration.title}</span>
                <span className="text-xs text-muted-foreground">
                  {project.configuration.archived
                    ? gt("Archived")
                    : project.repository.canonicalKey}
                </span>
              </Button>
            ))}
            {query.error ? (
              <p role="alert" className="text-xs text-destructive-foreground">
                {query.error}
              </p>
            ) : null}
          </div>
          {importable.length > 0 ? (
            <div className="flex flex-col gap-1 border-t pt-3">
              <p className="text-xs text-muted-foreground">
                <T>Import existing local projects</T>
              </p>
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
          ) : null}
          {selected !== null ? (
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
                <Button
                  size="sm"
                  disabled={
                    busy ||
                    !canPrepare ||
                    selected.configuration.archived ||
                    (preferredBoat === undefined && !canCreateBoat)
                  }
                  onClick={() => setBoatPickerOpen(true)}
                >
                  <T>Run on Boat</T>
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={
                    busy ||
                    !canPrepare ||
                    selected.configuration.archived ||
                    localCheckout === undefined
                  }
                  onClick={() => void openLocally(selected)}
                >
                  <T>Run locally</T>
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={
                    busy ||
                    !canPrepare ||
                    selected.configuration.archived ||
                    (localCheckout === undefined && preferredBoat === undefined && !canCreateBoat)
                  }
                  onClick={() => {
                    if (localCheckout !== undefined) void openLocally(selected);
                    else if (preferredBoat !== undefined)
                      void openOnBoat(selected, preferredBoat.id);
                    else setBoatPickerOpen(true);
                  }}
                >
                  <T>Auto</T>
                </Button>
              </div>
              {preferredBoat === undefined && !canCreateBoat ? (
                <p className="text-xs text-muted-foreground">
                  <T>Connect a Boat to start a thread.</T>
                </p>
              ) : null}
              {boatPickerOpen ? (
                <BoatSessionPickerDialog
                  manager={manager}
                  canCreateForProject={canPrepare}
                  onClose={() => setBoatPickerOpen(false)}
                  onSelect={async (machine) => {
                    await openOnBoat(selected, machine.id, true);
                    setBoatPickerOpen(false);
                  }}
                />
              ) : null}
              <ProjectCredentialBookmarksSettings
                key={selected.id}
                environmentId={manager}
                projectId={ProjectId.make(selected.id)}
              />
            </div>
          ) : null}
          <form
            className="flex flex-col gap-2 border-t pt-4"
            onSubmit={(event) => {
              event.preventDefault();
              void registerProject();
            }}
          >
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
            <Label htmlFor="logical-project-name">
              <T>Project name</T>
            </Label>
            <Input
              id="logical-project-name"
              value={title}
              onChange={(event) => setTitle(event.currentTarget.value)}
              disabled={busy}
            />
            <Label htmlFor="logical-project-relative">
              <T>Repository subdirectory (optional)</T>
            </Label>
            <Input
              id="logical-project-relative"
              value={relativePath}
              onChange={(event) => setRelativePath(event.currentTarget.value)}
              disabled={busy}
            />
            <Button type="submit" disabled={busy || !canRegister || !url.trim() || !title.trim()}>
              <T>Add project</T>
            </Button>
            <Button
              type="button"
              variant="outline"
              disabled={busy}
              onClick={() => {
                close();
                openCommandPalette({ open: "add-project" });
              }}
            >
              <T>Open a local folder or checkout</T>
            </Button>
          </form>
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
