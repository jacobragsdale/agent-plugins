/* Unit tests for the folder and .zip upload on /publish. */

import { describe, expect, test } from "vite-plus/test";

import { folderUpload, publishedPaths, skillMdOf, totalBytes } from "#domain/skill-upload.ts";

const file = (name: string, text = "x"): File => new File([text], name);

describe("domain/skill-upload", () => {
  test("drops the picked folder's name and junk, and lists SKILL.md first", () => {
    const upload = folderUpload([
      { file: file("SKILL.md"), path: "sql-review/SKILL.md" },
      { file: file(".DS_Store"), path: "sql-review/.DS_Store" },
      { file: file("HEAD"), path: "sql-review/.git/HEAD" },
      { file: file("query.sql", "select 1"), path: "sql-review/examples/query.sql" },
    ]);
    expect(upload?.kind).toBe("folder");
    if (upload?.kind !== "folder") {
      return;
    }
    expect(upload.folder).toBe("sql-review");
    expect(upload.files.map(({ path }) => path)).toEqual(["SKILL.md", "examples/query.sql"]);
    expect(totalBytes(upload)).toBe(9);
  });

  test("is null when the folder holds only junk", () => {
    expect(folderUpload([{ file: file(".DS_Store"), path: "empty/.DS_Store" }])).toBeNull();
  });

  test("publishes a one-skill folder under skills/SLUG and keeps a package's own layout", () => {
    const oneSkill = [
      { file: file("SKILL.md"), path: "SKILL.md" },
      { file: file("run.py"), path: "scripts/run.py" },
    ];
    expect(skillMdOf(oneSkill)?.path).toBe("SKILL.md");
    expect(publishedPaths(oneSkill, "sql-review")).toEqual([
      "skills/sql-review/SKILL.md",
      "skills/sql-review/scripts/run.py",
    ]);

    const packaged = [
      { file: file("agent-plugins.json"), path: "agent-plugins.json" },
      { file: file("SKILL.md"), path: "skills/sql-review/SKILL.md" },
    ];
    expect(skillMdOf(packaged)?.path).toBe("skills/sql-review/SKILL.md");
    expect(publishedPaths(packaged, "ignored")).toEqual([
      "agent-plugins.json",
      "skills/sql-review/SKILL.md",
    ]);
    expect(skillMdOf([{ file: file("README.md"), path: "README.md" }])).toBeUndefined();
  });
});
