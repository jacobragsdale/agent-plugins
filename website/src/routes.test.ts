import { describe, expect, it } from "vite-plus/test";

import { router } from "./router.ts";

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
});
