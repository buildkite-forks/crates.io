use crate::builders::CrateBuilder;
use crate::util::buildkite::*;
use crate::util::{RequestHelper, TestApp};
use crates_io_trustpub::buildkite::BUILDKITE_ISSUER_URL;
use crates_io_trustpub::keystore::MockOidcKeyStore;
use crates_io_trustpub::test_keys::encode_for_testing;
use jiff::Timestamp;
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread")]
async fn signed_job_must_match_registered_step() {
    let (app, client, owner) = TestApp::full()
        .with_config(|config| config.trustpub_audience = AUDIENCE.into())
        .with_oidc_keystore(BUILDKITE_ISSUER_URL, MockOidcKeyStore::with_test_key())
        .with_user()
        .await;
    CrateBuilder::new("foo", owner.as_model().id)
        .expect_build(&mut app.db_conn().await)
        .await;
    assert_eq!(
        owner
            .post::<()>(CONFIGS, registration("release"))
            .await
            .status(),
        200
    );
    let valid = claims();
    let jwt = encode_for_testing(&valid).unwrap();
    let (payload, _) = jwt.rsplit_once('.').unwrap();
    let forged = json!({"jwt": format!("{payload}.AAAA")});
    assert_eq!(
        client.post::<()>(TOKENS, forged.to_string()).await.status(),
        400
    );
    let now = Timestamp::now().as_second();
    for (field, value) in [
        ("iss", json!("https://agent.buildkite.com.example.com")),
        ("aud", json!("crates.io")),
        ("organization_id", json!(PIPELINE)),
        ("pipeline_id", json!(ORG)),
        ("step_key", json!("Release")),
        ("step_key", json!("")),
        ("step_key", Value::Null),
        ("jti", json!(" ")),
        ("exp", json!(now - 120)),
        ("nbf", json!(now + 120)),
        ("iat", json!(now + 120)),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = value;
        assert_eq!(
            client.post::<()>(TOKENS, exchange(&invalid)).await.status(),
            400,
            "{field}"
        );
    }
    for field in [
        "jti",
        "organization_id",
        "pipeline_id",
        "step_key",
        "job_id",
        "build_id",
        "aud",
        "exp",
        "iat",
        "nbf",
    ] {
        let mut invalid = valid.clone();
        invalid.as_object_mut().unwrap().remove(field);
        assert_eq!(
            client.post::<()>(TOKENS, exchange(&invalid)).await.status(),
            400,
            "{field}"
        );
    }
    // A failed match rolls back the JTI insertion.
    assert_eq!(
        client.post::<()>(TOKENS, exchange(&valid)).await.status(),
        200
    );
}
