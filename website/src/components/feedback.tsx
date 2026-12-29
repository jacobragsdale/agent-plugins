import {
  Alert,
  AlertAction,
  AlertDescription,
  AlertTitle,
  DateTime,
  Button,
  RefreshCwIcon,
  describeError,
  isApiError,
  toast,
} from "@basis/ui";
import { useState } from "react";
import type { ReactElement } from "react";

type Check = () => Promise<{ isError: boolean }>;

// Query refetch resolves even on a failed HTTP request. Report each failure
// and leave the last check visible after a fast or unchanged response.
export function RefreshButton({
  checks,
  label = "Refresh",
  success = "Up to date",
}: {
  readonly checks: Readonly<Record<string, Check>>;
  readonly label?: string;
  readonly success?: string;
}): ReactElement {
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<ReactElement | null>(null);
  const [failed, setFailed] = useState(false);
  async function refresh() {
    setBusy(true);
    const names = Object.keys(checks);
    const results = await Promise.allSettled(Object.values(checks).map(async (check) => check()));
    const errors = names.filter((_, index) => {
      const result = results[index];
      return result?.status !== "fulfilled" || result.value.isError;
    });
    const time = new Date().toISOString();
    setFailed(errors.length > 0);
    setReport(
      errors.length ? (
        <>Couldn’t refresh {errors.join(", ")}. Try again.</>
      ) : (
        <>
          {success} · <DateTime value={time} show="time" />
        </>
      ),
    );
    setBusy(false);
  }
  return (
    <div className="flex max-w-full flex-wrap items-center justify-end gap-2">
      <output
        className={failed && !busy ? "text-xs text-destructive" : "text-xs text-muted-foreground"}
      >
        {busy ? "" : report}
      </output>
      <Button
        type="button"
        size="sm"
        variant="outline"
        disabled={busy}
        onClick={() => void refresh()}
      >
        <RefreshCwIcon data-icon="inline-start" aria-hidden="true" />
        {busy ? "Checking…" : label}
      </Button>
    </div>
  );
}

/** Stands in for something that couldn't be loaded, and offers another try unless the server said no. */
export function LoadError({
  title,
  error,
  onRetry,
}: {
  readonly title: string;
  /** Null while the browser is offline: the request is still waiting to go out. */
  readonly error: unknown;
  readonly onRetry: () => unknown;
}): ReactElement {
  const { title: reason, detail } = describeError(
    error ?? new Error("Check your connection, then try again."),
  );
  const refused = isApiError(error) && (error.status === 403 || error.status === 404);
  return (
    <Alert variant="destructive">
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription>{detail ?? reason}</AlertDescription>
      {!refused && (
        <AlertAction>
          <Button type="button" size="xs" variant="outline" onClick={() => void onRetry()}>
            Try again
          </Button>
        </AlertAction>
      )}
    </Alert>
  );
}

export function notifyError(err: unknown, fallback: string): void {
  toast.add({
    title: err instanceof Error ? err.message : fallback,
    type: "destructive",
  });
}

export async function confirmRemoval(
  question: string,
  run: () => Promise<unknown>,
  success: string,
): Promise<void> {
  if (!window.confirm(question)) return;
  try {
    await run();
    toast.add({ title: success, type: "success" });
  } catch (error) {
    notifyError(error, "Couldn't save the change. Try again.");
  }
}
