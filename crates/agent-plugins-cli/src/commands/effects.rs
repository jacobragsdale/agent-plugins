//! Request clients with explicit effect boundaries and deadlines for authoring
//! and publishing commands:
//! - [`AuthenticatedRead`] allows only GET requests with a bounded deadline.
//! - [`PreviewUpload`] uploads preview multipart forms with `dryRun=true`.
//! - [`WriteClient`] allows authenticated reads, JSON writes, and release uploads.

use super::parse_json_body;
use crate::error::CliError;
use agent_plugins_core::marketplace::{self, ApiError};
use reqwest::blocking::multipart::Form;
use reqwest::Method;
use serde_json::Value;
use std::time::Duration;

const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// Authenticated read-only marketplace client with an explicit request deadline.
#[derive(Clone, Copy, Debug)]
pub struct AuthenticatedRead {
    timeout: Duration,
}

impl AuthenticatedRead {
    pub fn new(timeout: Option<Duration>) -> Self {
        Self {
            timeout: timeout.unwrap_or(DEFAULT_READ_TIMEOUT),
        }
    }

    pub fn get_json(&self, path: &str) -> Result<Value, CliError> {
        let text = marketplace::request_with_timeout(Method::GET, path, None, self.timeout)?;
        parse_json_body(path, &text)
    }
}

/// Preview-upload client: uploads dry-run previews (`dryRun=true`),
/// never committing a release.
#[derive(Clone, Copy, Debug)]
pub struct PreviewUpload {
    upload_timeout: Duration,
}

impl PreviewUpload {
    pub fn new(timeout: Option<Duration>) -> Self {
        Self {
            upload_timeout: timeout.unwrap_or(DEFAULT_UPLOAD_TIMEOUT),
        }
    }

    /// Uploads a multipart form with `dryRun=true` appended so this guard can never apply a release.
    pub fn upload_preview(&self, path: &str, form: Form) -> Result<(u16, String), ApiError> {
        let guarded = form.text("dryRun", "true");
        marketplace::upload_with_timeout(path, guarded, self.upload_timeout)
    }
}

/// Write-capable marketplace client for approved releases and preference updates.
#[derive(Clone, Copy, Debug)]
pub struct WriteClient {
    read_timeout: Duration,
    upload_timeout: Duration,
}

impl WriteClient {
    pub fn new(timeout: Option<Duration>) -> Self {
        Self {
            read_timeout: timeout.unwrap_or(DEFAULT_READ_TIMEOUT),
            upload_timeout: timeout.unwrap_or(DEFAULT_UPLOAD_TIMEOUT),
        }
    }

    pub fn request_json(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, CliError> {
        let text = marketplace::request_with_timeout(method, path, body, self.read_timeout)?;
        parse_json_body(path, &text)
    }

    pub fn upload(&self, path: &str, form: Form) -> Result<(u16, String), ApiError> {
        marketplace::upload_with_timeout(path, form, self.upload_timeout)
    }
}
