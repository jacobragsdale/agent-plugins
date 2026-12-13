/* Admin MCP server review queue tab (/admin): flattened editorial cards with quiet trust notice and aligned controls. */

import {
  Badge,
  Button,
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  DateTime,
  ErrorAlert,
  Input,
  QueryState,
  TextLink,
  TypographyEyebrow,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { getReviewsQueryKey, useReview, useReviews } from "#api/client.ts";
import { McpServerFactsView } from "#components/mcp-server-facts.tsx";
import { runAsync } from "#domain/async.ts";
import { humanizeAudience } from "#domain/labels.ts";

function AdminReviewsTab(): ReactElement {
  const queryClient = useQueryClient();
  const reviewsQuery = useReviews();
  const submitReview = useReview();
  const [notes, setNotes] = useState<Record<string, string>>({});
  const [error, setError] = useState<unknown>(null);

  const decide = async (
    ns: string,
    packageId: string,
    version: string,
    decision: "approve" | "reject",
  ): Promise<void> => {
    setError(null);
    const key = `${ns}/${packageId}`;
    const note = notes[key]?.trim() ?? "";
    const resolvedNote = note === "" ? null : note;
    try {
      await submitReview.mutateAsync({
        data: { decision, note: resolvedNote, version },
        ns,
        packageId,
      });
      await queryClient.invalidateQueries({ queryKey: getReviewsQueryKey() });
    } catch (error_: unknown) {
      setError(error_);
    }
  };

  return (
    <div className="space-y-4">
      {error !== null && <ErrorAlert error={error} />}
      <QueryState
        query={reviewsQuery}
        isEmpty={(result) => result.data.length === 0}
        emptyTitle="No pending MCP server reviews"
        emptyDescription="Every submitted MCP server has been reviewed."
      >
        {(result) => (
          <div className="space-y-4">
            {result.data.map((item) => {
              const key = `${item.namespace}/${item.packageId}`;
              return (
                <Card key={item.id}>
                  <CardHeader>
                    <TypographyEyebrow>
                      {humanizeAudience(item.audience)}
                      {item.liveVersion === null ? "" : ` · Live v${item.liveVersion}`}
                    </TypographyEyebrow>
                    <CardTitle>
                      <TextLink
                        variant="quiet"
                        render={
                          <Link
                            to="/p/$ns/$pkg"
                            params={{ ns: item.namespace, pkg: item.packageId }}
                          />
                        }
                      >
                        {item.name}
                      </TextLink>
                    </CardTitle>
                    <CardDescription>
                      <span className="font-mono">
                        {item.namespace}/{item.packageId}
                      </span>{" "}
                      · v{item.version} · published by {item.publishedBy} on{" "}
                      <DateTime value={item.publishedAt} show="date" />
                    </CardDescription>
                    <CardAction>
                      <Badge variant="outline">Pending review</Badge>
                    </CardAction>
                  </CardHeader>
                  <CardContent>
                    <div className="space-y-4">
                      {item.changelog !== null && item.changelog.trim() !== "" && (
                        <p className="text-sm text-muted-foreground">{item.changelog}</p>
                      )}
                      {item.mcpServers.length > 0 && (
                        <McpServerFactsView servers={item.mcpServers} framed={false} />
                      )}
                      <div className="flex flex-wrap items-center gap-2 border-t border-edge pt-4">
                        <div className="min-w-60 flex-1">
                          <Input
                            aria-label={`Review note for ${item.name}`}
                            value={notes[key] ?? ""}
                            onChange={(event) => {
                              setNotes((prev) => ({ ...prev, [key]: event.target.value }));
                            }}
                            placeholder="Review note (required when rejecting)"
                          />
                        </div>
                        <Button
                          type="button"
                          variant="destructive"
                          disabled={submitReview.isPending}
                          onClick={() => {
                            runAsync(async () =>
                              decide(item.namespace, item.packageId, item.version, "reject"),
                            );
                          }}
                        >
                          Reject
                        </Button>
                        <Button
                          type="button"
                          disabled={submitReview.isPending}
                          onClick={() => {
                            runAsync(async () =>
                              decide(item.namespace, item.packageId, item.version, "approve"),
                            );
                          }}
                        >
                          Approve
                        </Button>
                      </div>
                    </div>
                  </CardContent>
                </Card>
              );
            })}
          </div>
        )}
      </QueryState>
    </div>
  );
}

export { AdminReviewsTab };
