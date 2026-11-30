import { useAtomSet, useAtomValue } from "@effect/atom-react";
import type { EnvironmentId } from "@t3tools/contracts";
import { Link } from "@tanstack/react-router";
import { T, useGT } from "gt-react";
import { useRef, useState } from "react";

import {
  boatCommandsAllowedAtom,
  boatServerIdAtom,
  boatServerSelectionAtom,
} from "../../state/boats";
import { clientHostEnvironmentAtom } from "../../state/clientHostEnvironment";
import { useEnvironments } from "../../state/environments";
import { Button } from "../ui/button";
import {
  Dialog,
  DialogDescription,
  DialogHeader,
  DialogPanel,
  DialogPopup,
  DialogTitle,
} from "../ui/dialog";
import { invokeBoat, useBoatsPage, useFollowBoatLink } from "./api";
import { MachineSizePicker } from "./components/MachineSizePicker";
import { useIsMountedRef } from "./components/common";
import { suggestName } from "./machine";
import { errorText } from "./reply";
import type { MachineView, UiState } from "./types";

export function useSessionBoatManager(enabled: boolean): EnvironmentId | null {
  const manager = useAtomValue(boatServerIdAtom);
  const allowed = useAtomValue(boatCommandsAllowedAtom(enabled ? manager : null));
  return enabled && allowed.has("create_machine") ? manager : null;
}

type Request =
  | { kind: "select" }
  | { kind: "existing"; id: string; name: string }
  | { kind: "preparing"; id: string; name: string }
  | { kind: "creating"; name: string }
  | { kind: "created"; name: string }
  | { kind: "failed"; name: string; message: string };

export function BoatSessionPickerDialog({
  manager,
  canCreateForProject,
  creationBlockReason,
  beforePaidAction,
  onClose,
  onNavigateToSetup,
  onSelect,
}: {
  readonly manager: EnvironmentId;
  readonly canCreateForProject: boolean;
  readonly creationBlockReason?: string | undefined;
  readonly beforePaidAction?: (() => Promise<void>) | undefined;
  readonly onClose: () => void;
  readonly onNavigateToSetup?: (() => void) | undefined;
  readonly onSelect: (
    machine: MachineView & { environmentId: EnvironmentId },
  ) => void | Promise<void>;
}) {
  const { page } = useBoatsPage(manager);
  const selectServer = useAtomSet(boatServerSelectionAtom);
  const [request, setRequest] = useState<Request>({ kind: "select" });
  const busy =
    (request.kind === "creating" || request.kind === "preparing") && page.kind === "ready";
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogPopup className="max-w-xl" showCloseButton={!busy}>
        <DialogHeader>
          <DialogTitle>
            <T>Run on Boat</T>
          </DialogTitle>
          <DialogDescription>
            <T>Choose an existing Boat or create a new one.</T>
          </DialogDescription>
        </DialogHeader>
        <DialogPanel>
          {page.kind === "ready" ? (
            <ReadyPicker
              manager={manager}
              canCreateForProject={canCreateForProject}
              creationBlockReason={creationBlockReason}
              beforePaidAction={beforePaidAction}
              state={page.state}
              request={request}
              setRequest={setRequest}
              onSelect={onSelect}
            />
          ) : page.kind === "starting" ? (
            <p role="status" className="text-sm text-muted-foreground">
              <T>Starting Sail Boats</T>
            </p>
          ) : (
            <div className="space-y-3">
              <p className="text-sm text-muted-foreground">
                {page.kind === "offline" ? page.message : <T>Connect your Boat account first.</T>}
              </p>
              <Button
                render={<Link to="/boats" />}
                onClick={() => {
                  selectServer(manager);
                  (onNavigateToSetup ?? onClose)();
                }}
              >
                <T>Open Boats</T>
              </Button>
            </div>
          )}
        </DialogPanel>
      </DialogPopup>
    </Dialog>
  );
}

