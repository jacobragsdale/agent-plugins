# Azure Blob Storage for package archives

Use a private Azure Blob Storage container for production package archives. PostgreSQL holds package identities,
versions, manifests, digests, permissions, approvals and lifecycle state. The marketplace API checks access before
serving each download. Users and CI jobs need no Azure storage credentials.

New deployments can start with the [Blob configuration](#configuration) below. If another store already holds
archives, follow the [cutover runbook](#cutover) before changing the running server's provider.

## How archives are stored

- **One blob per release.** Each release is a block blob at `<container>/<prefix>/<StoragePath>`, using the
  `PackageVersions.StoragePath` recorded at publish time (usually `namespace/package/version.zip`, sometimes an
  alternate path). Azure blob version IDs play no part in choosing a release.
- **Create-only writes.** Uploads send `If-None-Match: *`, so an existing blob is never replaced. A conflict goes back
  to the publisher, which compares bytes: identical bytes are adopted (a retried publish), different bytes are refused.
  Uploads also send `Content-MD5`, which the service checks, and record the SHA-256 as `x-ms-meta-sha256`.
- **Verified reads.** Reads are bounded at 50 MiB. Downloads are hashed in full against the recorded SHA-256 before the
  API returns 200.
- **Accurate failures.** Only Azure's own `BlobNotFound` counts as a missing archive. A missing container, a denied
  request (`401`/`403`) or a bare `404` from a proxy is reported as a store fault (502), and throttling or server errors
  as unavailable (503). Logs carry Azure's `x-ms-error-code` and `x-ms-request-id`, never credentials.
- **Bounded retries.** Each operation makes at most 3 attempts on `408`, `429`, `5xx` and dropped connections. An
  identity token rejected with `401` is refreshed once.
- **Deletion.** Deletion is idempotent (`BlobNotFound` counts as done) and removes snapshots with the blob. Withdrawing
  a release (yank, revoke) never touches storage. Purging and package deletion do, after the database commit, as before.

## Configuration

This example uses AKS workload identity and a private container named `plugin-archives`. Replace the account URL
and container name with the ones you provisioned.

```ini
Storage__Provider=Blob
Storage__AccountUrl=https://contosomarketplace.blob.core.windows.net
Storage__Container=plugin-archives
Storage__Credential=WorkloadIdentity
```

| Setting | Meaning |
| --- | --- |
| `Storage__Provider` | Set `Blob` explicitly. The account URL alone does not select Azure Blob Storage. |
| `Storage__AccountUrl` | Blob endpoint, for example `https://contosomarketplace.blob.core.windows.net`. No query string: SAS tokens are not supported. |
| `Storage__Container` | The dedicated private container. |
| `Storage__Prefix` | Optional path prefix inside the container. |
| `Storage__Credential` | `WorkloadIdentity`, `ManagedIdentity` or `SharedKey`. Required, so the server never picks one silently. |
| `Storage__ClientId` | Optional. Overrides `AZURE_CLIENT_ID`, for example to select a user-assigned managed identity. |
| `Storage__AccountKey`, `Storage__AccountName` | `SharedKey` only. The account name comes from the URL unless set. |
| `Storage__CreateContainer` | Development only: create the container at startup. Rejected outside Development. |

Incomplete or invalid Blob settings stop the server at startup. Identity credentials require an `https` account URL;
only loopback hosts may use `http`. At startup the server logs the provider and container URL.

Credentials:

- **`WorkloadIdentity`** (preferred on AKS). It uses the variables the workload identity webhook injects:
  `AZURE_CLIENT_ID`, `AZURE_TENANT_ID`, `AZURE_FEDERATED_TOKEN_FILE` and optionally `AZURE_AUTHORITY_HOST`. The
  projected token is read for every exchange, so rotation works. The Entra token request goes through the normal client,
  which honours `HTTPS_PROXY` and `NO_PROXY`.
- **`ManagedIdentity`**. It uses IMDS, or `IDENTITY_ENDPOINT` with `IDENTITY_HEADER` where the platform provides them,
  and never goes through a proxy.
- **`SharedKey`**. For Azurite and development. Corporate accounts often disable Shared Key access.

## Azure prerequisites to confirm at work

1. **Identity and access.** A workload or managed identity with *Storage Blob Data Contributor* scoped to the dedicated
   container. The server reads, creates and deletes blobs and reads container properties for its health check. It never
   creates or lists containers in production.
2. **Network.** The pods can reach the blob endpoint, for example through a private endpoint (add it to `NO_PROXY`) or
   through the corporate proxy. They can also reach Entra, for workload identity. The TLS inspection CA must be in the
   image's system trust store, because the client uses native roots.
3. **Container privacy.** Anonymous access is off and the container is used only by the marketplace.
4. **Erasure versus retention.** An admin purge deletes the current blob and its snapshots. Blob soft delete, blob
   versioning, point-in-time restore, immutability policies, legal holds and backups would all keep purged data, and
   an immutability policy would make the purge fail. Decide which of these the container gets, and record any retention
   window as part of the purge promise, before enabling them.
5. **Scanning and audit.** Check which scanning, quarantine and audit controls the deployment needs. Options include
   Defender for Storage malware scanning and `StorageBlobLogs` diagnostic settings.
6. **Lifecycle rules.** No lifecycle rule may delete archives or move them to the Archive tier, which cannot be read
   without rehydration.

## Local development with Azurite

[Azurite](https://github.com/Azure/Azurite) is Microsoft's open-source Azure Storage emulator. It implements the Blob
REST API, Shared Key signing and the conditional headers used here.

Compose defaults to `Storage__Provider=Disk` with `Storage__LocalPath=/app/data`. To exercise Blob storage locally,
run the stack with Azurite.

```sh
MARKETPLACE_STORAGE=Blob docker compose -f server/compose.yaml up --build
```

Standalone, for tests. In-memory persistence needs an explicit cap, because the default is half of the host's RAM:

```sh
docker run -d --rm --name azurite -p 127.0.0.1:10000:10000 \
  -e AZURITE_ACCOUNTS=marketplace:YXp1cml0ZS1kZXYtb25seS1rZXktbm90LWEtc2VjcmV0 \
  mcr.microsoft.com/azure-storage/azurite:3.38.0 \
  azurite-blob --blobHost 0.0.0.0 --inMemoryPersistence --extentMemoryLimit 256
```

If `mcr.microsoft.com` is blocked, `npx azurite-blob` runs the same emulator from npm.

## Tests

- **Always.** Mocked Azure responses cover workload and managed identity tokens, token caching and refresh, refusal
  mapping and bounded retries. Store contract tests run on disk. Provider selection and configuration rejection are
  tested too.
- **Against Azurite or a real container.** Each `TEST_STORAGE__Key` becomes `Storage__Key`. The store contract
  (create-only writes, concurrent writers, verified downloads, missing archives, idempotent deletion, refusals) and the
  whole PostgreSQL integration suite then run against Blob:

  ```sh
  export TEST_DATABASE_URL=postgres://marketplace:marketplace@127.0.0.1:5432/marketplace
  export TEST_STORAGE__Provider=Blob TEST_STORAGE__AccountUrl=http://127.0.0.1:10000/marketplace \
    TEST_STORAGE__Container=marketplace-test TEST_STORAGE__Credential=SharedKey \
    TEST_STORAGE__AccountKey=YXp1cml0ZS1kZXYtb25seS1rZXktbm90LWEtc2VjcmV0 TEST_STORAGE__CreateContainer=true
  CARGO_BUILD_JOBS=4 cargo test --locked -p agent-plugins-server -- --test-threads=4
  ```

  For a real Azure container, use a disposable container, an identity credential and the `AZURE_*` variables, which
  pass through. Leave `TEST_STORAGE__CreateContainer` unset. Every test writes under its own `test-<uuid>/` prefix and
  the integration tests do not clean up, so give the container a lifecycle rule that expires `test-` blobs, or delete
  it afterwards.
- **CI.** The GitHub server job runs the suite twice: once on disk and once against an Azurite service container.

## Cutover

Check the running server's startup log for the provider and location. Skip the copy if the deployment already uses
the intended Blob container and prefix or has no archives. Older deployments that omit `Storage__Provider` use disk
when `ArtifactKeeper__LocalPath` is set and Artifact Keeper otherwise.

Give `copy-archives` the database connection, the [Blob settings](#configuration) and the existing store's settings.
The `--from` and `--to` flags select the two providers for the copy independently of the running server.

- **Artifact Keeper** deployments use `ArtifactKeeper__BaseUrl`, `ArtifactKeeper__Repository`,
  `ArtifactKeeper__Username`, `ArtifactKeeper__Password` and the existing `ArtifactKeeper__Prefix` (default `marketplace`).
- **Disk** deployments use `Storage__LocalPath` (or the legacy `ArtifactKeeper__LocalPath`). Replace `ArtifactKeeper`
  with `Disk` in the cutover and rollback commands below.

`copy-archives` reads `PackageVersions` from PostgreSQL and copies each retained archive to the same `StoragePath`.
It verifies the size and SHA-256 against the database before and after each copy. It never regenerates, republishes
or overwrites an archive. With `--apply`, it also deletes any purged releases still present in the target store.

```sh
# Dry run (the default): reports what it would copy. Exit 0 only if nothing is missing, conflicting or failing.
marketplace copy-archives --from ArtifactKeeper --to Blob
marketplace copy-archives --from ArtifactKeeper --to Blob --apply
```

1. Run a dry run with the Blob settings in place, then `--apply` while the catalog is live to pre-copy. Reruns skip
   verified copies, so an interrupted copy resumes. Resolve every `missing`, `corrupt`, `conflict` and `failed` line.
   A `warning` line marks a purged archive that the source still holds, which means an earlier purge did not finish:
   delete it from the source to meet the erasure promise.
2. Pause archive mutations: publish, purge and package deletion. The server has no read-only mode, so either scale
   the deployment to zero for the final copy (seconds for a small catalog) or block `POST`, `PUT` and `DELETE` under
   `/api/v2` at the ingress. Then run `--apply` again to pick up changes since the pre-copy. Cutover is blocked unless
   the run exits 0.
3. Set `Storage__Provider=Blob` and restart while writes are paused. Check `/api/health` (`artifactStore: ok`), then
   download a current, an old, a pinned and a restricted package through the marketplace, and confirm that a denied
   user is refused. If anything fails, switch back before allowing writes.
4. Resume writes. Keep the previous store until the rollback window ends and any erasure obligations are settled.

## Rollback

Before writes resume, restore the previous provider settings and restart the server to roll back. After writes
resume, switching back alone would lose new releases and resurrect purged ones. Pause writes as for cutover, then
reconcile the previous store against the current database.

```sh
marketplace copy-archives --from Blob --to ArtifactKeeper            # dry run
marketplace copy-archives --from Blob --to ArtifactKeeper --apply    # copies new releases, erases purged ones
```

With `--apply`, the tool deletes from the target any archive whose version was purged. It never deletes from the
source. Packages deleted outright while on Blob have no database rows left, so their archives can remain in the
previous store as orphans. Remove those separately if erasure requires it. Once the copy succeeds, restore the
previous provider settings, restart the server and repeat the health and download checks before resuming writes.
Rehearse this path in staging before the production cutover.

## Before the production cutover

The store and `copy-archives` are tested against disk and Azurite. Try these on the corporate network first, because
nothing has:

- workload identity or managed identity against real Entra ID;
- RBAC scope, private endpoint, proxy and TLS inspection;
- `copy-archives` with Artifact Keeper as source and as target.

Decide these with the owner:

- soft delete, versioning, immutability and backup on the container, against the promise that a purge erases;
- what replaces any scanning, quarantine or audit that Artifact Keeper did;
- how long to keep the Artifact Keeper repository and its adapter afterwards.
