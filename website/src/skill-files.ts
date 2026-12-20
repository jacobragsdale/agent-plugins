import type { EditorLanguage } from "@basis/ui/editor";
import { splitFrontmatter } from "@basis/ui/markdown";

export function fileExtension(path: string): string {
  const base = path.split("/").pop() ?? "";
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return "";
  return base.slice(dot + 1).toLowerCase();
}

export function detectLanguage(path: string): EditorLanguage {
  switch (fileExtension(path)) {
    case "md":
    case "markdown":
      return "markdown";
    case "json":
      return "json";
    case "py":
      return "python";
    case "sh":
    case "bash":
    case "zsh":
      return "shell";
    case "ps1":
      return "powershell";
    case "sql":
      return "sql";
    case "yml":
    case "yaml":
      return "yaml";
    default:
      return "plaintext";
  }
}

export function stripMarkdownFrontmatter(content: string): string {
  const { frontmatter, body } = splitFrontmatter(content);
  if (frontmatter === undefined) return content;
  const firstLine = frontmatter
    .split(/\r?\n/u)
    .map((line) => line.trim())
    .find((line) => line.length > 0 && !line.startsWith("#"));
  if (firstLine === undefined || /^[A-Za-z_][A-Za-z0-9_.-]*\s*:/u.test(firstLine)) {
    return body;
  }
  return content;
}
