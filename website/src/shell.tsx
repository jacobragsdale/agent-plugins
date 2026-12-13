/* Portal AppShell wrapper: dynamic notification badge and strictly me.admin-gated Admin sidebar section. */

import {
  AppShell,
  CompassIcon,
  SettingsIcon,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import { useMe, useReviews } from "#api/client.ts";

function PortalSidebarExtras({
  isAdmin,
  pendingReviews,
}: {
  readonly isAdmin: boolean;
  readonly pendingReviews: number;
}): ReactElement {
  return (
    <>
      {isAdmin && (
        <SidebarGroup>
          <SidebarGroupLabel>Administration</SidebarGroupLabel>
          <SidebarGroupContent>
            <SidebarMenu>
              <SidebarMenuItem>
                <SidebarMenuButton render={<Link to="/admin" />}>
                  <SettingsIcon aria-hidden="true" />
                  <span>Admin</span>
                </SidebarMenuButton>
                {pendingReviews > 0 && <SidebarMenuBadge>{pendingReviews}</SidebarMenuBadge>}
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
      )}
      <SidebarGroup>
        <SidebarGroupLabel>Docs</SidebarGroupLabel>
        <SidebarGroupContent>
          <SidebarMenu>
            <SidebarMenuItem>
              <SidebarMenuButton
                render={<Link to="/help/$topic" params={{ topic: "getting-started" }} />}
              >
                <CompassIcon aria-hidden="true" />
                <span>Help &amp; guides</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          </SidebarMenu>
        </SidebarGroupContent>
      </SidebarGroup>
    </>
  );
}

function PortalShell(): ReactElement {
  const meQuery = useMe();
  const me = meQuery.data?.data;
  const isAdmin = me?.admin === true;
  const reviewsQuery = useReviews({ query: { enabled: isAdmin } });
  const unread = me?.unreadNotifications ?? 0;
  const pendingReviews = reviewsQuery.data?.data.length ?? 0;

  return (
    <AppShell
      appName="Agent Plugins"
      badges={unread > 0 ? { "/notifications": unread } : undefined}
      sidebarSections={<PortalSidebarExtras isAdmin={isAdmin} pendingReviews={pendingReviews} />}
    />
  );
}

export { PortalShell };
