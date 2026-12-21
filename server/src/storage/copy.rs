//! `copy-archives`: copy every retained archive between stores, for cutover and rollback.
//! PostgreSQL decides what exists. Archives are copied byte for byte to their recorded
//! `StoragePath`, checked for size and SHA-256 at both ends, and never regenerated or
//! overwritten. A rerun skips verified copies, so an interrupted copy resumes.

use super::Store;
use crate::Result;
use agent_plugins_package::hash::sha256_hex;
use sqlx::PgPool;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Retained archives the target already holds with the recorded bytes.
    pub present: usize,
    /// Retained archives copied, or to be copied in a dry run.
    pub copied: usize,
    /// Purged archives removed from the target, or to be removed in a dry run.
    pub erased: usize,
    /// Retained archives with no valid copy in the source (absent or corrupt).
    pub missing: usize,
    /// Retained archives the target holds with different bytes. Never overwritten.
    pub conflicts: usize,
    /// Requests a store refused or could not answer.
    pub failed: usize,
    /// Purged archives the source still holds: an earlier purge did not finish.
    pub purged_in_source: usize,
}

impl Summary {
    /// Safe to cut over: every retained archive is verified in the target.
    pub fn clean(&self) -> bool {
        self.missing == 0 && self.conflicts == 0 && self.failed == 0
    }
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "present {}, copied {}, erased {}, missing {}, conflicts {}, failed {}, purged still in source {}",
            self.present,
            self.copied,
            self.erased,
            self.missing,
            self.conflicts,
            self.failed,
            self.purged_in_source
        )
    }
}

type Row = (String, String, String, String, String, i64, bool);

/// Without `apply` nothing is written or deleted. Report lines go to stdout.
pub async fn copy_archives(
    db: &PgPool,
    source: &Store,
    target: &Store,
    apply: bool,
) -> Result<Summary> {
    let rows: Vec<Row> = sqlx::query_as(
        r#"SELECT p."Namespace", p."PackageId", v."Version", v."StoragePath",
                  v."ArchiveDigest", v."SizeBytes", v."PurgedAt" IS NOT NULL
           FROM "PackageVersions" v JOIN "Packages" p ON p."Id" = v."PackageId"
           ORDER BY p."Namespace", p."PackageId", v."Id""#,
    )
    .fetch_all(db)
    .await?;
    let mut summary = Summary::default();
    let (copy, erase) = if apply {
        ("copied", "erased")
    } else {
        ("would copy", "would erase")
    };
    for (ns, id, version, path, digest, size, purged) in rows {
        let report = |action: &str, detail: &str| {
            println!("{action:<12} {ns}/{id} {version}  {path}  {detail}");
        };
        let recorded = |bytes: &[u8]| {
            i64::try_from(bytes.len()) == Ok(size)
                && sha256_hex(bytes).eq_ignore_ascii_case(&digest)
        };
        if purged {
            match target.get(&path).await {
                Ok(_) if !apply => {
                    summary.erased += 1;
                    report(erase, "purged version");
                }
                Ok(_) => match target.delete(&path).await {
                    Ok(()) => {
                        summary.erased += 1;
                        report(erase, "purged version");
                    }
                    Err(err) => {
                        summary.failed += 1;
                        report("failed", &format!("erasing from target: {}", err.title));
                    }
                },
                Err(err) if err.status == 404 => {}
                Err(err) => {
                    summary.failed += 1;
                    report("failed", &format!("checking target: {}", err.title));
                }
            }
            match source.get(&path).await {
                Ok(_) => {
                    summary.purged_in_source += 1;
                    report("warning", "purged version is still in the source store");
                }
                Err(err) if err.status == 404 => {}
                Err(err) => {
                    summary.failed += 1;
                    report("failed", &format!("checking source: {}", err.title));
                }
            }
            continue;
        }
        match target.get(&path).await {
            Ok(bytes) if recorded(&bytes) => {
                summary.present += 1;
                continue;
            }
            Ok(_) => {
                summary.conflicts += 1;
                report("conflict", "target holds different bytes; left unchanged");
                continue;
            }
            Err(err) if err.status == 404 => {}
            Err(err) => {
                summary.failed += 1;
                report("failed", &format!("checking target: {}", err.title));
                continue;
            }
        }
        let bytes = match source.get(&path).await {
            Ok(bytes) if recorded(&bytes) => bytes,
            Ok(_) => {
                summary.missing += 1;
                report(
                    "corrupt",
                    "source bytes do not match the recorded size and SHA-256",
                );
                continue;
            }
            Err(err) if err.status == 404 => {
                summary.missing += 1;
                report("missing", "not in the source store");
                continue;
            }
            Err(err) => {
                summary.failed += 1;
                report("failed", &format!("reading source: {}", err.title));
                continue;
            }
        };
        if !apply {
            summary.copied += 1;
            report(copy, "");
            continue;
        }
        // A conflict here means another writer got there first: the read-back decides.
        if let Err(err) = target.put(&path, bytes).await {
            if err.status != 409 {
                summary.failed += 1;
                report("failed", &format!("writing target: {}", err.title));
                continue;
            }
        }
        match target.get(&path).await {
            Ok(stored) if recorded(&stored) => {
                summary.copied += 1;
                report(copy, "verified");
            }
            Ok(_) => {
                summary.conflicts += 1;
                report("conflict", "target holds different bytes; left unchanged");
            }
            Err(err) => {
                summary.failed += 1;
                report("failed", &format!("verifying target: {}", err.title));
            }
        }
    }
    Ok(summary)
}
