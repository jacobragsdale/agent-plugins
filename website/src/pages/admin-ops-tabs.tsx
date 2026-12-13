/* Admin operational tabs (/admin): Who has it (installs), Audit log, and People (namespace transfer). */

import {
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  DateTime,
  ErrorAlert,
  Input,
  Label,
  QueryState,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@basis/ui";
import { downloadBlob } from "@basis/ui/utils";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  auditCsv,
  packageInstallsCsv,
  useAudit,
  usePackageInstalls,
  useTransferNamespace,
} from "#api/client.ts";
import { runAsync } from "#domain/async.ts";

function AdminInstallsTab(): ReactElement {
  const [pkgRef, setPkgRef] = useState("official/sql-review");
  const [activeRef, setActiveRef] = useState("official/sql-review");
  const [error, setError] = useState<unknown>(null);

  const [ns = "", packageId = ""] = activeRef.split("/");
  const installsQuery = usePackageInstalls(ns, packageId, undefined, {
    query: { enabled: ns !== "" && packageId !== "" },
  });

  const handleExportCsv = async (): Promise<void> => {
    setError(null);
    try {
      const response = await packageInstallsCsv(ns, packageId, {
        headers: { Accept: "text/csv" },
      });
      downloadBlob(`${ns}-${packageId}-installs.csv`, response.data);
    } catch (error_: unknown) {
      setError(error_);
    }
  };

  return (
    <div className="space-y-4">
      {error !== null && <ErrorAlert error={error} />}
      <div className="flex flex-wrap items-end gap-2">
        <div className="w-72 space-y-1">
          <Label htmlFor="installs-ref">Package (namespace/id)</Label>
          <Input
            id="installs-ref"
            value={pkgRef}
            onChange={(event) => {
              setPkgRef(event.target.value);
            }}
            placeholder="official/sql-review"
          />
        </div>
        <Button
          type="button"
          size="sm"
          onClick={() => {
            setActiveRef(pkgRef.trim());
          }}
        >
          Look up
        </Button>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={ns === "" || packageId === ""}
          onClick={() => {
            runAsync(handleExportCsv);
          }}
        >
          Export CSV
        </Button>
      </div>

      <QueryState
        query={installsQuery}
        isEmpty={(result) => result.data.length === 0}
        emptyTitle="No recorded installs"
        emptyDescription="No active desktop or CLI installations matched this package."
      >
        {(result) => (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Account</TableHead>
                <TableHead>Device</TableHead>
                <TableHead>Version</TableHead>
                <TableHead>Client</TableHead>
                <TableHead>Environment</TableHead>
                <TableHead>Last seen</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {result.data.map((row) => (
                <TableRow key={`${row.account}-${row.device}`}>
                  <TableCell>
                    <span className="font-mono text-xs">{row.account}</span>
                  </TableCell>
                  <TableCell>{row.device}</TableCell>
                  <TableCell>{row.version ?? "—"}</TableCell>
                  <TableCell>{row.clientVersion}</TableCell>
                  <TableCell>{row.environment ?? "—"}</TableCell>
                  <TableCell>
                    <DateTime value={row.lastSeenAt} show="date" />
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </QueryState>
    </div>
  );
}

function AdminAuditTab(): ReactElement {
  const auditQuery = useAudit({ limit: 100 });
  const [error, setError] = useState<unknown>(null);

  const handleExportCsv = async (): Promise<void> => {
    setError(null);
    try {
      const response = await auditCsv({ limit: 1000 }, { headers: { Accept: "text/csv" } });
      downloadBlob("marketplace-audit.csv", response.data);
    } catch (error_: unknown) {
      setError(error_);
    }
  };

  return (
    <div className="space-y-4">
      {error !== null && <ErrorAlert error={error} />}
      <div className="flex justify-end">
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() => {
            runAsync(handleExportCsv);
          }}
        >
          Export audit CSV
        </Button>
      </div>
      <QueryState
        query={auditQuery}
        isEmpty={(result) => result.data.length === 0}
        emptyTitle="No audit events"
      >
        {(result) => (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>When</TableHead>
                <TableHead>Actor</TableHead>
                <TableHead>Action</TableHead>
                <TableHead>Target</TableHead>
                <TableHead>Detail</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {result.data.map((row) => (
                <TableRow key={row.id}>
                  <TableCell>
                    <DateTime value={row.at} />
                  </TableCell>
                  <TableCell>
                    <span className="font-mono text-xs">{row.actor}</span>
                  </TableCell>
                  <TableCell>
                    <Badge variant="outline">{row.action}</Badge>
                  </TableCell>
                  <TableCell>
                    <span className="font-mono text-xs">{row.target}</span>
                  </TableCell>
                  <TableCell>{row.detail ?? "—"}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </QueryState>
    </div>
  );
}

const ownerPlaceholder = String.raw`CONTOSO\jordan.lee`;

function AdminPeopleTab(): ReactElement {
  const transfer = useTransferNamespace();
  const [namespace, setNamespace] = useState("");
  const [account, setAccount] = useState("");
  const [doneMessage, setDoneMessage] = useState<string | null>(null);
  const [error, setError] = useState<unknown>(null);

  const handleTransfer = async (): Promise<void> => {
    setError(null);
    setDoneMessage(null);
    try {
      await transfer.mutateAsync({
        data: { account: account.trim() },
        ns: namespace.trim(),
      });
      setDoneMessage(`Transferred ownership of ${namespace.trim()} to ${account.trim()}.`);
      setNamespace("");
      setAccount("");
    } catch (error_: unknown) {
      setError(error_);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Transfer namespace ownership</CardTitle>
        <CardDescription>
          Reassign a personal or team namespace when an owner changes roles or leaves the firm.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="max-w-md space-y-4">
          {error !== null && <ErrorAlert error={error} />}
          {doneMessage !== null && <p className="text-sm text-foreground">{doneMessage}</p>}
          <div className="space-y-1.5">
            <Label htmlFor="transfer-ns">Namespace</Label>
            <Input
              id="transfer-ns"
              value={namespace}
              onChange={(event) => {
                setNamespace(event.target.value);
              }}
              placeholder="data-team"
            />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="transfer-owner">New owner account</Label>
            <Input
              id="transfer-owner"
              value={account}
              onChange={(event) => {
                setAccount(event.target.value);
              }}
              placeholder={ownerPlaceholder}
            />
          </div>
          <Button
            type="button"
            size="sm"
            disabled={transfer.isPending || namespace.trim() === "" || account.trim() === ""}
            onClick={() => {
              runAsync(handleTransfer);
            }}
          >
            Transfer ownership
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}

export { AdminAuditTab, AdminInstallsTab, AdminPeopleTab };