function ReadyPicker({
  manager,
  canCreateForProject,
  creationBlockReason,
  beforePaidAction,
  state,
  request,
  setRequest,
  onSelect,
}: {
  readonly manager: EnvironmentId;
  readonly canCreateForProject: boolean;
  readonly creationBlockReason?: string | undefined;
  readonly beforePaidAction?: (() => Promise<void>) | undefined;
  readonly state: UiState;
  readonly request: Request;
  readonly setRequest: (request: Request) => void;
  readonly onSelect: (
    machine: MachineView & { environmentId: EnvironmentId },
  ) => void | Promise<void>;
}) {
  const gt = useGT();
  const allowed = useAtomValue(boatCommandsAllowedAtom(manager));
  const onHost = useAtomValue(clientHostEnvironmentAtom(manager));
  const follow = useFollowBoatLink(onHost);
  const { environments } = useEnvironments();
  const mounted = useIsMountedRef();
  const inFlight = useRef(false);
  const [size, setSize] = useState(
    () => state.sizes.find((choice) => choice.id === "default")?.id ?? state.sizes[0]?.id ?? "",
  );
  const [connectionError, setConnectionError] = useState<string | null>(null);
  const [machineAction, setMachineAction] = useState<"connect" | "wake" | null>(null);
  const selectedSize = state.sizes.find((choice) => choice.id === size);
  const current =
    request.kind === "select"
      ? undefined
      : state.machines.find((machine) =>
          request.kind === "existing" || request.kind === "preparing"
            ? machine.id === request.id
            : machine.name === request.name,
        );
  const available = state.machines.filter(
    (machine) =>
      machine.state === "idle" || machine.state === "working" || machine.state === "asleep",
  );
  const connected = (
    machine: MachineView,
  ): machine is MachineView & { environmentId: EnvironmentId } =>
    machine.environmentId !== null &&
    environments.some(
      (environment) =>
        environment.environmentId === machine.environmentId &&
        environment.connection.phase === "connected",
    );
  const existing =
    available.find((machine) => machine.state === "idle" && connected(machine)) ??
    available.find((machine) => machine.state === "working" && connected(machine)) ??
    available.find((machine) => machine.state === "idle" || machine.state === "working") ??
    available[0];

  const launch = async () => {
    if (!selectedSize || !canCreateForProject || !allowed.has("create_machine") || inFlight.current)
      return;
    inFlight.current = true;
    const name = suggestName(state.machines.map((machine) => machine.name));
    setRequest({ kind: "creating", name });
    try {
      await beforePaidAction?.();
      if (!mounted.current) {
        setRequest({ kind: "select" });
        return;
      }
      const reply = await invokeBoat(manager, "create_machine", { name, size, projects: [] });
      setRequest({ kind: "created", name });
      if (mounted.current) follow(reply.openUrl);
    } catch (cause) {
      setRequest({ kind: "failed", name, message: errorText(cause) });
    }
    inFlight.current = false;
  };

  const machineCommand = async (machine: MachineView, command: "pair_machine" | "wake_machine") => {
    if (
      inFlight.current ||
      !allowed.has(command) ||
      (command === "wake_machine" && !canCreateForProject)
    )
      return;
    inFlight.current = true;
    setMachineAction(command === "pair_machine" ? "connect" : "wake");
    setConnectionError(null);
    try {
      if (command === "wake_machine") await beforePaidAction?.();
      if (!mounted.current) return;
      const reply = await invokeBoat(manager, command, { id: machine.id });
      if (mounted.current) follow(reply.openUrl, machine.environmentId ?? undefined);
    } catch (cause) {
      if (mounted.current) setConnectionError(errorText(cause));
    }
    inFlight.current = false;
    if (mounted.current) setMachineAction(null);
  };

  const selectMachine = async (machine: MachineView & { environmentId: EnvironmentId }) => {
    if (inFlight.current) return;
    inFlight.current = true;
    setRequest({ kind: "preparing", id: machine.id, name: machine.name });
    setConnectionError(null);
    try {
      await onSelect(machine);
    } catch (cause) {
      if (mounted.current) setConnectionError(errorText(cause));
    }
    inFlight.current = false;
    setRequest({ kind: "existing", id: machine.id, name: machine.name });
  };

  if (request.kind !== "select" && (request.kind !== "failed" || current !== undefined)) {
    const ready =
      (request.kind === "created" || request.kind === "existing") &&
      current !== undefined &&
      (current.state === "idle" || current.state === "working");
    return (
      <div className="space-y-4">
        <div role="status" className="rounded-lg border p-3">
          <p className="font-medium">{request.name}</p>
          <p className="mt-1 text-sm text-muted-foreground">
            {request.kind === "preparing"
              ? gt("Preparing project…")
              : current?.detail ||
                (request.kind === "creating"
                  ? gt("Creating Boat…")
                  : request.kind === "existing"
                    ? gt("Boat")
                    : gt("Boat created"))}
          </p>
        </div>
        {request.kind === "failed" ? (
          <p role="alert" className="text-sm text-destructive-foreground">
            {request.message}
          </p>
        ) : null}
        {ready && current ? (
          connected(current) ? (
            <Button
              className="w-full"
              disabled={machineAction !== null}
              onClick={() => void selectMachine(current)}
            >
              <T>Use this Boat</T>
            </Button>
          ) : (
            <Button
              className="w-full"
              disabled={machineAction !== null || !allowed.has("pair_machine")}
              onClick={() => void machineCommand(current, "pair_machine")}
            >
              <T>Connect Boat</T>
            </Button>
          )
        ) : null}
        {current?.state === "asleep" &&
        (request.kind === "created" || request.kind === "existing") ? (
          <Button
            className="w-full"
            disabled={
              machineAction !== null || !canCreateForProject || !allowed.has("wake_machine")
            }
            onClick={() => void machineCommand(current, "wake_machine")}
          >
            <T>Wake Boat</T>
          </Button>
        ) : null}
        {connectionError ? (
          <p role="alert" className="text-sm text-destructive-foreground">
            {connectionError}
          </p>
        ) : null}
        {request.kind !== "creating" && request.kind !== "preparing" && machineAction === null ? (
          <Button
            variant="outline"
            className="w-full"
            onClick={() => {
              setConnectionError(null);
              setRequest({ kind: "select" });
            }}
          >
            <T>Back</T>
          </Button>
        ) : null}
      </div>
    );
  }
  return (
    <div className="space-y-4">
      {existing ? (
        <div className="space-y-2">
          <p className="text-sm font-medium">
            <T>Existing Boats</T>
          </p>
          {[existing, ...available.filter((machine) => machine !== existing)].map((machine) => (
            <div key={machine.id} className="flex items-center justify-between gap-2">
              <div className="min-w-0">
                <p className="truncate text-sm font-medium">{machine.name}</p>
                <p className="truncate text-xs text-muted-foreground">
                  {machine.size} · {machine.detail}
                </p>
              </div>
              <Button
                size="sm"
                variant={machine === existing ? "default" : "outline"}
                onClick={() => {
                  if (
                    (machine.state === "idle" || machine.state === "working") &&
                    connected(machine)
                  )
                    void selectMachine(machine);
                  else setRequest({ kind: "existing", id: machine.id, name: machine.name });
                }}
              >
                {gt("Use {name}", { name: machine.name })}
              </Button>
            </div>
          ))}
        </div>
      ) : null}
      {existing ? (
        <p className="border-t pt-4 text-sm font-medium">
          <T>New Boat</T>
        </p>
      ) : null}
      <MachineSizePicker
        sizes={state.sizes}
        value={size}
        onChange={setSize}
        ariaLabel={gt("Size")}
      />
      <Button
        className="w-full"
        variant={existing ? "outline" : "default"}
        disabled={!selectedSize || !canCreateForProject || !allowed.has("create_machine")}
        onClick={() => void launch()}
      >
        <T>Create new Boat</T>
      </Button>
      {!canCreateForProject ? (
        <p role="status" className="text-xs text-muted-foreground">
          {creationBlockReason ?? <T>Project setup permission is required to start a Boat.</T>}
        </p>
      ) : null}
      {request.kind === "failed" ? (
        <p role="alert" className="text-sm text-destructive-foreground">
          {request.message}
        </p>
      ) : null}
      <p className="text-xs text-muted-foreground">
        <T>Billed only while awake · sleeps 3 min after agents finish · resize anytime</T>
      </p>
    </div>
  );
}
