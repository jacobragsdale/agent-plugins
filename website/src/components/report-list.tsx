/* Problem reports list for publishers and admins, with inline resolution. */

import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  DateTime,
  ErrorAlert,
  Input,
  TextLink,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { useResolvePackageReport, useResolveReport } from "#api/client.ts";
import type { ReportView } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";

interface ReportListProps {
  readonly reports: readonly ReportView[];
  readonly canResolve?: boolean;
  readonly adminMode?: boolean;
  readonly onResolved?: (() => void) | undefined;
}

function splitPackageId(packageId: string): { readonly ns: string; readonly pkg: string } | null {
  const [ns, pkg] = packageId.split("/");
  return ns !== undefined && pkg !== undefined ? { ns, pkg } : null;
}

function ReportCard({
  report,
  canResolve,
  adminMode,
  onResolved,
}: {
  readonly report: ReportView;
  readonly canResolve: boolean;
  readonly adminMode: boolean;
  readonly onResolved?: (() => void) | undefined;
}): ReactElement {
  const resolvePkg = useResolvePackageReport();
  const resolveAdmin = useResolveReport();
  const [note, setNote] = useState("");
  const [submitError, setSubmitError] = useState<unknown>(null);
  const isOpen = report.resolvedAt === null;
  const parts = splitPackageId(report.packageId);

  const handleResolve = async (): Promise<void> => {
    setSubmitError(null);
    const mutation = adminMode ? resolveAdmin : resolvePkg;
    try {
      await mutation.mutateAsync({ id: report.id });
      if (onResolved !== undefined) {
        onResolved();
      }
    } catch (error) {
      setSubmitError(error);
    }
  };

  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
          <Badge variant={isOpen ? "destructive" : "success"} dot>
            {isOpen ? "Open" : "Resolved"}
          </Badge>
          {parts === null ? (
            <span className="font-mono">{report.packageId}</span>
          ) : (
            <span className="font-mono">
              <TextLink render={<Link to="/p/$ns/$pkg" params={parts} />}>
                {report.packageId}
              </TextLink>
            </span>
          )}
          <span>Reported by {report.account}</span>
          <DateTime value={report.createdAt} show="date" />
        </div>
      </CardHeader>
      <CardContent>
        <div className="space-y-3">
          {submitError !== null && <ErrorAlert error={submitError} />}
          <p className="text-sm">{report.reason}</p>
          {report.note !== null && (
            <p className="text-xs text-muted-foreground">Resolution note: {report.note}</p>
          )}
          {canResolve && isOpen && (
            <div className="flex flex-wrap items-center gap-2">
              <div className="w-full max-w-md">
                <Input
                  value={note}
                  onChange={(event) => {
                    setNote(event.target.value);
                  }}
                  placeholder="Optional note for the reporter"
                  aria-label="Resolution note"
                />
              </div>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={resolvePkg.isPending || resolveAdmin.isPending}
                onClick={() => {
                  runAsync(handleResolve);
                }}
              >
                Mark resolved
              </Button>
            </div>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

function ReportList({
  reports,
  canResolve = false,
  adminMode = false,
  onResolved,
}: ReportListProps): ReactElement {
  if (reports.length === 0) {
    return <p className="text-sm text-muted-foreground">No problem reports.</p>;
  }
  return (
    <div className="space-y-3">
      {reports.map((report) => (
        <ReportCard
          key={report.id}
          report={report}
          canResolve={canResolve}
          adminMode={adminMode}
          onResolved={onResolved}
        />
      ))}
    </div>
  );
}

export { ReportList };
export type { ReportListProps };
