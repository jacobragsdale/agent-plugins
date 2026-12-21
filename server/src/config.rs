use crate::{Error, Result};
use sqlx::postgres::PgConnectOptions;
use std::{collections::BTreeMap, str::FromStr};

#[derive(Clone, Default)]
pub struct Config {
    pub development: bool,
    settings: BTreeMap<String, String>,
}

impl Config {
    pub fn from_env() -> Self {
        let mut config = Self::default();
        for (key, val) in std::env::vars_os() {
            let Some(k) = key.to_str() else { continue };
            let key = k.to_ascii_lowercase();
            let section = key.split_once("__").map(|(section, _)| section);
            if matches!(
                section,
                Some(
                    "artifactkeeper"
                        | "auth"
                        | "catalog"
                        | "client"
                        | "connectionstrings"
                        | "database"
                        | "discovery"
                        | "kestrel"
                        | "mcp"
                        | "publishing"
                        | "ratelimits"
                        | "server"
                        | "storage"
                )
            ) || matches!(
                k,
                "ASPNETCORE_ENVIRONMENT"
                    | "DOTNET_ENVIRONMENT"
                    | "MARKETPLACE_LISTEN"
                    | "DATABASE_URL"
                    | "ASPNETCORE_URLS"
                    // Injected by AKS workload identity and managed identity hosts.
                    | "AZURE_AUTHORITY_HOST"
                    | "AZURE_CLIENT_ID"
                    | "AZURE_FEDERATED_TOKEN_FILE"
                    | "AZURE_TENANT_ID"
                    | "IDENTITY_ENDPOINT"
                    | "IDENTITY_HEADER"
            ) {
                config
                    .settings
                    .insert(key, val.to_string_lossy().into_owned());
            }
        }
        config.development = config
            .get("ASPNETCORE_ENVIRONMENT")
            .or_else(|| config.get("DOTNET_ENVIRONMENT"))
            .is_some_and(|env| env.eq_ignore_ascii_case("Development"));
        config
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.settings
            .get(&key.to_ascii_lowercase())
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }
    pub(crate) fn set(&mut self, key: &str, value: &str) {
        self.settings
            .insert(key.to_ascii_lowercase(), value.to_owned());
    }
    pub fn value(&self, key: &str, default: &str) -> String {
        self.get(key).unwrap_or(default).into()
    }
    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key)
            .map_or(default, |v| v.eq_ignore_ascii_case("true") || v == "1")
    }
    pub fn list(&self, key: &str) -> Vec<String> {
        let mut values = vec![];
        if let Some(csv) = self.get(key) {
            values.extend(
                csv.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            );
        }
        values.extend(self.children(key).values().map(|s| s.to_string()));
        values
    }
    pub fn children(&self, key: &str) -> BTreeMap<&str, &str> {
        let prefix = format!("{}__", key.to_ascii_lowercase());
        self.settings
            .iter()
            .filter_map(|(k, v)| k.strip_prefix(&prefix).map(|k| (k, v.as_str())))
            .collect()
    }
    pub fn database(&self) -> Result<PgConnectOptions> {
        let url = self
            .get("ConnectionStrings__Marketplace")
            .or_else(|| self.get("DATABASE_URL"))
            .ok_or_else(|| Error::internal("Configure ConnectionStrings__Marketplace"))?;
        if url.starts_with("postgres") {
            return Ok(PgConnectOptions::from_str(url)?);
        }
        let mut opts = PgConnectOptions::new();
        for pair in url.split(';').filter(|p| !p.trim().is_empty()) {
            let invalid =
                || Error::internal("Unsupported connection string. Use a PostgreSQL URL.");
            let (k, v) = pair.split_once('=').ok_or_else(invalid)?;
            let v = v.trim();
            opts = match k.trim().to_ascii_lowercase().as_str() {
                "host" | "server" => opts.host(v),
                "port" => opts.port(v.parse().map_err(|_| invalid())?),
                "database" => opts.database(v),
                "username" | "user id" => opts.username(v),
                "password" => opts.password(v),
                "ssl mode" | "sslmode" => opts.ssl_mode(v.parse().map_err(|_| invalid())?),
                _ => return Err(invalid()),
            };
        }
        Ok(opts)
    }
    pub(crate) fn validate_directory(&self) -> Result<()> {
        let name = self.get("Auth__LdapMachineAccountName").is_some();
        let password = self.get("Auth__LdapMachineAccountPassword").is_some();
        if name != password {
            return Err(Error::internal(
                "Configure both LDAP machine account settings.",
            ));
        }
        if self.get("Auth__LdapDomain").is_none()
            && (name
                || self.get("Auth__LdapServer").is_some()
                || self.get("Auth__LdapBase").is_some())
        {
            return Err(Error::internal("LDAP requires Auth__LdapDomain."));
        }
        Ok(())
    }
    pub fn negotiate(&self) -> bool {
        self.flag("Auth__EnableNegotiate", !self.development)
    }
}

#[cfg(test)]
impl Config {
    pub(crate) fn extend(&mut self, values: &[(&str, &str)]) {
        self.settings.extend(Self::test(values).settings);
    }
    pub(crate) fn test(values: &[(&str, &str)]) -> Self {
        Self {
            development: true,
            settings: values
                .iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn ldap_requires_complete_configuration() {
        let mut config = Config::test(&[("Auth__LdapServer", "dc.contoso.test")]);
        assert!(config.validate_directory().is_err());
        config.extend(&[("Auth__LdapDomain", "contoso.test")]);
        assert!(config.validate_directory().is_ok());
        config.extend(&[("Auth__LdapMachineAccountName", "example")]);
        assert!(config.validate_directory().is_err());
        config.extend(&[("Auth__LdapMachineAccountPassword", "test-only")]);
        assert!(config.validate_directory().is_ok());
    }
}
