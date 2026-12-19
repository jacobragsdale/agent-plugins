use super::{invalid, Identity, Team};
use crate::{db, AppState, Result};
use agent_plugins_package::hash::sha256_hex;
use sqlx::PgConnection;

fn split(account: &str) -> (&str, &str) {
    if let Some(parts) = account.rsplit_once('\\') {
        return parts;
    }
    if let Some((user, domain)) = account.split_once('@') {
        return (domain, user);
    }
    ("", account)
}
pub fn canonical(account: &str) -> String {
    let (domain, user) = split(account.trim());
    if domain.is_empty() {
        user.to_lowercase()
    } else {
        format!("{}\\{}", domain.split('.').next().unwrap_or_default(), user).to_lowercase()
    }
}
fn namespace(user: &str) -> String {
    let user = user.to_lowercase();
    let mut name = user
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if name.is_empty() {
        return format!("u-{}", &sha256_hex(user.as_bytes())[..8]);
    }
    if !name.as_bytes()[0].is_ascii_alphabetic() {
        name.insert_str(0, "u-")
    }
    name.truncate(16);
    name.truncate(name.trim_end_matches('-').len());
    if name.len() < 2 {
        name.push_str("-x")
    }
    name
}
fn candidates(user: &str) -> Vec<String> {
    let mut names = vec![];
    for name in [namespace(user), namespace(&format!("u-{user}"))] {
        if name != "official" {
            names.push(name.clone());
        }
        let base = name[..name.len().min(14)].trim_end_matches('-');
        names.extend((2..=9).map(|i| format!("{base}-{i}")));
    }
    names
}
pub async fn user_id(conn: &mut PgConnection, account: &str) -> Result<i32> {
    let key = canonical(account);
    if let Some(id) = sqlx::query_scalar(r#"SELECT "Id" FROM "Users" WHERE "Key"=$1"#)
        .bind(&key)
        .fetch_optional(&mut *conn)
        .await?
    {
        return Ok(id);
    }
    if !key.contains('\\') {
        let ids: Vec<i32> = sqlx::query_scalar(
            r#"SELECT "Id" FROM "Users" WHERE right("Key",length($1))=$1 LIMIT 2"#,
        )
        .bind(format!("\\{key}"))
        .fetch_all(&mut *conn)
        .await?;
        if let [id] = ids.as_slice() {
            return Ok(*id);
        }
    }
    Ok(sqlx::query_scalar(r#"INSERT INTO "Users" ("Key","Account","DisplayName","CreatedAt") VALUES ($1,$2,left($3,120),now()) ON CONFLICT ("Key") DO UPDATE SET "Key"=excluded."Key" RETURNING "Id""#).bind(key).bind(account.trim()).bind(split(account).1).fetch_one(conn).await?)
}

type ExistingUserRow = (i32, Option<String>, Option<String>, Option<String>, bool);
type SignInProfile = (i32, String, Option<String>, Option<String>);

async fn sign_in(
    s: &AppState,
    key: &str,
    account: &str,
    display: &str,
    department: Option<&str>,
    title: Option<&str>,
) -> Result<SignInProfile> {
    let existing: Option<ExistingUserRow> = sqlx::query_as(
        r#"SELECT "Id","Namespace","Department","Title",
                      ("Account"=$2
                       AND "DisplayName"=$3
                       AND ($4::text IS NULL OR "Department" IS NOT DISTINCT FROM $4)
                       AND ($5::text IS NULL OR "Title" IS NOT DISTINCT FROM $5)
                       AND coalesce("LastSeenAt">now()-interval '1 day',false))
               FROM "Users" WHERE "Key"=$1"#,
    )
    .bind(key)
    .bind(account)
    .bind(display)
    .bind(department)
    .bind(title)
    .fetch_optional(&s.db)
    .await?;
    if let Some((id, Some(ns), db_dept, db_title, true)) = existing {
        return Ok((id, ns, db_dept, db_title));
    }
    let mut tx = s.db.begin().await?;
    db::lock(&mut tx, "personal-namespaces").await?;
    let username = split(key).1;
    if key.contains('\\') {
        sqlx::query(r#"UPDATE "Users" SET "Key"=$1 WHERE "Key"=$2 AND NOT EXISTS (SELECT FROM "Users" WHERE "Key"=$1)"#)
            .bind(key).bind(username).execute(&mut *tx).await?;
    }
    let (id, mut ns, db_dept, db_title): (i32, Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            r#"INSERT INTO "Users" ("Key","Account","DisplayName","Department","Title","CreatedAt","LastSeenAt")
               VALUES ($1,$2,$3,$4,$5,now(),now())
               ON CONFLICT ("Key") DO UPDATE SET
                   "Account"=$2,
                   "DisplayName"=$3,
                   "Department"=coalesce($4,"Users"."Department"),
                   "Title"=coalesce($5,"Users"."Title"),
                   "LastSeenAt"=now()
               RETURNING "Id","Namespace","Department","Title""#,
        )
        .bind(key)
        .bind(account)
        .bind(display)
        .bind(department)
        .bind(title)
        .fetch_one(&mut *tx)
        .await?;
    if ns.is_none() {
        ns=sqlx::query_scalar(r#"WITH options AS (SELECT * FROM unnest($1::text[]) WITH ORDINALITY AS n(name,i))
            INSERT INTO "Publishers" ("Namespace","DisplayName","FirstSeenAt","LastPublishedAt","Kind","OwnerUserId")
            SELECT name,$2,now(),'0001-01-01','Personal',$3 FROM options
            WHERE NOT EXISTS(SELECT FROM "Users" WHERE "Namespace"=name)
            AND NOT EXISTS(SELECT FROM "Publishers" WHERE "Namespace"=name)
            AND NOT EXISTS(SELECT FROM "Packages" WHERE "Namespace"=name)
            ORDER BY i LIMIT 1 ON CONFLICT DO NOTHING RETURNING "Namespace""#)
            .bind(candidates(username)).bind(display).bind(id).fetch_optional(&mut *tx).await?;
        sqlx::query(r#"UPDATE "Users" SET "Namespace"=$1 WHERE "Id"=$2"#)
            .bind(&ns)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok((id, ns.unwrap_or_default(), db_dept, db_title))
}
pub(super) async fn person(
    s: &AppState,
    account: &str,
    display: Option<&str>,
    groups: Vec<String>,
    department: Option<&str>,
    title: Option<&str>,
) -> Result<Identity> {
    let account = account.trim();
    let key = canonical(account);
    if split(&key).1.is_empty() || account.chars().count() > 256 {
        return Err(invalid());
    }
    let display_name: String = display
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| split(account).1)
        .chars()
        .take(120)
        .collect();
    let clean_opt = |v: Option<&str>| -> Option<String> {
        v.map(str::trim)
            .filter(|val| !val.is_empty())
            .map(|val| val.chars().take(120).collect())
    };
    let incoming_dept = clean_opt(department);
    let incoming_title = clean_opt(title);
    let (id, namespace, department, title) = sign_in(
        s,
        &key,
        account,
        &display_name,
        incoming_dept.as_deref(),
        incoming_title.as_deref(),
    )
    .await?;
    let configured = |setting| {
        s.config
            .list(setting)
            .iter()
            .map(|v| canonical(v))
            .any(|v| v == key || v == split(&key).1)
    };
    let is_admin = configured("Auth__AdminAccounts")
        || s.config
            .get("Auth__AdminGroup")
            .is_some_and(|g| groups.iter().any(|n| n.eq_ignore_ascii_case(g)));
    let is_blocked = !is_admin
        && sqlx::query_scalar::<_, bool>(
            r#"SELECT EXISTS(SELECT FROM "Blocks" WHERE "UserId"=$1)"#,
        )
        .bind(id)
        .fetch_one(&s.db)
        .await?;
    let namespaces=sqlx::query_scalar(r#"SELECT "Namespace" FROM "Publishers" WHERE "OwnerUserId"=$1 AND "Kind"='Personal' ORDER BY "Namespace"=$2 DESC,"Namespace""#).bind(id).bind(&namespace).fetch_all(&s.db).await?;
    let rows = sqlx::query_as(
        r#"WITH roles AS (
        SELECT "Namespace","Role" FROM "TeamMembers" WHERE "UserId"=$1 UNION ALL
        SELECT "Namespace","Role" FROM "TeamGroupBindings" WHERE lower("Group")=ANY($2))
        SELECT DISTINCT ON ("Namespace") "Namespace","DisplayName","Role"
        FROM roles JOIN "Publishers" USING ("Namespace")
        ORDER BY "Namespace",CASE "Role" WHEN 'Owner' THEN 1 WHEN 'Publisher' THEN 2 ELSE 3 END"#,
    )
    .bind(id)
    .bind(groups.iter().map(|g| g.to_lowercase()).collect::<Vec<_>>())
    .fetch_all(&s.db)
    .await?;
    let mut user = Identity {
        account: account.into(),
        namespace,
        display_name,
        department,
        title,
        user_id: Some(id),
        is_admin,
        is_blocked,
        namespaces,
        groups,
        ..Default::default()
    };
    if is_admin || configured("Auth__OfficialPublishers") {
        user.namespaces.push("official".into());
    }
    Ok(memberships(user, rows))
}
pub(super) async fn machine(s: &AppState, account: String) -> Result<Identity> {
    let readers = s
        .config
        .children("Auth__WorkloadReaders")
        .into_iter()
        .filter(|(_, v)| *v == account)
        .filter_map(|(k, _)| k.split_once("__").map(|p| p.0))
        .collect::<Vec<_>>();
    let rows=sqlx::query_as(r#"SELECT p."Namespace",p."DisplayName",CASE WHEN m."Subject" IS NULL THEN 'Member' ELSE 'Publisher' END
        FROM "Publishers" p LEFT JOIN "NamespacePublishers" m ON m."Namespace"=p."Namespace" AND lower(m."Subject")=lower($1)
        WHERE m."Subject" IS NOT NULL OR (p."Kind"='Team' AND p."Namespace"=ANY($2)) ORDER BY 1"#).bind(&account).bind(readers).fetch_all(&s.db).await?;
    let mut user = Identity {
        display_name: account.clone(),
        account,
        is_machine: true,
        ..Default::default()
    };
    if s.config
        .list("Auth__OfficialPublishers")
        .iter()
        .any(|p| p.eq_ignore_ascii_case(&user.account))
    {
        user.namespaces.push("official".into());
    }
    Ok(memberships(user, rows))
}
fn memberships(mut user: Identity, rows: Vec<(String, String, String)>) -> Identity {
    for (namespace, display_name, role) in rows {
        if matches!(role.as_str(), "Owner" | "Publisher") {
            user.namespaces.push(namespace.clone());
        }
        user.teams.push(Team {
            namespace,
            display_name,
            owner: role == "Owner",
            role,
        });
    }
    user
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_and_namespace_match_legacy() {
        assert_eq!(canonical(" Jane@CORP.EXAMPLE "), canonical("corp\\jane"));
        assert_eq!(namespace("123.A--__B"), "u-123-a-b");
        assert_eq!(namespace("A"), "a-x");
        assert_eq!(candidates("official")[0], "official-2");
    }
}
