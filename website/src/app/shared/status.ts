import type { Approval, MyPackage, PackageDetail } from "../api";

export interface PackageStatus {
  readonly label: string;
  readonly tone: "live" | "pending" | "rejected";
  readonly detail: string;
  /** The badge's CSS classes. */
  readonly badge: string;
}

/** What both the dashboard and the package page know: the live version, and the newest version's approval. */
interface StatusFacts {
  readonly revoked: boolean;
  readonly live: string | null;
  readonly newest: { readonly version: string; readonly approval: Approval; readonly reviewNote: string | null } | null;
  readonly effective: "public" | "private";
}

/** What a publisher needs to know about their package, in plain words. */
export function packageStatus(detail: PackageDetail): PackageStatus {
  const newest = detail.versions.filter((version) => !version.yanked && !version.purged).toSorted((a, b) => b.publishedAt.localeCompare(a.publishedAt))[0] ?? null;
  return withBadge(describe({ revoked: detail.revoked, live: detail.version, newest, effective: detail.effective }));
}

/** The same, from the dashboard's summary, which carries the newest version and its approval. */
export function myPackageStatus(item: MyPackage): PackageStatus {
  const newest = item.liveVersion === null || item.approval === null ? null : { version: item.liveVersion, approval: item.approval, reviewNote: null };
  return withBadge(describe({ revoked: item.revoked, live: item.approval === "pending" || item.approval === "rejected" ? null : item.liveVersion, newest, effective: item.effective }));
}

function withBadge(status: Omit<PackageStatus, "badge">): PackageStatus {
  return { ...status, badge: `badge ${status.tone}` };
}

function describe(facts: StatusFacts): Omit<PackageStatus, "badge"> {
  if (facts.revoked) {
    return { label: "Removed from every PC", tone: "rejected", detail: "Nobody can install it, and each PC that had it removes it at its next check. Restore it to offer it again." };
  }

  const newest = facts.newest;
  const meanwhile = facts.live === null || facts.live === newest?.version ? "" : ` Version ${facts.live} stays live meanwhile.`;
  if (newest?.approval === "pending") {
    return { label: "Waiting for an admin", tone: "pending", detail: `Version ${newest.version} has an MCP server, so an admin checks it before people can install it.${meanwhile}` };
  }

  if (newest?.approval === "rejected") {
    return {
      label: "Not approved",
      tone: "rejected",
      detail: `${newest.reviewNote ?? `An admin didn't approve version ${newest.version}'s MCP server.`} Publishing a new version asks again.${meanwhile}`
    };
  }

  if (facts.live === null) {
    return { label: "Not live", tone: "rejected", detail: "Every version was withdrawn. Restore one or publish a new version to share it again." };
  }

  const who = facts.effective === "public" ? "everyone" : "the people it's shared with";
  return { label: "Live", tone: "live", detail: `Version ${facts.live} is available to ${who}.` };
}
