/* A skill picked as a folder or a .zip on /publish: the files a folder holds, where SKILL.md sits, and the paths
 * each file is published at. Pure, apart from reading a dropped folder through the browser's entry API. */

import { isJunk } from "./format.ts";

/** One file of a picked folder, at its path inside that folder (the folder's own name removed). */
interface FolderFile {
  readonly path: string;
  readonly file: File;
}

type SkillUpload =
  | { readonly kind: "folder"; readonly folder: string; readonly files: readonly FolderFile[] }
  | { readonly kind: "zip"; readonly file: File };

/** SKILL.md first, then every other file by its path. */
function sortKey(path: string): string {
  return path === "SKILL.md" ? "" : path;
}

/** The folder's files without junk such as `.DS_Store`, `.git/` and `__pycache__/`, from paths that start with the
 * picked folder's name, as `webkitRelativePath` gives them: the folder's name and its files. */
function folderUpload(entries: readonly FolderFile[]): SkillUpload | null {
  const folder = entries[0]?.path.split("/")[0] ?? "";
  const files = entries
    .map(({ file, path }) => ({ file, path: path.split("/").slice(1).join("/") }))
    .filter(({ path }) => path !== "" && !isJunk(path))
    .toSorted((left, right) => sortKey(left.path).localeCompare(sortKey(right.path)));
  return files.length === 0 ? null : { files, folder, kind: "folder" };
}

/** The folder's SKILL.md: the one at its top, else the first under `skills/NAME/`. */
function skillMdOf(files: readonly FolderFile[]): FolderFile | undefined {
  return (
    files.find(({ path }) => path === "SKILL.md") ??
    files.find(({ path }) => /^skills\/[^/]+\/SKILL\.md$/u.test(path))
  );
}

/** Where each file is published: a folder with SKILL.md at its top is one skill, under `skills/SLUG/`; any other
 * folder is already a package's layout, as `skills/NAME/SKILL.md` and `agent-plugins.json`, and keeps its paths. */
function publishedPaths(files: readonly FolderFile[], slug: string): string[] {
  const oneSkill = files.some(({ path }) => path === "SKILL.md");
  return files.map(({ path }) => (oneSkill ? `skills/${slug}/${path}` : path));
}

function totalBytes(upload: SkillUpload): number {
  return upload.kind === "zip"
    ? upload.file.size
    : upload.files.reduce((sum, { file }) => sum + file.size, 0);
}

declare global {
  interface DataTransferItem {
    /** Chrome and Edge, the only browsers basis-ui serves; TypeScript's DOM types do not have it yet. */
    getAsFileSystemHandle?: () => Promise<FileSystemHandle | null>;
  }
}

/** Every file under a dropped folder, at its path from the folder's parent, as `webkitRelativePath` gives it. */
async function readHandle(handle: FileSystemHandle, prefix: string): Promise<FolderFile[]> {
  const path = prefix === "" ? handle.name : `${prefix}/${handle.name}`;
  if (handle instanceof FileSystemFileHandle) {
    return [{ file: await handle.getFile(), path }];
  }
  if (!(handle instanceof FileSystemDirectoryHandle)) {
    return [];
  }
  const children = await Array.fromAsync(handle.values());
  const nested = await Promise.all(children.map(async (child) => readHandle(child, path)));
  return nested.flat();
}

/** What was dropped: a folder, read whole, or a .zip; null for anything else, such as loose files. */
async function droppedUpload(items: DataTransferItemList): Promise<SkillUpload | null> {
  const handle = (await items[0]?.getAsFileSystemHandle?.()) ?? null;
  if (handle instanceof FileSystemDirectoryHandle) {
    return folderUpload(await readHandle(handle, ""));
  }
  if (handle instanceof FileSystemFileHandle && handle.name.toLowerCase().endsWith(".zip")) {
    return { file: await handle.getFile(), kind: "zip" };
  }
  return null;
}

export { droppedUpload, folderUpload, publishedPaths, skillMdOf, totalBytes };
export type { FolderFile, SkillUpload };
