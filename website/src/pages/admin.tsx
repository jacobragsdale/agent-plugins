/* Admin dashboard (/admin), strictly gated on me.admin from /v2/me, with all 7 operational tabs in PageHeader. */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  OctagonXIcon,
  Page,
  QueryState,
  Tabs,
  TabsList,
  TabsTrigger,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { ReactElement } from "react";

import { getAdminReportsQueryKey, useAdminReports, useMe, useReviews } from "#api/client.ts";
import { ReportList } from "#components/report-list.tsx";
import { runAsync } from "#domain/async.ts";

import { AdminAuditTab, AdminInstallsTab, AdminPeopleTab } from "./admin-ops-tabs.tsx";
import { AdminReviewsTab } from "./admin-reviews-tab.tsx";
import { AdminTelemetryTab, AdminUsageTab } from "./admin-telemetry-tabs.tsx";

type AdminTab = "reviews" | "reports" | "installs" | "audit" | "people" | "telemetry" | "usage";

function AdminReportsTab(): ReactElement {
  const queryClient = useQueryClient();
  const reportsQuery = useAdminReports();

  return (
    <QueryState query={reportsQuery} isEmpty={() => false}>
      {(result) => (
        <ReportList
          reports={result.data}
          canResolve
          adminMode
          onResolved={() => {
            runAsync(async () =>
              queryClient.invalidateQueries({ queryKey: getAdminReportsQueryKey() }),
            );
          }}
        />
      )}
    </QueryState>
  );
}

const adminPanels: Readonly<Record<AdminTab, () => ReactElement>> = {
  audit: () => <AdminAuditTab />,
  installs: () => <AdminInstallsTab />,
  people: () => <AdminPeopleTab />,
  reports: () => <AdminReportsTab />,
  reviews: () => <AdminReviewsTab />,
  telemetry: () => <AdminTelemetryTab />,
  usage: () => <AdminUsageTab />,
};

function AdminTabPanel({ activeTab }: { readonly activeTab: AdminTab }): ReactElement {
  return adminPanels[activeTab]();
}

function AdminPage(): ReactElement {
  const meQuery = useMe();
  const isAdmin = meQuery.data?.data.admin === true;
  const reviewsQuery = useReviews({ query: { enabled: isAdmin } });
  const [activeTab, setActiveTab] = useState<AdminTab>("reviews");
  const reviewCount = reviewsQuery.data?.data.length ?? 0;

  return (
    <Page
      eyebrow="Administration"
      title="Admin"
      description="Approve MCP servers, triage problem reports, inspect fleet telemetry, and review audit logs."
      tabs={
        isAdmin ? (
          <Tabs
            value={activeTab}
            onValueChange={(next) => {
              if (
                next === "reviews" ||
                next === "reports" ||
                next === "installs" ||
                next === "audit" ||
                next === "people" ||
                next === "telemetry" ||
                next === "usage"
              ) {
                setActiveTab(next);
              }
            }}
          >
            <TabsList variant="line" aria-label="Admin sections">
              <TabsTrigger value="reviews">MCP servers ({String(reviewCount)})</TabsTrigger>
              <TabsTrigger value="reports">Reports</TabsTrigger>
              <TabsTrigger value="installs">Who has it</TabsTrigger>
              <TabsTrigger value="audit">Audit log</TabsTrigger>
              <TabsTrigger value="people">People</TabsTrigger>
              <TabsTrigger value="telemetry">MCP telemetry</TabsTrigger>
              <TabsTrigger value="usage">Usage</TabsTrigger>
            </TabsList>
          </Tabs>
        ) : undefined
      }
    >
      <QueryState query={meQuery} isEmpty={() => false}>
        {(result) => {
          if (!result.data.admin) {
            return (
              <Alert variant="destructive">
                <OctagonXIcon aria-hidden="true" />
                <AlertTitle>Admin access required</AlertTitle>
                <AlertDescription>
                  Your account is not listed as a marketplace administrator.
                </AlertDescription>
              </Alert>
            );
          }

          return <AdminTabPanel activeTab={activeTab} />;
        }}
      </QueryState>
    </Page>
  );
}

export { AdminPage };
