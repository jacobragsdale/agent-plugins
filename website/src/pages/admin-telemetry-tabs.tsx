/* Admin MCP telemetry and marketplace usage tabs (/admin). */

import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  MetricStrip,
  QueryState,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  numberText,
} from "@basis/ui";
import type { ReactElement } from "react";

import { useAdminSummary, useAdminTelemetry } from "#api/client.ts";
import type { TelemetryBucket } from "#api/client.ts";

function BucketCard({
  title,
  buckets,
}: {
  readonly title: string;
  readonly buckets: readonly TelemetryBucket[];
}): ReactElement {
  return (
    <Card>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
      </CardHeader>
      <CardContent>
        {buckets.length === 0 ? (
          <p className="text-sm text-muted-foreground">No events recorded.</p>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Key</TableHead>
                <TableHead>Count</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {buckets.map((bucket) => (
                <TableRow key={bucket.key}>
                  <TableCell>
                    <span className="font-mono text-xs">{bucket.key}</span>
                  </TableCell>
                  <TableCell>{String(bucket.count)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </CardContent>
    </Card>
  );
}

function RecordCard({
  title,
  values,
}: {
  readonly title: string;
  readonly values: Readonly<Record<string, number>>;
}): ReactElement {
  const entries = Object.entries(values).toSorted((left, right) => right[1] - left[1]);
  return (
    <Card>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
      </CardHeader>
      <CardContent>
        {entries.length === 0 ? (
          <p className="text-sm text-muted-foreground">No data recorded.</p>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Name</TableHead>
                <TableHead>Count</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {entries.map(([key, count]) => (
                <TableRow key={key}>
                  <TableCell>{key}</TableCell>
                  <TableCell>{String(count)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </CardContent>
    </Card>
  );
}

function AdminTelemetryTab(): ReactElement {
  const telemetryQuery = useAdminTelemetry();

  return (
    <QueryState query={telemetryQuery} isEmpty={() => false}>
      {({ data }) => {
        const successPct =
          data.successRate === null
            ? "—"
            : `${numberText(data.successRate * 100, { decimals: 1 })}%`;
        const p50 = data.p50Ms === null ? "—" : `${numberText(data.p50Ms, { decimals: 0 })} ms`;
        const p95 = data.p95Ms === null ? "—" : `${numberText(data.p95Ms, { decimals: 0 })} ms`;

        return (
          <div className="space-y-6">
            <MetricStrip
              metrics={[
                { label: "Total calls (30d)", value: String(data.calls) },
                { label: "Errors", value: String(data.errors) },
                { label: "Success rate", value: successPct },
                { label: "p50 / p95", value: `${p50} / ${p95}` },
              ]}
            />
            <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
              <BucketCard title="Servers" buckets={data.servers} />
              <BucketCard title="Host apps" buckets={data.apps} />
              <BucketCard title="Environments" buckets={data.environments} />
              <BucketCard title="Error kinds" buckets={data.errorKinds} />
            </div>
          </div>
        );
      }}
    </QueryState>
  );
}

function AdminUsageTab(): ReactElement {
  const summaryQuery = useAdminSummary();

  return (
    <QueryState query={summaryQuery} isEmpty={() => false}>
      {({ data }) => (
        <div className="space-y-6">
          <MetricStrip
            metrics={[
              {
                label: "Active users (1d / 7d / 30d)",
                value: `${String(data.activeUsers.day)} / ${String(data.activeUsers.week)} / ${String(data.activeUsers.month)}`,
              },
              { label: "Packages", value: String(data.packages) },
              { label: "Publishers", value: String(data.publishers) },
              { label: "Open reports", value: String(data.openReports) },
            ]}
          />
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
            <Card>
              <CardHeader>
                <CardTitle>Top packages</CardTitle>
              </CardHeader>
              <CardContent>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Package</TableHead>
                      <TableHead>Active users</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {data.topPackages.map((pkg) => (
                      <TableRow key={pkg.id}>
                        <TableCell>
                          <span className="font-mono text-xs">{pkg.id}</span>
                        </TableCell>
                        <TableCell>{String(pkg.activeUsers)}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </CardContent>
            </Card>
            <RecordCard title="AI assistant mix" values={data.agentMix} />
            <RecordCard title="Client versions" values={data.clientVersions} />
            <RecordCard title="Environments" values={data.environments} />
          </div>
        </div>
      )}
    </QueryState>
  );
}

export { AdminTelemetryTab, AdminUsageTab };
