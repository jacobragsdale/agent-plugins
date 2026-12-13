/* Local/CI pnpm hook redirecting @basis/ui to the packed basis-ui tarball without polluting website/package.json.
 * Uses a relative specifier so website/pnpm-lock.yaml stays portable across host, CI, and Docker builds.
 * PORT: remove this file and regenerate website/pnpm-lock.yaml once @basis/ui is published to the firm's npm feed. */

const tarball = process.env.BASIS_UI_TARBALL || "../../basis-ui-dist/basis-ui.tgz";

module.exports = {
  hooks: {
    readPackage(pkg) {
      if (pkg.dependencies && pkg.dependencies["@basis/ui"]) {
        pkg.dependencies["@basis/ui"] = `file:${tarball}`;
      }
      if (pkg.devDependencies && pkg.devDependencies["@basis/ui"]) {
        pkg.devDependencies["@basis/ui"] = `file:${tarball}`;
      }
      return pkg;
    }
  }
};
