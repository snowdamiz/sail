import { scopedThreadKey, scopeThreadRef } from "@t3tools/client-runtime/environment";
import type { EnvironmentId, ScopedProjectRef } from "@t3tools/contracts";
import {
  useComposerDraftStore,
  type DraftId,
  type DraftSessionState,
} from "../../composerDraftStore";
import { seedDraftModelSelection } from "../../lib/seedDraftModelSelection";
import { appAtomRegistry } from "../../rpc/atomRegistry";
import { draftFanoutSelectionsAtom, draftSendState } from "./chatViewSend";

export function carryFanoutSelections(
  draft: Pick<DraftSessionState, "environmentId" | "threadId">,
  environmentId: EnvironmentId,
) {
  if (draft.environmentId === environmentId) return;
  const selectionsOn = (id: EnvironmentId) =>
    draftFanoutSelectionsAtom(scopedThreadKey(scopeThreadRef(id, draft.threadId)));
  appAtomRegistry.set(
    selectionsOn(environmentId),
    appAtomRegistry.get(selectionsOn(draft.environmentId)),
  );
}

export function selectDraftCheckout(
  draftId: DraftId,
  expected: ScopedProjectRef,
  destination: ScopedProjectRef,
): boolean {
  const store = useComposerDraftStore.getState();
  const draft = store.getDraftSession(draftId);
  if (
    !draft ||
    draft.promotedTo ||
    draft.environmentId !== expected.environmentId ||
    draft.projectId !== expected.projectId ||
    draftSendState(scopedThreadKey(scopeThreadRef(draft.environmentId, draft.threadId)))
      .sendInFlight.current
  )
    return false;
  carryFanoutSelections(draft, destination.environmentId);
  store.setDraftThreadContext(draftId, {
    projectRef: destination,
    branch: draft.branch,
    environmentSelection: "manual",
    loadBalancedEnvironmentId: null,
  });
  if (
    destination.environmentId !== expected.environmentId ||
    destination.projectId !== expected.projectId
  )
    seedDraftModelSelection(draftId, destination);
  return true;
}
