import { ApiError } from "@basis/ui";
import { act, cleanup, render, screen } from "@basis/ui/testing";
import { afterEach, describe, expect, it, vi } from "vite-plus/test";
import { LoadError, RefreshButton } from "#components/feedback.tsx";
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

describe("something that didn't load", () => {
  const show = (error: unknown) => {
    const again = vi.fn();
    render(<LoadError title="Plugin unavailable" error={error} onRetry={again} />);
    return again;
  };
  it("gives the server's reason and tries again", () => {
    const again = show(new ApiError(503, { title: "The database is unavailable." }, "503"));
    expect(screen.getByRole("alert").textContent).toMatch(/The database is unavailable\./);
    act(() => screen.getByRole("button", { name: "Try again" }).click());
    expect(again).toHaveBeenCalledTimes(1);
  });
  it("offers no second try for what isn't there or isn't allowed", () => {
    show(new ApiError(404, { title: "Plugin not found." }, "404"));
    expect(screen.getByRole("alert").textContent).toMatch(/Plugin not found\./);
    expect(screen.queryByRole("button")).toBeNull();
  });
  it("speaks of the connection when there was no answer", () => {
    show(null);
    expect(screen.getByRole("alert").textContent).toMatch(/Check your connection/);
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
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
