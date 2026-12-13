/* Human-readable display labels for API role, visibility, and audience slugs. */

function humanizeSlug(value: string): string {
  return value
    .split(/[-_]+/u)
    .filter((part) => part.length > 0)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

function humanizeRole(role: string): string {
  const labels: Readonly<Record<string, string>> = {
    maintainer: "Maintainer",
    member: "Member",
    owner: "Owner",
    publisher: "Publisher",
    viewer: "Viewer",
  };
  return labels[role] ?? humanizeSlug(role);
}

function humanizeVisibility(visibility: string): string {
  const labels: Readonly<Record<string, string>> = {
    internal: "Internal",
    open: "Open",
    private: "Private",
    public: "Public",
    restricted: "Restricted",
  };
  return labels[visibility] ?? humanizeSlug(visibility);
}

function humanizeAudience(audience: string): string {
  const labels: Readonly<Record<string, string>> = {
    org: "Organization",
    private: "Restricted",
    public: "Public",
    restricted: "Restricted",
    team: "Team",
  };
  return labels[audience] ?? humanizeSlug(audience);
}

export { humanizeAudience, humanizeRole, humanizeVisibility };
