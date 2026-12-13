/* My Library page (/library): owned spaces, packages, bundles, waiting items, and caller's reports. */

import {
  Badge,
  ButtonLink,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  DateTime,
  MetricStrip,
  Page,
  QueryState,
  SectionHeader,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TextLink,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import { useMe, useMine, useMyReports } from "#api/client.ts";
import { ReportList } from "#components/report-list.tsx";

function LibraryPage(): ReactElement {
  const meQuery = useMe();
  const mineQuery = useMine();
  const myReportsQuery = useMyReports();
  const me = meQuery.data?.data;

  return (
    <Page
      title="My Library"
      description="Packages and bundles you publish, plus items waiting for your attention."
      actions={
        <div className="flex items-center gap-2">
          <ButtonLink variant="outline" size="sm" render={<Link to="/bundles/new" />}>
            New bundle
          </ButtonLink>
          <ButtonLink size="sm" render={<Link to="/publish" />}>
            Publish skill
          </ButtonLink>
        </div>
      }
    >
      <div className="space-y-6">
        {me !== undefined && (
          <MetricStrip
            metrics={[
              { label: "Open feedback", value: String(me.openFeedback) },
              { label: "Reports waiting", value: String(me.reportsWaiting) },
              { label: "Unread notifications", value: String(me.unreadNotifications) },
              { label: "Installed on PC", value: String(me.app?.installed.length ?? 0) },
            ]}
          />
        )}

        <QueryState
          query={mineQuery}
          isEmpty={(result) =>
            result.data.packages.length === 0 && result.data.bundles.length === 0
          }
          emptyTitle="Nothing published yet"
          emptyDescription="Publish a skill, MCP server, or bundle to manage it here."
        >
          {(result) => {
            const { bundles, packages, spaces } = result.data;
            return (
              <div className="space-y-6">
                <section aria-label="Your spaces" className="space-y-3">
                  <SectionHeader title="Your spaces" count={spaces.length} />
                  <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
                    {spaces.map((space) => (
                      <Card key={space.namespace}>
                        <CardHeader>
                          <div className="flex items-center justify-between gap-2">
                            <CardTitle>{space.displayName}</CardTitle>
                            <Badge variant="outline">{space.lane}</Badge>
                          </div>
                        </CardHeader>
                        <CardContent>
                          <div className="flex items-center justify-between text-xs text-muted-foreground">
                            <span className="font-mono">{space.namespace}</span>
                            <span>
                              {space.visibility} · {space.role}
                            </span>
                          </div>
                        </CardContent>
                      </Card>
                    ))}
                  </div>
                </section>

                <section aria-label="Published packages" className="space-y-3">
                  <SectionHeader title="Your packages" count={packages.length} />
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>Package</TableHead>
                        <TableHead>Live version</TableHead>
                        <TableHead>Visibility</TableHead>
                        <TableHead>Active users</TableHead>
                        <TableHead>Updated</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {packages.map((pkg) => (
                        <TableRow key={pkg.id}>
                          <TableCell>
                            <TextLink
                              render={
                                <Link
                                  to="/p/$ns/$pkg"
                                  params={{ ns: pkg.namespace, pkg: pkg.packageId }}
                                />
                              }
                            >
                              {pkg.name}
                            </TextLink>
                            <span className="ml-2 font-mono text-xs text-muted-foreground">
                              {pkg.id}
                            </span>
                          </TableCell>
                          <TableCell>
                            <span className="font-mono">
                              {pkg.liveVersion === null ? "—" : `v${pkg.liveVersion}`}
                            </span>
                          </TableCell>
                          <TableCell>
                            <Badge variant="outline">{pkg.effective}</Badge>
                          </TableCell>
                          <TableCell>
                            <span className="tabular-nums">{String(pkg.activeUsers)}</span>
                          </TableCell>
                          <TableCell>
                            <DateTime value={pkg.updatedAt} show="date" />
                          </TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </section>

                {bundles.length > 0 && (
                  <section aria-label="Your bundles" className="space-y-3">
                    <SectionHeader title="Your bundles" count={bundles.length} />
                    <Table>
                      <TableHeader>
                        <TableRow>
                          <TableHead>Bundle</TableHead>
                          <TableHead>Members</TableHead>
                          <TableHead>Visibility</TableHead>
                          <TableHead>Updated</TableHead>
                        </TableRow>
                      </TableHeader>
                      <TableBody>
                        {bundles.map((bundle) => (
                          <TableRow key={bundle.id}>
                            <TableCell>
                              <TextLink
                                render={
                                  <Link
                                    to="/b/$ns/$id"
                                    params={{ id: bundle.bundleId, ns: bundle.namespace }}
                                  />
                                }
                              >
                                {bundle.name}
                              </TextLink>
                            </TableCell>
                            <TableCell>{String(bundle.members.length)}</TableCell>
                            <TableCell>
                              <Badge variant="outline">{bundle.effective}</Badge>
                            </TableCell>
                            <TableCell>
                              <DateTime value={bundle.updatedAt} show="date" />
                            </TableCell>
                          </TableRow>
                        ))}
                      </TableBody>
                    </Table>
                  </section>
                )}
              </div>
            );
          }}
        </QueryState>

        <section aria-label="Your reports" className="space-y-3">
          <SectionHeader title="Your reports to the admins" />
          <QueryState query={myReportsQuery} isEmpty={() => false}>
            {(result) => <ReportList reports={result.data} />}
          </QueryState>
        </section>
      </div>
    </Page>
  );
}

export { LibraryPage };
