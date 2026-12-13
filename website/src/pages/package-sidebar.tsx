/* Sidebar panel for PackagePage: Install card, WorksIn compatibility, CLI command, Details, and Report dialog. */

import {
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  CopyButton,
  DateTime,
  DescriptionList,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DownloadIcon,
  ErrorAlert,
  Label,
  Textarea,
  TextLink,
} from "@basis/ui";
import { downloadBlob } from "@basis/ui/utils";
import { useState } from "react";
import type { ReactElement } from "react";

import { exportPackageCowork, useReport } from "#api/client.ts";
import type { PackageDetail } from "#api/client.ts";
import { CliCommand } from "#components/cli-command.tsx";
import { InstallButton } from "#components/install-button.tsx";
import { WorksInList } from "#components/works-in.tsx";
import { runAsync } from "#domain/async.ts";
import { repoFolderUrl } from "#domain/catalog.ts";
import type { Transport } from "#domain/catalog.ts";

const shortDigestLength = 16;

function ReportProblemDialog({
  ns,
  pkg,
  packageName,
  open,
  onOpenChange,
}: {
  readonly ns: string;
  readonly pkg: string;
  readonly packageName: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
}): ReactElement {
  const reportMutation = useReport();
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [submitError, setSubmitError] = useState<unknown>(null);

  const handleSubmit = async (): Promise<void> => {
    setSubmitError(null);
    try {
      await reportMutation.mutateAsync({ data: { reason: reason.trim() }, ns, packageId: pkg });
      setSubmitted(true);
      setReason("");
    } catch (error) {
      setSubmitError(error);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) {
          setSubmitted(false);
          setSubmitError(null);
        }
        onOpenChange(next);
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Report a problem with {packageName}</DialogTitle>
          <DialogDescription>
            Reports go to the marketplace admins and this package&apos;s publishers.
          </DialogDescription>
        </DialogHeader>
        {submitted ? (
          <p className="text-sm text-muted-foreground">
            Your report was submitted. You can track it in My Library.
          </p>
        ) : (
          <div className="space-y-3">
            {submitError !== null && <ErrorAlert error={submitError} />}
            <div className="space-y-2">
              <Label htmlFor="report-reason">What is wrong?</Label>
              <Textarea
                id="report-reason"
                rows={4}
                value={reason}
                onChange={(event) => {
                  setReason(event.target.value);
                }}
                placeholder="Describe a security concern, leaked secret, broken server, or abuse…"
              />
            </div>
          </div>
        )}
        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              onOpenChange(false);
            }}
          >
            {submitted ? "Close" : "Cancel"}
          </Button>
          {!submitted && (
            <Button
              type="button"
              variant="destructive"
              disabled={reportMutation.isPending || reason.trim() === ""}
              onClick={() => {
                runAsync(handleSubmit);
              }}
            >
              Submit report
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function buildDetailFacts(
  detail: PackageDetail,
): { readonly term: string; readonly description: ReactElement | string }[] {
  const repoUrl = detail.provenance === null ? null : repoFolderUrl(detail.provenance);
  return [
    {
      description: (
        <span className="inline-flex items-center gap-1 font-mono text-xs">
          {detail.id}
          <CopyButton value={detail.id} label="Copy package ID" variant="ghost" size="icon-xs" />
        </span>
      ),
      term: "Package ID",
    },
    { description: detail.publisher.displayName, term: "Publisher" },
    ...(detail.version === null
      ? []
      : [{ description: `v${detail.version}`, term: "Live version" }]),
    ...(detail.publishedAt === null
      ? []
      : [{ description: <DateTime value={detail.publishedAt} show="date" />, term: "Updated" }]),
    ...(detail.managedByGit
      ? [
          {
            description:
              repoUrl === null ? (
                "Git (published by CI)"
              ) : (
                <TextLink href={repoUrl} target="_blank" rel="noopener noreferrer">
                  Git (open source)
                </TextLink>
              ),
            term: "Source",
          },
        ]
      : []),
    ...(detail.archiveDigest === null
      ? []
      : [
          {
            description: (
              <span className="inline-flex items-center gap-1 font-mono text-xs">
                {detail.archiveDigest.slice(0, shortDigestLength)}…
                <CopyButton
                  value={detail.archiveDigest}
                  label="Copy SHA-256 digest"
                  variant="ghost"
                  size="icon-xs"
                />
              </span>
            ),
            term: "SHA-256",
          },
        ]),
  ];
}

function PackageSidebar({
  detail,
  transports,
}: {
  readonly detail: PackageDetail;
  readonly transports: readonly Transport[];
}): ReactElement {
  const [reportOpen, setReportOpen] = useState(false);
  const [coworkBusy, setCoworkBusy] = useState(false);
  const [coworkError, setCoworkError] = useState<unknown>(null);
  const hasSkills = detail.kind === "skill" || detail.kind === "mixed";
  const cliCommand = `agent-plugins install ${detail.id}`;

  const handleCoworkExport = async (): Promise<void> => {
    setCoworkBusy(true);
    setCoworkError(null);
    try {
      const response = await exportPackageCowork(detail.namespace, detail.packageId);
      downloadBlob(`${detail.namespace}-${detail.packageId}-cowork.zip`, response.data);
      setCoworkBusy(false);
    } catch (error) {
      setCoworkError(error);
      setCoworkBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      <Card>
        <CardHeader>
          <CardTitle>Install</CardTitle>
        </CardHeader>
        <CardContent>
          <div className="space-y-3">
            <div className="flex flex-col gap-2">
              <InstallButton target={detail.id} covers={[detail.id]} label="Install" />
              {hasSkills && (
                <Button
                  type="button"
                  variant="outline"
                  disabled={coworkBusy}
                  onClick={() => {
                    runAsync(handleCoworkExport);
                  }}
                >
                  <DownloadIcon aria-hidden="true" />
                  <span>{coworkBusy ? "Exporting…" : "Export for Claude Cowork (.zip)"}</span>
                </Button>
              )}
              {coworkError !== null && <ErrorAlert error={coworkError} />}
            </div>
            <div className="space-y-2">
              <p className="text-xs text-muted-foreground">Or install via CLI</p>
              <CliCommand command={cliCommand} label="CLI install command" />
            </div>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Works in</CardTitle>
        </CardHeader>
        <CardContent>
          <WorksInList hasSkills={hasSkills} transports={transports} />
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Details</CardTitle>
        </CardHeader>
        <CardContent>
          <div className="space-y-3">
            <DescriptionList items={buildDetailFacts(detail)} />
            <div>
              <TextLink
                render={<button type="button" aria-label="Report a problem" />}
                onClick={() => {
                  setReportOpen(true);
                }}
              >
                Report a problem
              </TextLink>
            </div>
          </div>
        </CardContent>
      </Card>

      <ReportProblemDialog
        ns={detail.namespace}
        pkg={detail.packageId}
        packageName={detail.name}
        open={reportOpen}
        onOpenChange={setReportOpen}
      />
    </div>
  );
}

export { PackageSidebar };
