/* Community tab panels for PackagePage: Feedback, Reports, and Usage. */

import {
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  CellBar,
  ErrorAlert,
  Label,
  MetricStrip,
  QueryState,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Textarea,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  getFeedbackQueryKey,
  getPackageReportsQueryKey,
  useFeedback,
  usePackageReports,
  usePackageStats,
  useSendFeedback,
} from "#api/client.ts";
import type { PackageDetail } from "#api/client.ts";
import { FeedbackInbox } from "#components/feedback-inbox.tsx";
import { ReportList } from "#components/report-list.tsx";
import { runAsync } from "#domain/async.ts";

const feedbackKindItems = [
  { label: "Improvement", value: "improvement" },
  { label: "Bug", value: "bug" },
] as const;

function FeedbackTab({ detail }: { readonly detail: PackageDetail }): ReactElement {
  const queryClient = useQueryClient();
  const feedbackQuery = useFeedback(detail.namespace, detail.packageId);
  const sendFeedback = useSendFeedback();
  const [kind, setKind] = useState("improvement");
  const [text, setText] = useState("");
  const [submitError, setSubmitError] = useState<unknown>(null);

  const refresh = (): void => {
    runAsync(async () =>
      queryClient.invalidateQueries({
        queryKey: getFeedbackQueryKey(detail.namespace, detail.packageId),
      }),
    );
  };

  const handleSubmit = async (): Promise<void> => {
    setSubmitError(null);
    try {
      await sendFeedback.mutateAsync({
        data: { context: null, kind, text: text.trim() },
        ns: detail.namespace,
        packageId: detail.packageId,
      });
      setText("");
      refresh();
    } catch (error) {
      setSubmitError(error);
    }
  };

  return (
    <div className="space-y-4">
      <Card>
        <CardHeader>
          <CardTitle>Leave feedback</CardTitle>
        </CardHeader>
        <CardContent>
          <div className="space-y-3">
            {submitError !== null && <ErrorAlert error={submitError} />}
            <div className="flex flex-wrap items-center gap-3">
              <Label htmlFor="feedback-kind">Kind</Label>
              <div className="w-44">
                <Select
                  items={feedbackKindItems}
                  value={kind}
                  onValueChange={(next) => {
                    if (next !== null) {
                      setKind(next);
                    }
                  }}
                >
                  <SelectTrigger id="feedback-kind" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {feedbackKindItems.map((item) => (
                      <SelectItem key={item.value} value={item.value}>
                        {item.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>
            <Textarea
              rows={3}
              aria-label="Feedback message"
              placeholder="Suggest an improvement or report a bug to the publisher…"
              value={text}
              onChange={(event) => {
                setText(event.target.value);
              }}
            />
            <Button
              type="button"
              size="sm"
              disabled={sendFeedback.isPending || text.trim() === ""}
              onClick={() => {
                runAsync(handleSubmit);
              }}
            >
              Send feedback
            </Button>
          </div>
        </CardContent>
      </Card>

      <QueryState query={feedbackQuery} isEmpty={() => false}>
        {(result) => (
          <FeedbackInbox items={result.data} canManage={detail.owned} onUpdated={refresh} />
        )}
      </QueryState>
    </div>
  );
}

function ReportsTab({ detail }: { readonly detail: PackageDetail }): ReactElement {
  const queryClient = useQueryClient();
  const reportsQuery = usePackageReports(detail.namespace, detail.packageId);

  return (
    <QueryState query={reportsQuery} isEmpty={() => false}>
      {(result) => (
        <ReportList
          reports={result.data}
          canResolve={detail.owned}
          onResolved={() => {
            runAsync(async () =>
              queryClient.invalidateQueries({
                queryKey: getPackageReportsQueryKey(detail.namespace, detail.packageId),
              }),
            );
          }}
        />
      )}
    </QueryState>
  );
}

function UsageTab({ detail }: { readonly detail: PackageDetail }): ReactElement {
  const statsQuery = usePackageStats(detail.namespace, detail.packageId);

  return (
    <QueryState query={statsQuery} isEmpty={() => false}>
      {(result) => {
        const stats = result.data;
        const agents = Object.entries(stats.agentMix).toSorted(
          ([, left], [, right]) => right - left,
        );
        const maxAgent = agents[0]?.[1] ?? 1;

        return (
          <div className="space-y-4">
            <MetricStrip
              metrics={[
                { label: "Total installs", value: String(stats.installs) },
                { label: "Active users (30d)", value: String(stats.activeUsers) },
                { label: "AI apps", value: String(agents.length) },
              ]}
            />
            {agents.length > 0 && (
              <Card>
                <CardHeader>
                  <CardTitle>AI app breakdown</CardTitle>
                </CardHeader>
                <CardContent>
                  <div className="space-y-2">
                    {agents.map(([app, count]) => (
                      <div key={app} className="grid grid-cols-3 items-center gap-3 text-sm">
                        <span>{app}</span>
                        <div className="col-span-2">
                          <CellBar value={count} max={maxAgent}>
                            {String(count)}
                          </CellBar>
                        </div>
                      </div>
                    ))}
                  </div>
                </CardContent>
              </Card>
            )}
          </div>
        );
      }}
    </QueryState>
  );
}

export { FeedbackTab, ReportsTab, UsageTab };
