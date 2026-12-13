/* Create or edit a bundle (/bundles/new and /b/$ns/$id/edit) with member selection and team-item grant toggle. */

import { Button, ErrorAlert, Page, UnsavedChangesGuard } from "@basis/ui";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { useBundle, useCatalog, useMe, useSaveBundle } from "#api/client.ts";
import type { BundleView } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import { slugify } from "#domain/format.ts";

import { BundleDetailsCard, MemberPickerCard } from "./bundle-edit-cards.tsx";
import type { BundleDraft } from "./bundle-edit-cards.tsx";

const maxMembers = 50;

function draftFromBundle(existing: BundleView | undefined): BundleDraft {
  return {
    bundleId: existing?.bundleId ?? "",
    description: existing?.description ?? "",
    grantTeamItems: existing?.grantTeamItems ?? false,
    members: existing?.members ?? [],
    name: existing?.name ?? "",
    space: existing?.namespace ?? "",
  };
}

function toggleMemberId(members: readonly string[], id: string): readonly string[] {
  if (members.includes(id)) {
    return members.filter((entry) => entry !== id);
  }
  return members.length < maxMembers ? [...members, id] : members;
}

function resolveBundleTarget(
  existingNs: string,
  existingId: string,
  draft: BundleDraft,
  namespaces: readonly string[],
) {
  const isEdit = existingNs !== "" && existingId !== "";
  return {
    activeId: isEdit ? existingId : draft.bundleId || slugify(draft.name),
    activeSpace: isEdit ? existingNs : draft.space || (namespaces[0] ?? ""),
    existingId,
    existingNs,
    isEdit,
  };
}

function useBundleEditState() {
  const params = useParams({ strict: false });
  const existingNs = typeof params.ns === "string" ? params.ns : "";
  const existingId = typeof params.id === "string" ? params.id : "";
  const meQuery = useMe();
  const catalogQuery = useCatalog();
  const bundleQuery = useBundle(existingNs, existingId, {
    query: { enabled: existingNs !== "" && existingId !== "" },
  });
  const [edited, setEdited] = useState<BundleDraft | null>(null);

  const namespaces = meQuery.data?.data.namespaces ?? [];
  const draft = edited ?? draftFromBundle(bundleQuery.data?.data);
  return {
    ...resolveBundleTarget(existingNs, existingId, draft, namespaces),
    draft,
    edited,
    namespaces,
    packages: catalogQuery.data?.data.packages ?? [],
    setEdited,
  };
}

function BundleEditPage(): ReactElement {
  const state = useBundleEditState();
  const saveBundle = useSaveBundle();
  const navigate = useNavigate();
  const [filterText, setFilterText] = useState("");
  const [saveError, setSaveError] = useState<unknown>(null);

  const handleSave = async (): Promise<void> => {
    setSaveError(null);
    try {
      await saveBundle.mutateAsync({
        data: {
          description: state.draft.description.trim(),
          grantTeamItems: state.draft.grantTeamItems,
          members: [...state.draft.members],
          name: state.draft.name.trim(),
        },
        id: state.activeId,
        ns: state.activeSpace,
      });
      state.setEdited(null);
      await navigate({
        params: { id: state.activeId, ns: state.activeSpace },
        to: "/b/$ns/$id",
      });
    } catch (error) {
      setSaveError(error);
    }
  };

  return (
    <Page
      title={
        state.isEdit ? `Edit bundle ${state.existingNs}/${state.existingId}` : "Create a bundle"
      }
      description="Group up to 50 skills and MCP servers so teammates can install them together."
    >
      <UnsavedChangesGuard when={state.edited !== null} />
      <div className="max-w-4xl space-y-6">
        {saveError !== null && <ErrorAlert error={saveError} />}
        <BundleDetailsCard
          isEdit={state.isEdit}
          namespaces={state.namespaces}
          activeSpace={state.activeSpace}
          activeId={state.activeId}
          draft={state.draft}
          onPatch={(patch) => {
            state.setEdited({ ...state.draft, ...patch });
          }}
        />
        <MemberPickerCard
          members={state.draft.members}
          packages={state.packages}
          filterText={filterText}
          onFilterText={setFilterText}
          onToggle={(id) => {
            state.setEdited({ ...state.draft, members: toggleMemberId(state.draft.members, id) });
          }}
        />
        <Button
          type="button"
          disabled={
            saveBundle.isPending ||
            state.activeSpace === "" ||
            state.activeId === "" ||
            state.draft.name.trim() === ""
          }
          onClick={() => {
            runAsync(handleSave);
          }}
        >
          {saveBundle.isPending ? "Saving…" : "Save bundle"}
        </Button>
      </div>
    </Page>
  );
}

export { BundleEditPage };
