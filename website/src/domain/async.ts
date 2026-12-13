/* Tiny async helpers shared across pages and components. */

/** No-op callback for fire-and-forget promises and effect cleanups. */
function noop(): void {
  // Intentionally empty.
}

/** Runs an async callback, swallowing rejected promises when error state is already handled internally. */
function runAsync(task: () => Promise<unknown>): void {
  task().catch(noop);
}

export { noop, runAsync };
