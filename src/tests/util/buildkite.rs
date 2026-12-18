use crates_io_trustpub::test_keys::encode_for_testing;
use jiff::Timestamp;
use serde_json::{Value, json};

pub const CONFIGS: &str = "/api/v1/trusted_publishing/buildkite_configs";
pub const TOKENS: &str = "/api/v1/trusted_publishing/tokens";
pub const ORG: &str = "0184990a-477b-4fa8-9968-496074483cee";
pub const PIPELINE: &str = "0184990a-4782-42b5-afc1-16715b10b8ff";
pub const AUDIENCE: &str = "registry.example.com";

/// Request the owner sends before the first exchange.
pub fn registration(step: &str) -> String {
    json!({"buildkite_config": {
        "crate": "foo", "organization_id": ORG, "pipeline_id": PIPELINE, "step_key": step
    }})
    .to_string()
}

/// A synthetic job with a custom subject, independent of the release step.
pub fn claims() -> Value {
    let now = Timestamp::now().as_second();
    json!({
        "iss": "https://agent.buildkite.com", "aud": AUDIENCE, "sub": PIPELINE,
        "iat": now, "nbf": now, "exp": now + 300, "jti": "job-token-1",
        "organization_id": ORG, "pipeline_id": PIPELINE, "step_key": "release",
        "organization_slug": "acme", "pipeline_slug": "crate-release",
        "build_id": "019583d7-3737-4e38-af67-f7cc356bd580",
        "job_id": "0184990a-477b-4fa8-9968-496074483cef",
        "build_commit": "76719c2658b5c4423810d655a4624af1b38b7091"
    })
}

/// Use the registry's RSA test key, not a token from a live job.
pub fn exchange(claims: &Value) -> String {
    json!({"jwt": encode_for_testing(claims).unwrap()}).to_string()
}
