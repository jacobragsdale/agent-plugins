/* Zod search-param schema for /skills and /mcp routes (kept separate from React components for fast-refresh). */

import { z } from "zod";

const catalogSearchSchema = z.object({
  deprecated: z.boolean().optional(),
  installed: z.boolean().optional(),
  q: z.string().optional(),
  sort: z.enum(["popular", "updated", "name"]).optional(),
  tag: z.string().optional(),
  team: z.string().optional(),
  transport: z.enum(["stdio", "streamable-http", "sse"]).optional(),
});

type CatalogSearch = z.infer<typeof catalogSearchSchema>;

export { catalogSearchSchema };
export type { CatalogSearch };
