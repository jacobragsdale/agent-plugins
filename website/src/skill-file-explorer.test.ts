import { expect, it } from "vite-plus/test";
import { detectLanguage, fileExtension, stripMarkdownFrontmatter } from "#skill-files.ts";

it("classifies extensionless files as plaintext and preserves markdown thematic breaks", () => {
  expect(fileExtension("json")).toBe("");
  expect(fileExtension(".md")).toBe("");
  expect(fileExtension("dir.json/README")).toBe("");
  expect(fileExtension("agent-plugins.json")).toBe("json");
  expect(detectLanguage("json")).toBe("plaintext");
  expect(detectLanguage("md")).toBe("plaintext");
  expect(detectLanguage("agent-plugins.json")).toBe("json");

  const withFrontmatter = "---\nname: demo\ndescription: hi\n---\n# Title\n";
  expect(stripMarkdownFrontmatter(withFrontmatter)).toBe("# Title\n");

  const thematicBreak = "---\n\n# Section 1\n\nBody\n\n---\n\n# Section 2\n";
  expect(stripMarkdownFrontmatter(thematicBreak)).toBe(thematicBreak);
});
