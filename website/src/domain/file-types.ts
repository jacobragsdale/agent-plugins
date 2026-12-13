/* File extension helpers and SKILL.md YAML frontmatter key/value parsing for read-only archive inspection. */

const imageExtensions = new Set([".png", ".jpg", ".jpeg", ".webp", ".gif", ".avif"]);

interface FrontmatterEntry {
  readonly term: string;
  readonly description: string;
}

function isMarkdownPath(filePath: string): boolean {
  const lower = filePath.toLowerCase();
  return lower.endsWith(".md") || lower.endsWith(".markdown");
}

function isRasterImagePath(filePath: string): boolean {
  const dot = filePath.lastIndexOf(".");
  return dot !== -1 && imageExtensions.has(filePath.slice(dot).toLowerCase());
}

function unquoteYamlScalar(value: string): string {
  const trimmed = value.trim();
  const isDouble = trimmed.startsWith('"') && trimmed.endsWith('"');
  const isSingle = trimmed.startsWith("'") && trimmed.endsWith("'");
  return trimmed.length >= 2 && (isDouble || isSingle) ? trimmed.slice(1, -1) : trimmed;
}

function parseFrontmatterLine(line: string): FrontmatterEntry | null {
  const trimmed = line.trim();
  const colon = trimmed.indexOf(":");
  if (trimmed === "" || trimmed.startsWith("#") || colon <= 0) {
    return null;
  }
  const term = trimmed.slice(0, colon).trim();
  const description = unquoteYamlScalar(trimmed.slice(colon + 1));
  return term !== "" && description !== "" ? { description, term } : null;
}

function parseFrontmatterEntries(raw: string | undefined): readonly FrontmatterEntry[] {
  if (raw === undefined) {
    return [];
  }
  return raw
    .split(/\r?\n/u)
    .map((line) => parseFrontmatterLine(line))
    .filter((entry): entry is FrontmatterEntry => entry !== null);
}

export { isMarkdownPath, isRasterImagePath, parseFrontmatterEntries };
