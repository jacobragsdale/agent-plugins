/* Sharing & visibility dialog for a package, bundle, or team space. */

import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  ErrorAlert,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  getAccessQueryKey,
  getSpaceAccessQueryKey,
  useAccess,
  useDirectory,
  useSetAccess,
  useSetSpaceAccess,
  useSpaceAccess,
} from "#api/client.ts";
import type { ShareView } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";

import { ShareFormContent } from "./share-dialog-form.tsx";
import type { ShareDraft } from "./share-dialog-form.tsx";

interface ShareDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly ns: string;
  readonly itemId?: string;
  readonly title: string;
}

const defaultAccountPlaceholder = String.raw`CONTOSO\alex.rivera`;

function draftFromView(view: ShareView | undefined): ShareDraft {
  if (view === undefined) {
    return { groups: [], teams: [], users: [], visibility: "inherit" };
  }
  return {
    groups: view.groups,
    teams: view.teams.map((team) => team.namespace),
    users: view.users.map((person) => person.account),
    visibility: view.visibility,
  };
}

function useShareMutations(ns: string, itemId: string | undefined) {
  const queryClient = useQueryClient();
  const saveSpace = useSetSpaceAccess();
  const saveItem = useSetAccess();

  const save = async (draft: ShareDraft): Promise<void> => {
    const body = {
      groups: [...draft.groups],
      teams: [...draft.teams],
      users: [...draft.users],
      visibility: draft.visibility,
    };
    if (itemId === undefined) {
      await saveSpace.mutateAsync({ data: body, ns });
      await queryClient.invalidateQueries({ queryKey: getSpaceAccessQueryKey(ns) });
      return;
    }
    await saveItem.mutateAsync({ data: body, id: itemId, ns });
    await queryClient.invalidateQueries({ queryKey: getAccessQueryKey(ns, itemId) });
  };

  return { isPending: saveSpace.isPending || saveItem.isPending, save };
}

function ShareDialog({ open, onOpenChange, ns, itemId, title }: ShareDialogProps): ReactElement {
  const spaceQuery = useSpaceAccess(ns, { query: { enabled: open && itemId === undefined } });
  const itemQuery = useAccess(ns, itemId ?? "", {
    query: { enabled: open && itemId !== undefined },
  });
  const directory = useDirectory(undefined, { query: { enabled: open } });
  const { isPending, save } = useShareMutations(ns, itemId);
  const [state, setState] = useState<{
    readonly edited: ShareDraft | null;
    readonly entryInput: string;
    readonly saveError: unknown;
  }>({ edited: null, entryInput: "", saveError: null });

  const active = itemId === undefined ? spaceQuery : itemQuery;
  const draft = state.edited ?? draftFromView(active.data?.data);

  const handleSave = async (): Promise<void> => {
    setState({ ...state, saveError: null });
    try {
      await save(draft);
      setState({ edited: null, entryInput: "", saveError: null });
      onOpenChange(false);
    } catch (error) {
      setState({ ...state, saveError: error });
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) {
          setState({ edited: null, entryInput: "", saveError: null });
        }
        onOpenChange(next);
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Share {title}</DialogTitle>
          <DialogDescription>
            Choose who can view and install this {itemId === undefined ? "space" : "item"}.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-3">
          {active.error !== null && <ErrorAlert error={active.error} />}
          {state.saveError !== null && <ErrorAlert error={state.saveError} />}
          <ShareFormContent
            draft={draft}
            itemId={itemId}
            placeholder={directory.data?.data.people[0]?.account ?? defaultAccountPlaceholder}
            entryInput={state.entryInput}
            onEntryInput={(entryInput) => {
              setState((prev) => ({ ...prev, entryInput }));
            }}
            onDraft={(edited) => {
              setState((prev) => ({ ...prev, edited }));
            }}
          />
        </div>
        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              onOpenChange(false);
            }}
          >
            Cancel
          </Button>
          <Button
            type="button"
            disabled={isPending}
            onClick={() => {
              runAsync(handleSave);
            }}
          >
            Save access
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export { ShareDialog };
export type { ShareDialogProps };
