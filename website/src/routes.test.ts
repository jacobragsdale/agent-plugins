import { describe, expect, it } from "vite-plus/test";

import { catalogSearch } from "./catalog.ts";
import { parseSearchString, router, stringifySearchObject } from "./router.ts";

describe("portal routes", () => {
  it("registers the marketplace routes", () => {
    const paths = Object.values(router.routesById)
      .map((r) => r.fullPath)
      .sort();
    expect(paths).toContain("/");
    expect(paths).toContain("/explore");
    expect(paths).toContain("/skills");
    expect(paths).toContain("/mcp");
    expect(paths).toContain("/installed");
    expect(paths).toContain("/p/$ns/$pkg");
    expect(paths).toContain("/bundles/$ns/$bundleId");
    expect(paths).toContain("/publish");
    expect(paths).toContain("/teams");
    expect(paths).toContain("/teams/$ns");
    expect(paths).toContain("/admin");
  });

  it("preserves numeric and JSON-literal query parameters", () => {
    expect(catalogSearch(parseSearchString("?q=404&team=2026&installed=true"))).toEqual({
      q: "404",
      team: "2026",
      installed: true,
    });
    expect(catalogSearch(parseSearchString("?q=true&installed=false"))).toEqual({
      q: "true",
    });
    expect(catalogSearch(parseSearchString("?q=null"))).toEqual({
      q: "null",
    });
    expect(stringifySearchObject({ q: "404", installed: true, team: undefined })).toBe(
      "?q=404&installed=true",
    );
  });
});
