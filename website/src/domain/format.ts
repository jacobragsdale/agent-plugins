/* Pure formatting, SemVer, SKILL.md frontmatter, install-link, and archive tree helpers. */

import { numberText } from "@basis/ui";

type Bump = "patch" | "minor" | "major";
type InstallState = "install" | "installed" | "get" | "update";

const semverPattern =
  /^(?<major>0|[1-9]\d*)\.(?<minor>0|[1-9]\d*)\.(?<patch>0|[1-9]\d*)(?:-(?<pre>[0-9A-Za-z][0-9A-Za-z.-]*))?$/u;
const namespacePattern = /^[a-z](?:[a-z0-9]|-(?=[a-z0-9])){1,15}$/u;
const idPattern = /^[a-z0-9](?:[a-z0-9]|-(?=[a-z0-9])){0,63}$/u;
const linkMinimumVersion = "0.2.0";
const bytesPerKb = 1024;
const bytesPerMb = 1_048_576;
const smallDecimalThreshold = 10;
const maxNamespaceLength = 16;
const maxIdLength = 64;

const junkFolders = new Set([
  ".git",
  "node_modules",
  "__pycache__",
  ".venv",
  ".ruff_cache",
  ".pytest_cache",
  ".mypy_cache",
]);
const junkFiles = new Set([".DS_Store", "Thumbs.db", "desktop.ini"]);

interface ParsedSemVer {
  readonly major: number;
  readonly minor: number;
  readonly patch: number;
  readonly pre: string | null;
}

function parseSemVer(text: string): ParsedSemVer | null {
  const groups = semverPattern.exec(text)?.groups;
  return groups === undefined
    ? null
    : {
        major: Number(groups["major"]),
        minor: Number(groups["minor"]),
        patch: Number(groups["patch"]),
        pre: groups["pre"] ?? null,
      };
}

function comparePrerelease(left: string | null, right: string | null): number {
  if (left === right) {
    return 0;
  }
  if (left === null) {
    return 1;
  }
  return right === null ? -1 : left.localeCompare(right, "en", { numeric: true });
}

function compareSemVer(left: ParsedSemVer, right: ParsedSemVer): number {
  if (left.major !== right.major) {
    return left.major - right.major;
  }
  if (left.minor !== right.minor) {
    return left.minor - right.minor;
  }
  if (left.patch !== right.patch) {
    return left.patch - right.patch;
  }
  return comparePrerelease(left.pre, right.pre);
}

function highestSemVer(existing: readonly string[]): ParsedSemVer | null {
  let highest: ParsedSemVer | null = null;
  for (const raw of existing) {
    const parsed = parseSemVer(raw);
    if (parsed !== null && (highest === null || compareSemVer(parsed, highest) > 0)) {
      highest = parsed;
    }
  }
  return highest;
}

/** Next SemVer above the highest existing version (including yanked/rejected versions). */
function nextVersion(existing: readonly string[], bump: Bump): string {
  const highest = highestSemVer(existing);
  if (highest === null) {
    return "1.0.0";
  }
  if (bump === "major") {
    return `${String(highest.major + 1)}.0.0`;
  }
  return bump === "minor"
    ? `${String(highest.major)}.${String(highest.minor + 1)}.0`
    : `${String(highest.major)}.${String(highest.minor)}.${String(highest.patch + 1)}`;
}

function versionAtLeast(version: string, minimum: string): boolean {
  const have = parseSemVer(version);
  const need = parseSemVer(minimum);
  return have !== null && need !== null && compareSemVer(have, need) >= 0;
}

function newestFirst(versions: readonly string[]): string[] {
  return versions.toSorted((left, right) => {
    const parsedLeft = parseSemVer(left);
    const parsedRight = parseSemVer(right);
    if (parsedLeft === null || parsedRight === null) {
      return (parsedLeft === null ? 1 : 0) - (parsedRight === null ? 1 : 0);
    }
    return compareSemVer(parsedRight, parsedLeft);
  });
}

function installState(
  app: { readonly version: string; readonly installed: readonly string[] } | null | undefined,
  covers: readonly string[],
): InstallState {
  if (app === undefined) {
    return "install";
  }
  if (app === null) {
    return "get";
  }
  if (!versionAtLeast(app.version, linkMinimumVersion)) {
    return "update";
  }
  return covers.length > 0 && covers.every((id) => app.installed.includes(id))
    ? "installed"
    : "install";
}

function appLink(verb: "install" | "open", target: string): string {
  return `agent-plugins://${verb}/${target}`;
}

function slugify(text: string): string {
  return text
    .normalize("NFKD")
    .replaceAll(/[\u0300-\u036F]/gu, "")
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/gu, "-")
    .replaceAll(/^-+|-+$/gu, "")
    .slice(0, maxIdLength)
    .replace(/-+$/u, "");
}

