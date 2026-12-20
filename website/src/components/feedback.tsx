import { DateTime, Button, RefreshCwIcon, toast } from "@basis/ui";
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
