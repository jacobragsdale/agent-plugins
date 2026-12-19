import { act, cleanup, render, screen } from "@basis/ui/testing";
import { afterEach, describe, expect, it, vi } from "vite-plus/test";
import { RefreshButton } from "#components/feedback.tsx";
import { parseSelection } from "#pages/publish.tsx";

afterEach(cleanup);
describe("manual refresh", () => {
  it("prevents duplicate requests and reports an unchanged result", async () => {
    const pending = Promise.withResolvers<{ isError: boolean }>();
    const check = vi.fn(() => pending.promise);
    render(<RefreshButton checks={{ plugins: check }} success="Catalog refreshed" />);
    const button = screen.getByRole("button", { name: "Refresh" });
    act(() => button.click());
    expect(button.hasAttribute("disabled")).toBe(true);
    act(() => button.click());
    expect(check).toHaveBeenCalledTimes(1);
    await act(async () => {
      pending.resolve({ isError: false });
      await pending.promise;
    });
    expect(screen.getByText(/Catalog refreshed/)).toBeTruthy();
    expect(button.hasAttribute("disabled")).toBe(false);
  });
  it("reports failed sections whether a query rejects or resolves with an error", async () => {
    render(
      <RefreshButton
        checks={{
          plugins: async () => ({ isError: false }),
          teams: async () => ({ isError: true }),
          audit: async () => {
            throw new Error("offline");
          },
        }}
      />,
    );
    await act(async () => {
      screen.getByRole("button", { name: "Refresh" }).click();
    });
    expect(screen.getByText(/Couldn’t refresh teams, audit/)).toBeTruthy();
  });
});

function file(path: string): File {
  const item = new File(["sample"], path.split("/").at(-1) ?? "");
  Object.defineProperty(item, "webkitRelativePath", { value: path.includes("/") ? path : "" });
  return item;
}
describe("direct publication", () => {
  it("preserves paths relative to the selected folder", () => {
    const upload = parseSelection([
      file("Release Checks/SKILL.md"),
      file("Release Checks/references/start.md"),
    ]);
    expect(upload.suggestion).toBe("release-checks");
    expect(upload.files?.map((entry) => entry.path)).toEqual(["SKILL.md", "references/start.md"]);
  });
  it("distinguishes a single MCP document, an archive and a loose skill", () => {
    expect(parseSelection([file("service.json")]).suggestion).toBe("service");
    expect(parseSelection([file("reports.zip")]).archive?.name).toBe("reports.zip");
    expect(parseSelection([file("SKILL.md")]).files?.[0]?.path).toBe("SKILL.md");
  });
  it("blocks a missing entry point and common private folder contents", () => {
    expect(() => parseSelection([file("repo/README.md")])).toThrow("SKILL.md");
    expect(() => parseSelection([file("repo/SKILL.md"), file("repo/.env")])).toThrow(
      "clean plugin folder",
    );
  });
});
