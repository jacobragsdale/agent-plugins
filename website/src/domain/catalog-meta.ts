/* Starter-kit recommendation and Git provenance URL helpers for the catalog. */

import type { CatalogBundle, CatalogPackage, CatalogProvenance } from "#api/client.ts";

interface Recommended {
  readonly bundle: CatalogBundle;
  readonly heading: string;
}

function replacementFor(
  item: Pick<CatalogPackage, "deprecated">,
  packages: readonly CatalogPackage[],
): CatalogPackage | null {
  const replacedBy = item.deprecated?.replacedBy ?? null;
  return replacedBy === null
    ? null
    : (packages.find((candidate) => candidate.id === replacedBy) ?? null);
}

function recommended(catalog: {
  readonly bundles: readonly CatalogBundle[];
  readonly starterKits: readonly { readonly teamName: string; readonly bundle: string }[];
  readonly onboardingBundle?: string | null | undefined;
}): Recommended[] {
  const found = (id: string): CatalogBundle | undefined =>
    catalog.bundles.find((bundle) => bundle.id === id);
  const kits = catalog.starterKits.flatMap((kit) => {
    const bundle = found(kit.bundle);
    return bundle === undefined ? [] : [{ bundle, heading: `Recommended for ${kit.teamName}` }];
  });
  const uniqueKits = kits.filter(
    (kit, index) => kits.findIndex((other) => other.bundle.id === kit.bundle.id) === index,
  );
  const onboarding =
    catalog.onboardingBundle === null || catalog.onboardingBundle === undefined
      ? undefined
      : found(catalog.onboardingBundle);
  const welcome =
    onboarding === undefined || uniqueKits.some((kit) => kit.bundle.id === onboarding.id)
      ? []
      : [{ bundle: onboarding, heading: "New here? Start with this" }];
  return [...uniqueKits, ...welcome];
}

function azureFolderUrl(repo: string, branch: string, folder: string): string {
  const query = [
    ...(folder === "" ? [] : [`path=/${encodeURI(folder)}`]),
    ...(branch === "" ? [] : [`version=GB${encodeURIComponent(branch)}`]),
  ];
  return `${repo}?${query.join("&")}`;
}

function gitTreeUrl(repo: string, branch: string, folder: string): string {
  const tree = /\bgitlab\b/iu.test(repo) ? "/-/tree/" : "/tree/";
  const suffix = folder === "" ? "" : `/${encodeURI(folder)}`;
  return `${repo}${tree}${encodeURI(branch === "" ? "HEAD" : branch)}${suffix}`;
}

function repoFolderUrl(
  provenance: Pick<CatalogProvenance, "sourceRepoUrl" | "sourceBranch" | "sourcePath">,
): string | null {
  if (provenance.sourceRepoUrl === null || provenance.sourceRepoUrl === "") {
    return null;
  }
  const repo = provenance.sourceRepoUrl.replace(/\.git$/u, "").replace(/\/+$/u, "");
  const branch = provenance.sourceBranch ?? "";
  const folder = (provenance.sourcePath ?? "").replaceAll(/^\/+|\/+$/gu, "");
  if (branch === "" && folder === "") {
    return repo;
  }
  return repo.includes("/_git/")
    ? azureFolderUrl(repo, branch, folder)
    : gitTreeUrl(repo, branch, folder);
}

export { recommended, replacementFor, repoFolderUrl };
export type { Recommended };