function suggestNamespace(displayName: string): string {
  const slug = slugify(displayName).slice(0, maxNamespaceLength).replace(/-+$/u, "");
  const lettered = /^[a-z]/u.test(slug)
    ? slug
    : `t-${slug}`.slice(0, maxNamespaceLength).replace(/-+$/u, "");
  return namespacePattern.test(lettered) ? lettered : "";
}

function packageIdFor(name: string, space: string): string {
  const slug = slugify(name);
  const bare = slug.startsWith(`${space}-`) ? slug.slice(space.length + 1) : slug;
  return bare.slice(0, Math.max(1, maxIdLength - 1 - space.length)).replace(/-+$/u, "");
}

function formatBytes(bytes: number): string {
  if (bytes < bytesPerKb) {
    return `${numberText(bytes, { decimals: 0 })} B`;
  }
  if (bytes < bytesPerMb) {
    const kilobytes = bytes / bytesPerKb;
    return `${numberText(kilobytes, { decimals: kilobytes < smallDecimalThreshold ? 1 : 0 })} KB`;
  }
  const megabytes = bytes / bytesPerMb;
  return `${numberText(megabytes, { decimals: megabytes < smallDecimalThreshold ? 1 : 0 })} MB`;
}

function isJunk(filePath: string): boolean {
  const parts = filePath.split("/");
  const name = parts.at(-1) ?? "";
  return (
    parts.some((part) => junkFolders.has(part)) || junkFiles.has(name) || name.endsWith(".pyc")
  );
}

function filesWritingDrops(paths: readonly string[]): string[] {
  return paths.filter((entry) => entry !== "agent-plugins.json" && !entry.endsWith("SKILL.md"));
}

interface SkillText {
  readonly name: string;
  readonly description: string;
  readonly body: string;
  readonly extra?: readonly string[];
}

function splitYamlFrontmatter(
  text: string,
): { readonly lines: readonly string[]; readonly body: string } | null {
  const normalized = text.replace(/^\uFEFF/u, "").replaceAll("\r\n", "\n");
  const lines = normalized.split("\n");
  if (lines[0]?.trim() !== "---") {
    return null;
  }
  const end = lines.findIndex((line, index) => index > 0 && line.trim() === "---");
  return end === -1 ? null : { body: lines.slice(end + 1).join("\n"), lines: lines.slice(1, end) };
}

function keyExtent(
  lines: readonly string[],
  key: string,
): { readonly start: number; readonly end: number } | null {
  const start = lines.findIndex((line) => line.startsWith(`${key}:`));
  if (start === -1) {
    return null;
  }
  let end = start + 1;
  while (end < lines.length && /^\s+\S/u.test(lines[end] ?? "")) {
    end += 1;
  }
  return { end, start };
}

function unquoteYamlScalar(value: string): string {
  if (value.startsWith('"')) {
    try {
      const parsed: unknown = JSON.parse(value);
      return typeof parsed === "string" ? parsed : value;
    } catch {
      return value.slice(1, -1);
    }
  }
  if (value.startsWith("'") && value.endsWith("'")) {
    return value.slice(1, -1).replaceAll("''", "'");
  }
  return value;
}

function readScalar(lines: readonly string[]): string {
  const [first = "", ...rest] = lines;
  const value = first.slice(first.indexOf(":") + 1).trim();
  if (value.startsWith(">") || value.startsWith("|")) {
    const joined = rest.map((line) => line.trim());
    return (value.startsWith(">") ? joined.join(" ") : joined.join("\n")).trim();
  }
  return rest.length === 0
    ? unquoteYamlScalar(value)
    : [value, ...rest.map((line) => line.trim())].join(" ").trim();
}

function parseSkillMd(text: string): SkillText | null {
  const parts = splitYamlFrontmatter(text);
  if (parts === null) {
    return null;
  }
  const field = (key: string): string => {
    const extent = keyExtent(parts.lines, key);
    return extent === null ? "" : readScalar(parts.lines.slice(extent.start, extent.end));
  };
  const edited = [keyExtent(parts.lines, "name"), keyExtent(parts.lines, "description")];
  const extra = parts.lines.filter(
    (line, index) =>
      line.trim().length > 0 &&
      !edited.some((extent) => extent !== null && index >= extent.start && index < extent.end),
  );
  return {
    body: parts.body.trim(),
    description: field("description"),
    name: field("name"),
    ...(extra.length > 0 ? { extra } : {}),
  };
}

function skillMd(skill: SkillText): string {
  const extra = (skill.extra ?? []).map((line) => `${line}\n`).join("");
  const description = JSON.stringify(skill.description.replaceAll(/\s+/gu, " ").trim());
  return `---\nname: ${skill.name}\ndescription: ${description}\n${extra}---\n\n${skill.body.trim()}\n`;
}

export {
  appLink,
  filesWritingDrops,
  formatBytes,
  idPattern,
  installState,
  isJunk,
  linkMinimumVersion,
  namespacePattern,
  newestFirst,
  nextVersion,
  packageIdFor,
  parseSkillMd,
  skillMd,
  slugify,
  suggestNamespace,
  versionAtLeast,
};
export type { Bump, InstallState, SkillText };
