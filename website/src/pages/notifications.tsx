/* Notifications inbox (/notifications) with automatic mark-all-read button and direct navigation links. */

import {
  Badge,
  Button,
  Card,
  CardContent,
  DateTime,
  ErrorAlert,
  Page,
  QueryState,
  TextLink,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  getMeQueryKey,
  getNotificationsQueryKey,
  useNotifications,
  useReadNotifications,
} from "#api/client.ts";
import { runAsync } from "#domain/async.ts";

function NotificationsPage(): ReactElement {
  const queryClient = useQueryClient();
  const notificationsQuery = useNotifications();
  const markRead = useReadNotifications();
  const [error, setError] = useState<unknown>(null);

  const items = notificationsQuery.data?.data.items ?? [];
  const unread = items.filter((item) => !item.read);

  const handleMarkAllRead = async (): Promise<void> => {
    setError(null);
    const upTo = items[0]?.id ?? null;
    try {
      await markRead.mutateAsync({ data: { from: 0, upTo } });
      await queryClient.invalidateQueries({ queryKey: getNotificationsQueryKey() });
      await queryClient.invalidateQueries({ queryKey: getMeQueryKey() });
    } catch (error_: unknown) {
      setError(error_);
    }
  };

  return (
    <Page
      title="Notifications inbox"
      description="Feedback, problem reports, and review updates across your packages and teams."
      actions={
        unread.length > 0 && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={markRead.isPending}
            onClick={() => {
              runAsync(handleMarkAllRead);
            }}
          >
            Mark all read ({String(unread.length)})
          </Button>
        )
      }
    >
      <div className="space-y-3">
        {error !== null && <ErrorAlert error={error} />}
        <QueryState
          query={notificationsQuery}
          isEmpty={(result) => result.data.items.length === 0}
          emptyTitle="All caught up"
          emptyDescription="You have no notifications right now."
        >
          {(result) => (
            <div className="space-y-2">
              {result.data.items.map((item) => (
                <Card key={item.id}>
                  <CardContent>
                    <div className="flex flex-wrap items-center justify-between gap-3 py-1">
                      <div className="space-y-1">
                        <div className="flex items-center gap-2">
                          {!item.read && (
                            <Badge variant="info" dot>
                              New
                            </Badge>
                          )}
                          <Badge variant="outline">{item.kind}</Badge>
                          <DateTime value={item.createdAt} />
                        </div>
                        <p className="text-sm">{item.text}</p>
                      </div>
                      {item.link !== null && (
                        <TextLink render={<Link to={item.link} />}>Open</TextLink>
                      )}
                    </div>
                  </CardContent>
                </Card>
              ))}
            </div>
          )}
        </QueryState>
      </div>
    </Page>
  );
}

export { NotificationsPage };
