import { expect, it } from "vite-plus/test";
import { listingFile, missingDetails, savedDetails } from "#search-details.ts";

const details = {
  summary: " Read how many jobs are stuck. ",
  category: "operations",
  capabilities: "Find stuck jobs, find-owner, find-owner,",
  systems: "Job Queue, warehouse",
  roles: "Support Analyst",
  sideEffects: ["read"],
};
const taxonomy = {
  categories: ["operations"],
  systems: [{ id: "batch-queue", name: "Batch Queue", aliases: ["job queue"] }],
};
const listing = {
  summary: "Read how many jobs are stuck.",
  category: "operations",
  capabilities: ["find-stuck-jobs", "find-owner"],
  systems: ["batch-queue", "warehouse"],
  audience: { roles: ["support-analyst"] },
  behavior: { sideEffects: ["read"] },
};

it("writes the listing file a skill or an MCP document needs", () => {
  const skill = listingFile(details, taxonomy);
  expect(skill.path).toBe("discovery.yaml");
  expect(JSON.parse(skill.content)).toEqual({ version: 1, ...listing });

  const mcp = listingFile(details, taxonomy, { path: "tools.mcp.json", servers: ["a", "b"] });
  expect(mcp.path).toBe("tools.discovery.yaml");
  expect(JSON.parse(mcp.content)).toEqual({ version: 1, servers: { a: listing, b: listing } });
});

it("names what is missing", () => {
  expect(missingDetails(details)).toEqual([]);
  expect(missingDetails({ ...details, summary: " ", systems: "," })).toEqual([
    "a summary",
    "a system",
  ]);
  expect(missingDetails(savedDetails())).toHaveLength(6);
});
