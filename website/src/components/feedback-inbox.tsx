/* Publisher feedback inbox with Copy-as-Markdown-issue and Resolve/Reopen actions. */

import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CopyButton,
  DateTime,
  ErrorAlert,
} from "@basis/ui";
import { useState } from "react";
import type { ReactElement } from "react";

import { useSetFeedbackStatus } from "#api/client.ts";
import type { FeedbackView } from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import {
  contextFacts,
  feedbackKindLabels,
  feedbackMarkdown,
  sortFeedback,
} from "#domain/feedback.ts";

interface FeedbackInboxProps {
  readonly items: readonly FeedbackView[];
  readonly canManage: boolean;
  readonly onUpdated: () => void;
}

function FeedbackItemCard({
  item,
  canManage,
  onUpdated,
}: {
  readonly item: FeedbackView;
  readonly canManage: boolean;
  readonly onUpdated: () => void;
}): ReactElement {
  const mutation = useSetFeedbackStatus();
  const [submitError, setSubmitError] = useState<unknown>(null);
  const facts = contextFacts(item.context);
  const isOpen = item.status === "open";
  const issueMarkdown = feedbackMarkdown(item, item.packageId);

  const toggleStatus = async (): Promise<void> => {
    setSubmitError(null);
    const nextStatus = isOpen ? "resolved" : "open";
    try {
      await mutation.mutateAsync({
        data: { status: nextStatus },
        id: item.id,
      });
      onUpdated();
    } catch (error) {
      setSubmitError(error);
    }
  };

  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
            <Badge variant={isOpen ? "warning" : "success"} dot>
              {isOpen ? "Open" : "Resolved"}
            </Badge>
            <Badge variant="outline">{feedbackKindLabels[item.kind] ?? item.kind}</Badge>
            <span>{item.submittedByName === "" ? item.submittedBy : item.submittedByName}</span>
            <DateTime value={item.createdAt} show="date" />
          </div>
          <div className="flex items-center gap-1.5">
            <CopyButton
              value={issueMarkdown}
              label="Copy feedback as Markdown issue"
              variant="outline"
              size="xs"
            />
            {canManage && (
              <Button
                type="button"
                variant="outline"
                size="xs"
                disabled={mutation.isPending}
                onClick={() => {
                  runAsync(toggleStatus);
                }}
              >
                {isOpen ? "Mark resolved" : "Reopen"}
              </Button>
            )}
          </div>
        </div>
      </CardHeader>
      <CardContent>
        <div className="space-y-2">
          {submitError !== null && <ErrorAlert error={submitError} />}
          <p className="whitespace-pre-wrap text-sm">{item.text}</p>
          {facts.length > 0 && (
            <div className="flex flex-wrap gap-2 text-xs text-muted-foreground">
              {facts.map((fact) => (
                <Badge key={fact.label} variant="secondary">
                  {fact.label}: {fact.value}
                </Badge>
              ))}
            </div>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

function FeedbackInbox({ items, canManage, onUpdated }: FeedbackInboxProps): ReactElement {
  const sorted = sortFeedback(items);
  if (sorted.length === 0) {
    return <p className="text-sm text-muted-foreground">No feedback yet.</p>;
  }
  return (
    <div className="space-y-3">
      {sorted.map((item) => (
        <FeedbackItemCard key={item.id} item={item} canManage={canManage} onUpdated={onUpdated} />
      ))}
    </div>
  );
}

export { FeedbackInbox };
export type { FeedbackInboxProps };
