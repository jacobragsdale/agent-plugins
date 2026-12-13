/* Discover's tabs, For you, Skills, MCP servers and Bundles: each a page of its own, at the URL it always had. */

import { Tabs, TabsList, TabsTrigger } from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

type DiscoverTab = "for-you" | "skills" | "mcp" | "bundles";

function DiscoverTabs({ current }: { readonly current: DiscoverTab }): ReactElement {
  return (
    <Tabs value={current}>
      <TabsList variant="line" aria-label="Discover">
        <TabsTrigger value="for-you" nativeButton={false} render={<Link to="/" />}>
          For you
        </TabsTrigger>
        <TabsTrigger value="skills" nativeButton={false} render={<Link to="/skills" />}>
          Skills
        </TabsTrigger>
        <TabsTrigger value="mcp" nativeButton={false} render={<Link to="/mcp" />}>
          MCP servers
        </TabsTrigger>
        <TabsTrigger value="bundles" nativeButton={false} render={<Link to="/bundles" />}>
          Bundles
        </TabsTrigger>
      </TabsList>
    </Tabs>
  );
}

export { DiscoverTabs };
export type { DiscoverTab };
