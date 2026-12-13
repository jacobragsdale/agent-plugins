/* Skill publishing and new-version upload page (/publish and /p/$ns/$pkg/upload). */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  CircleCheckIcon,
  ErrorAlert,
  Page,
  UnsavedChangesGuard,
} from "@basis/ui";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { useMe, usePackage, usePublish } from "#api/client.ts";
import type { DryRunView, PackageDetail, PublishBody } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import { nextVersion, packageIdFor, skillMd } from "#domain/format.ts";

import { PublishContentCard, PublishMetadataCard } from "./publish-cards.tsx";
import type { PublishFormState } from "./publish-cards.tsx";
import { PublishVersionCard } from "./publish-version-card.tsx";

const initialPublishState: PublishFormState = {
  archiveFile: null,
  bump: "patch",
  changelog: "",
  description: "",
  name: "",
  packageId: "",
  skillBody: "# Instructions\n\nDescribe when and how to apply this skill.\n",
  sourceMode: "write",
  space: "",
  tags: "",
  visibility: "inherit",
};

interface ResolvedPublishTarget {
  readonly isUpdate: boolean;
  readonly namespaces: readonly string[];
  readonly existingVersions: readonly string[];
  readonly activeSpace: string;
  readonly activeName: string;
  readonly activePkgId: string;
  readonly activeDescription: string;
  readonly computedVersion: string;
}

function isDryRun(value: unknown): value is DryRunView {
  return typeof value === "object" && value !== null && "files" in value && "warnings" in value;
}

function resolvePublishTarget(options: {
  readonly existingNs: string;
  readonly existingPkg: string;
  readonly namespaces: readonly string[];
  readonly existingDetail: PackageDetail | undefined;
  readonly form: PublishFormState;
}): ResolvedPublishTarget {
  const { existingDetail, existingNs, existingPkg, form, namespaces } = options;
  const isUpdate = existingNs !== "" && existingPkg !== "";
  const existingVersions = existingDetail?.versions.map((ver) => ver.version) ?? [];
  const activeSpace = isUpdate ? existingNs : form.space || (namespaces[0] ?? "");
  const activeName = isUpdate ? (existingDetail?.name ?? existingPkg) : form.name;
  const activePkgId = isUpdate
    ? existingPkg
    : form.packageId || packageIdFor(form.name, activeSpace);
  const activeDescription =
    isUpdate && form.description === "" ? (existingDetail?.description ?? "") : form.description;
  return {
    activeDescription,
    activeName,
    activePkgId,
    activeSpace,
    computedVersion: nextVersion(existingVersions, form.bump),
    existingVersions,
    isUpdate,
    namespaces,
  };
}

function buildPublishBody(
  form: PublishFormState,
  target: ResolvedPublishTarget,
  dryRun: boolean,
): PublishBody {
  const base: PublishBody = {
    version: target.computedVersion,
    visibility: form.visibility,
    ...(form.changelog.trim() === "" ? {} : { changelog: form.changelog.trim() }),
    ...(target.activeDescription === "" ? {} : { description: target.activeDescription }),
    ...(dryRun ? { dryRun: "true" } : {}),
    ...(target.activeName === "" ? {} : { name: target.activeName }),
    ...(form.tags.trim() === "" ? {} : { tags: form.tags.trim() }),
  };
  if (form.sourceMode === "upload" && form.archiveFile !== null) {
    return { ...base, archive: form.archiveFile };
  }
  const slug = target.activePkgId === "" ? "skill" : target.activePkgId;
  const composed = skillMd({
    body: form.skillBody,
    description: target.activeDescription === "" ? "Skill instructions" : target.activeDescription,
    name: slug,
  });
  return {
    ...base,
    files: [new File([composed], "SKILL.md", { type: "text/markdown" })],
    paths: [`skills/${slug}/SKILL.md`],
  };
}

