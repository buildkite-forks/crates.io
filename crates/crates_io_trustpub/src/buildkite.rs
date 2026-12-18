use crate::JWT_LEEWAY;
use crate::keystore::OidcKey;
use jiff::Timestamp;
use jiff::fmt::serde::timestamp::second;
use jsonwebtoken::errors::{Error, ErrorKind};
use jsonwebtoken::{Algorithm, Validation};
use uuid::Uuid;

/// Buildkite's hosted OIDC issuer, including for self-hosted agents.
pub const BUILDKITE_ISSUER_URL: &str = "https://agent.buildkite.com";

/// Buildkite reserves hyphenated UUIDs for generated step identifiers.
pub fn valid_step_key(key: &str) -> bool {
    (1..=100).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
        && !(key.len() == 36 && Uuid::parse_str(key).is_ok())
}

/// Signed job identity. The customizable subject and reusable slugs are ignored.
#[derive(Debug, serde::Deserialize)]
pub struct BuildkiteClaims {
    pub aud: String,
    #[serde(with = "second::required")]
    pub iat: Timestamp,
    #[serde(with = "second::required")]
    pub nbf: Timestamp,
    #[serde(with = "second::required")]
    pub exp: Timestamp,
    pub jti: String,
    pub organization_id: Uuid,
    pub pipeline_id: Uuid,
    pub step_key: String,
    pub build_id: Uuid,
    pub job_id: Uuid,
    pub build_commit: String,
}

impl BuildkiteClaims {
    /// Verify the signature, issuer, registry audience and validity window.
    pub fn decode(token: &str, audience: &str, key: &OidcKey) -> Result<Self, Error> {
        if key.algorithm != Algorithm::RS256 {
            return Err(ErrorKind::InvalidAlgorithm.into());
        }
        let mut validation = Validation::new(key.algorithm);
        validation.leeway = JWT_LEEWAY.as_secs() as u64;
        validation.set_required_spec_claims(&["iss", "aud", "exp", "nbf"]);
        validation.set_issuer(&[BUILDKITE_ISSUER_URL]);
        validation.set_audience(&[audience]);
        validation.validate_nbf = true;

        let claims: Self = jsonwebtoken::decode(token, &key.decoding_key, &validation)?.claims;
        if claims.iat > Timestamp::now() + JWT_LEEWAY {
            return Err(ErrorKind::ImmatureSignature.into());
        }
        if claims.jti.trim().is_empty() || claims.step_key.trim().is_empty() {
            return Err(ErrorKind::InvalidToken.into());
        }
        Ok(claims)
    }
}

#[cfg(test)]
mod tests {
    use super::valid_step_key;

    #[test]
    fn step_key_boundaries() {
        for key in [
            "a",
            "Release_1:linux-x86",
            &"a".repeat(32),
            &"z".repeat(36),
            &"a".repeat(100),
        ] {
            assert!(valid_step_key(key), "{key:?}");
        }
        for key in [
            "",
            "release\n",
            "é",
            "a/b",
            "0184990A-477B-4FA8-9968-496074483CEE",
            &"a".repeat(101),
        ] {
            assert!(!valid_step_key(key), "{key:?}");
        }
    }
}
