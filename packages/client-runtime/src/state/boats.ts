import { type BoatDaemonStatus, type BoatEvent, WS_METHODS } from "@t3tools/contracts";
import * as Stream from "effect/Stream";
import type { Atom } from "effect/reactivity";

import type { EnvironmentRegistry } from "../connection/registry.ts";
import {
  createEnvironmentRpcCommand,
  createEnvironmentRpcQueryAtomFamily,
  createEnvironmentRpcSubscriptionAtomFamily,
} from "./runtime.ts";

/** One server's Boats as its `subscribeBoats` stream last told them. `state` is the daemon's UiState JSON. */
export interface BoatsView {
  readonly status: BoatDaemonStatus | null;
  readonly state: unknown;
}

const EMPTY_BOATS_VIEW: BoatsView = { status: null, state: null };

export const foldBoatEvents = <E, R>(
  events: Stream.Stream<BoatEvent, E, R>,
): Stream.Stream<BoatsView, E, R> =>
  events.pipe(
    Stream.scan(
      () => EMPTY_BOATS_VIEW,
      (view, event) =>
        event._tag === "status"
          ? {
              status: event.status,
              state: event.status.phase === "ready" ? view.state : null,
            }
          : { ...view, state: event.state },
    ),
  );

export function createBoatsEnvironmentAtoms<R, E>(
  runtime: Atom.AtomRuntime<EnvironmentRegistry | R, E>,
) {
  return {
    view: createEnvironmentRpcSubscriptionAtomFamily(runtime, {
      label: "environment-data:boats:view",
      tag: WS_METHODS.subscribeBoats,
      idleTtlMs: 0,
      transform: foldBoatEvents,
    }),
    invoke: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:boats:invoke",
      tag: WS_METHODS.boatsInvoke,
    }),
    logicalProjects: createEnvironmentRpcQueryAtomFamily(runtime, {
      label: "environment-data:logical-projects:list",
      tag: WS_METHODS.logicalProjectsList,
    }),
    registerLogicalProject: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:logical-projects:register",
      tag: WS_METHODS.logicalProjectsRegister,
    }),
    updateLogicalProject: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:logical-projects:update",
      tag: WS_METHODS.logicalProjectsUpdate,
    }),
    prepareLogicalProject: createEnvironmentRpcCommand(runtime, {
      label: "environment-data:logical-projects:prepare",
      tag: WS_METHODS.logicalProjectsPrepare,
    }),
  };
}
