import { describe, expectTypeOf, it } from "vitest";
import type { z } from "zod";
import type {
  agentProfileSchema,
  appStateSchema,
  bulkResultSchema,
  bundleStateSchema,
  connectorSchema,
  coworkSummarySchema,
  deepLinkSchema,
  identitySchema,
  ipcErrorSchema,
  itemSchema,
  itemsPlanSchema,
  mcpTestReportSchema,
  operationOutcomeSchema,
  preflightCheckSchema,
  preflightReportSchema,
  scheduledSyncSchema
} from "./schemas";
import type {
  AgentProfile,
  AppIdentity,
  AppState,
  BulkResult,
  BundleState,
  CatalogItem,
  Connector,
  CoworkSummary,
  DeepLink,
  IpcError,
  ItemsPlan,
  McpTestReport,
  OperationOutcome,
  PreflightCheck,
  PreflightReport,
  ScheduledSync
} from "./types";

/**
 * The window reads IPC payloads through the plain types in `types.ts` and
 * never parses them, so each type must be exactly what its schema accepts.
 * These assertions are checked by `tsc`; the test body only keeps vitest happy.
 */
describe("plain IPC types", () => {
  it("match what each schema parses to", () => {
    expectTypeOf<z.output<typeof appStateSchema>>().toEqualTypeOf<AppState>();
    expectTypeOf<z.output<typeof itemSchema>>().toEqualTypeOf<CatalogItem>();
    expectTypeOf<z.output<typeof connectorSchema>>().toEqualTypeOf<Connector>();
    expectTypeOf<z.output<typeof agentProfileSchema>>().toEqualTypeOf<AgentProfile>();
    expectTypeOf<z.output<typeof identitySchema>>().toEqualTypeOf<AppIdentity>();
    expectTypeOf<z.output<typeof bundleStateSchema>>().toEqualTypeOf<BundleState>();
    expectTypeOf<z.output<typeof preflightCheckSchema>>().toEqualTypeOf<PreflightCheck>();
    expectTypeOf<z.output<typeof preflightReportSchema>>().toEqualTypeOf<PreflightReport>();
    expectTypeOf<z.output<typeof operationOutcomeSchema>>().toEqualTypeOf<OperationOutcome>();
    expectTypeOf<z.output<typeof itemsPlanSchema>>().toEqualTypeOf<ItemsPlan>();
    expectTypeOf<z.output<typeof bulkResultSchema>>().toEqualTypeOf<BulkResult>();
    expectTypeOf<z.output<typeof coworkSummarySchema>>().toEqualTypeOf<CoworkSummary>();
    expectTypeOf<z.output<typeof mcpTestReportSchema>>().toEqualTypeOf<McpTestReport>();
    expectTypeOf<z.output<typeof ipcErrorSchema>>().toEqualTypeOf<IpcError>();
    expectTypeOf<z.output<typeof scheduledSyncSchema>>().toEqualTypeOf<ScheduledSync>();
    expectTypeOf<z.output<typeof deepLinkSchema>>().toEqualTypeOf<DeepLink>();
  });
});
