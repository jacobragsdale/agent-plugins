# Rust maintenance pass

The goal is to make the most consequential changes easy to review while preserving the deployed V2 client and installer contracts. Keep the six workspace members, including the server. Do not change authentication schemes, the migration history, client paths, signing, release version or package formats.

## Plan

1. Restore the clean-checkout build. Reproduce the desktop dependency build-policy failure and portal pnpm hook mismatch. Use an explicit decision for the individual dependency, consistent frozen installs, and the pinned Basis UI input. Keep verification, browser tests and Windows packaging enabled.
2. Characterize publishing before editing it. Cover repeat publishes, conflicts, dry runs, approval, expected live revision, concurrent publishes and repository ownership. Preserve exact responses and the distinction between a preview and an actual retry.
3. Simplify publishing. Share a single decision for the repeated version, revocation, repository and ordering checks. Run it before storing any archive and again on fresh rows under the namespace lock. Keep uploads and archive inspection outside the transaction. Separate preparing a publish, recording it, and post-commit notification. Keep audit and visibility writes atomic, the dry-run rollback intact and the order of checks explicit. Group operations by their real responsibility when it improves navigation.
4. Make stable API shapes easier to change. Use typed serialization for selected hand-built responses such as health and identity. Check names, nulls and omission rules against the V2 contract. Preserve open-ended JSON where the shape genuinely varies.
5. Remove confirmed duplication and stale post-port references. Review direct dependencies and features, measure release binary sizes and expose those sizes in CI. Keep the current performance and packaging defaults unless measurements justify a change. Favor smaller changes over adding layers or moving files to hit a line count.
6. Run the workspace gates, Linux Kerberos tests with disposable PostgreSQL, the portal and desktop checks, the legacy V2 HTTP comparison when available, and a release image smoke. Push to main and follow all four GitHub jobs through completion. Diagnose and fix failures without weakening any checks.

## Acceptance

A clean clone needs no machine-local pnpm settings. Existing users retain their CLI and desktop upgrade paths. Tests distinguish preview, retry and conflicting writes. The owner of each publishing decision is clear. The same deployed API contracts, database and artifact layout continue to work. The final GitHub run passes on Linux and Windows.

## Review decisions

- Reproduce both pnpm failures in a fresh checkout. Use the locked prebuilt watcher and run the portal’s installed Playwright and Vite+ tools directly after the frozen install. Keep the Basis-managed configuration and separate pnpm versions intact.
- Give publish preparation a type. A committed retry of an identical, unpurged version returns 200, a new version returns 201 and a Location header, and previewing a reused version returns 409. Check the expected live version only under the namespace lock, after ownership and before downgrade checks. Preserve repository publish behavior and first publication to the official namespace.
- Reuse access rules when showing pending reviews. Keep the transaction-local lookup for uncommitted visibility changes. Preserve existing deprecation metadata, archive paths and post-commit notification timing.
- Preserve explicit null fields in identity responses and leave the PostgreSQL JSON projection for the installed app intact. Verify both pinned OpenAPI files remain unchanged.
- Report release sizes from CI. Remove confirmed unused runtime dependencies. Keep the archive codecs for compatibility with existing packages, the deployed environment variable names and the Windows installer layout.
- Use the native contract, migration, integration and concurrency tests as the permanent gate. Compare with the independent pre-port HTTP suite where available. This pass needs no schema changes. If a regression appears, revert the affected commit and redeploy the previous image with the same data.

## Where to make changes

- `server/src/publish/service.rs` owns the package and skill entry points, file comparisons and shared row lookups. Its `commit.rs` prepares the input, runs the same checks before upload and under the lock, and writes the transaction. `lifecycle.rs` handles changes to existing releases. `review.rs` handles the approval queue and decisions.
- `server/src/access` owns visibility, review eligibility and 30-day active counts. The review queue loads rules once for all packages. Publishing checks visibility within the transaction so it sees a change made by that request.
- `server/src/host.rs` defines the health and identity response types. The integration suite checks the health payload, identity counters and explicit nulls.
- The current Basis UI pin can generate two different import orders in the screenshot tool. CI restores the order in the locked archive before packing. Remove that step when updating to a reproducible Basis UI build. Keep the frozen install and verify a cache miss when changing the pin.