function usePublishState(existingNs: string, existingPkg: string) {
  const meQuery = useMe();
  const pkgQuery = usePackage(existingNs, existingPkg, {
    query: { enabled: existingNs !== "" && existingPkg !== "" },
  });
  const [form, setForm] = useState<PublishFormState>(initialPublishState);
  const [dirty, setDirty] = useState(false);

  const target = resolvePublishTarget({
    existingDetail: pkgQuery.data?.data,
    existingNs,
    existingPkg,
    form,
    namespaces: meQuery.data?.data.namespaces ?? [],
  });
  const patchForm = (patch: Partial<PublishFormState>): void => {
    setForm((prev) => ({ ...prev, ...patch }));
    setDirty(true);
  };
  return { dirty, form, patchForm, setDirty, target };
}

function PublishPage(): ReactElement {
  const params = useParams({ strict: false });
  const existingNs = typeof params.ns === "string" ? params.ns : "";
  const existingPkg = typeof params.pkg === "string" ? params.pkg : "";
  const { dirty, form, patchForm, setDirty, target } = usePublishState(existingNs, existingPkg);
  const publishMutation = usePublish();
  const navigate = useNavigate();
  const [outcome, setOutcome] = useState<{
    readonly dryRun: DryRunView | null;
    readonly error: unknown;
  }>({ dryRun: null, error: null });

  const applyOutcome = async (dryRun: boolean, resultData: unknown): Promise<void> => {
    if (dryRun) {
      if (isDryRun(resultData)) {
        setOutcome({ dryRun: resultData, error: null });
      }
      return;
    }
    setDirty(false);
    await navigate({
      params: { ns: target.activeSpace, pkg: target.activePkgId },
      to: "/p/$ns/$pkg",
    });
  };

  const submit = async (dryRun: boolean): Promise<void> => {
    setOutcome({ dryRun: null, error: null });
    const data = buildPublishBody(form, target, dryRun);
    try {
      const result = await publishMutation.mutateAsync({
        data,
        ns: target.activeSpace,
        packageId: target.activePkgId,
      });
      await applyOutcome(dryRun, result.data);
    } catch (error) {
      setOutcome({ dryRun: null, error });
    }
  };

  return (
    <Page
      title={
        target.isUpdate ? `Publish new version of ${existingNs}/${existingPkg}` : "Publish a skill"
      }
      description="Write a SKILL.md directly or upload a validated .zip archive."
    >
      <UnsavedChangesGuard when={dirty} />
      <div className="max-w-4xl space-y-6">
        {outcome.error !== null && <ErrorAlert error={outcome.error} />}
        {outcome.dryRun !== null && (
          <Alert variant="success">
            <CircleCheckIcon aria-hidden="true" />
            <AlertTitle>Dry-run preview passed</AlertTitle>
            <AlertDescription>
              {String(outcome.dryRun.files.length)} files validated and ready to publish.
            </AlertDescription>
          </Alert>
        )}
        <PublishMetadataCard
          isUpdate={target.isUpdate}
          namespaces={target.namespaces}
          activeSpace={target.activeSpace}
          activePkgId={target.activePkgId}
          activeDescription={target.activeDescription}
          form={form}
          onPatch={patchForm}
        />
        <PublishContentCard form={form} onPatch={patchForm} />
        <PublishVersionCard
          existingVersions={target.existingVersions}
          computedVersion={target.computedVersion}
          form={form}
          onPatch={patchForm}
        />
      </div>
      <div className="sticky bottom-0 -mx-5 flex justify-end gap-2 border-t border-border bg-background px-5 py-3">
        <Button
          type="button"
          variant="outline"
          disabled={
            publishMutation.isPending || target.activeSpace === "" || target.activePkgId === ""
          }
          onClick={() => {
            runAsync(async () => submit(true));
          }}
        >
          Dry-run check
        </Button>
        <Button
          type="button"
          disabled={
            publishMutation.isPending || target.activeSpace === "" || target.activePkgId === ""
          }
          onClick={() => {
            runAsync(async () => submit(false));
          }}
        >
          {publishMutation.isPending ? "Publishing…" : `Publish v${target.computedVersion}`}
        </Button>
      </div>
    </Page>
  );
}

export { PublishPage };
