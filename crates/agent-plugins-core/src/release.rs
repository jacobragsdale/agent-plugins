//! The signed note published beside a helper download, which lets installed helpers update
//! themselves.
//!
//! `sign-release` writes the note. The signature covers the version, the platform and the file's
//! hash together, so whoever controls the server can neither change the file nor pass an old
//! release off as a new one.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use ring::signature::{Ed25519KeyPair, KeyPair as _, UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};

/// PORT: the company's update key, as `sign-release new-key` prints it. While it is empty,
/// helpers do not update themselves.
const UPDATE_PUBLIC_KEY: &str = "";

/// The key a debug build trusts instead, so tests can sign their own releases. Empty is no key.
#[cfg(debug_assertions)]
const QA_KEY_ENV: &str = "AGENT_PLUGINS_QA_UPDATE_KEY";

pub const NOTE_FILE: &str = "update.json";
pub const WINDOWS: &str = "windows-x64";
pub const LINUX: &str = "linux-x64";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Release {
    pub version: String,
    pub platform: String,
    pub sha256: String,
    signature: String,
}

/// The download folder for this computer, or `None` where no helper is published.
pub fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some(WINDOWS),
        ("linux", "x86_64") => Some(LINUX),
        _ => None,
    }
}

/// The update key of this build, or `None` when it has none.
pub fn update_key() -> Option<String> {
    #[cfg(debug_assertions)]
    if let Ok(key) = std::env::var(QA_KEY_ENV) {
        return (!key.is_empty()).then_some(key);
    }
    (!UPDATE_PUBLIC_KEY.is_empty()).then(|| UPDATE_PUBLIC_KEY.to_string())
}

fn signed_text(version: &str, platform: &str, sha256: &str) -> String {
    format!("agent-plugins release\n{version}\n{platform}\n{sha256}\n")
}

impl Release {
    /// Refuses a note that `key` did not sign, or that is for another platform.
    pub fn verify(&self, key: &str, platform: &str) -> Result<(), String> {
        let key = STANDARD
            .decode(key.trim())
            .map_err(|_| "This build's update key is not valid.".to_string())?;
        let signature = STANDARD.decode(&self.signature).unwrap_or_default();
        let text = signed_text(&self.version, &self.platform, &self.sha256);
        UnparsedPublicKey::new(&ED25519, key)
            .verify(text.as_bytes(), &signature)
            .map_err(|_| "The update's signature is not valid.".to_string())?;
        if self.platform != platform {
            return Err(format!("The update is for {}.", self.platform));
        }
        Ok(())
    }
}

/// The private half of an update key. It belongs on the publisher's own computer: never in a
/// repository, a pipeline log or the marketplace server.
pub struct SigningKey(Ed25519KeyPair);

impl SigningKey {
    /// A new key, and the text to keep it in.
    pub fn generate() -> Result<(Self, String), String> {
        let bytes = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
            .map_err(|_| "Could not create a key.".to_string())?;
        let text = STANDARD.encode(bytes.as_ref());
        Ok((Self::from_text(&text)?, text))
    }

    pub fn from_text(text: &str) -> Result<Self, String> {
        let not_a_key = || "The file does not hold an update key.".to_string();
        let bytes = STANDARD.decode(text.trim()).map_err(|_| not_a_key())?;
        Ed25519KeyPair::from_pkcs8(&bytes)
            .map(Self)
            .map_err(|_| not_a_key())
    }

    /// What goes into `UPDATE_PUBLIC_KEY`.
    pub fn public(&self) -> String {
        STANDARD.encode(self.0.public_key().as_ref())
    }

    pub fn sign(&self, version: &str, platform: &str, helper: &[u8]) -> Release {
        let sha256 = crate::ledger::bytes_digest(helper);
        let signature = self
            .0
            .sign(signed_text(version, platform, &sha256).as_bytes());
        Release {
            version: version.to_string(),
            platform: platform.to_string(),
            sha256,
            signature: STANDARD.encode(signature.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_covers_the_version_platform_and_file() {
        let (key, text) = SigningKey::generate().unwrap();
        let public = SigningKey::from_text(&text).unwrap().public();
        assert_eq!(public, key.public());
        let release = key.sign("3.1.0", WINDOWS, b"helper");
        assert_eq!(release.sha256, crate::ledger::bytes_digest(b"helper"));
        release.verify(&public, WINDOWS).unwrap();
        assert!(release.verify(&public, LINUX).is_err());

        let (other, _) = SigningKey::generate().unwrap();
        assert!(release.verify(&other.public(), WINDOWS).is_err());
        assert!(release.verify("", WINDOWS).is_err());
        for changed in [
            Release {
                version: "9.0.0".into(),
                ..release.clone()
            },
            Release {
                platform: LINUX.into(),
                ..release.clone()
            },
            Release {
                sha256: crate::ledger::bytes_digest(b"other"),
                ..release.clone()
            },
            Release {
                signature: String::new(),
                ..release
            },
        ] {
            assert!(changed.verify(&public, &changed.platform).is_err());
        }
        assert!(SigningKey::from_text("not a key").is_err());
    }
}
