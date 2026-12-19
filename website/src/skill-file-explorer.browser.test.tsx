import "./styles.css";
import { act, cleanup, render, screen } from "@basis/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vite-plus/test";
import { keys } from "#api/client.ts";
import {
  detectLanguage,
  fileExtension,
  SkillFileExplorer,
  stripMarkdownFrontmatter,
} from "#components/skill-file-explorer.tsx";

afterEach(cleanup);

it("shows JSON source when switching from SKILL.md without resizing the preview", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  const pkg = ["official", "review", "1.0.0"] as const;
  const files = [
    { path: "SKILL.md", text: "# Review" },
    { path: "agent-plugins.json", text: '{\n  "name": "example-skill"\n}' },
  ];
  client.setQueryData(
    keys.files(...pkg),
    files.map(({ path, text }) => ({ path, size: text.length })),
  );
  for (const { path, text } of files) client.setQueryData(keys.file(...pkg, path), text);
  const { container } = render(
    <QueryClientProvider client={client}>
      <SkillFileExplorer ns={pkg[0]} pkg={pkg[1]} version={pkg[2]} />
    </QueryClientProvider>,
  );
  const height = container.getBoundingClientRect().height;
  act(() => screen.getByRole("button", { name: /agent-plugins.json/ }).click());
  await vi.waitFor(
    () => {
      const editor = container.querySelector('[data-slot="code-editor"]');
      expect(editor?.getBoundingClientRect().height).toBeGreaterThan(100);
      expect(editor?.textContent).toContain("example-skill");
    },
    { timeout: 5000 },
  );
  expect(container.getBoundingClientRect().height).toBe(height);
});

it("renders authenticated image Blobs and binary download UI cleanly", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  const pkg = ["official", "assets", "1.0.0"] as const;
  client.setQueryData(keys.files(...pkg), [
    { path: "logo.png", size: 68 },
    { path: "module.wasm", size: 128 },
  ]);
  const pngBytes = Uint8Array.from(
    atob(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
    ),
    (c) => c.charCodeAt(0),
  );
  client.setQueryData(keys.file(...pkg, "logo.png"), {
    kind: "image",
    blob: new Blob([pngBytes], { type: "image/png" }),
    contentType: "image/png",
  });
  client.setQueryData(keys.file(...pkg, "module.wasm"), {
    kind: "binary",
    blob: new Blob([new Uint8Array([0, 97, 115, 109])], { type: "application/octet-stream" }),
    contentType: "application/octet-stream",
  });

  render(
    <QueryClientProvider client={client}>
      <SkillFileExplorer ns={pkg[0]} pkg={pkg[1]} version={pkg[2]} />
    </QueryClientProvider>,
  );

  await vi.waitFor(() => {
    const img = screen.getByRole("img", { name: "logo.png" });
    expect(img.getAttribute("src")?.startsWith("blob:")).toBe(true);
  });

  act(() => screen.getByRole("button", { name: /module\.wasm/ }).click());
  await vi.waitFor(() => {
    expect(screen.getByText(/binary or too large to preview inline/i)).toBeTruthy();
    expect(screen.getByRole("button", { name: /Download module\.wasm/i })).toBeTruthy();
  });
});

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
