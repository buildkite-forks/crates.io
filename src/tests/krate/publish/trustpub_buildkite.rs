use crate::builders::{CrateBuilder, PublishBuilder};
use crate::util::buildkite::*;
use crate::util::{MockTokenUser, RequestHelper, TestApp};
use crates_io_trustpub::buildkite::BUILDKITE_ISSUER_URL;
use crates_io_trustpub::keystore::MockOidcKeyStore;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn full_flow() {
    let (app, client, owner, bootstrap) = TestApp::full()
        .with_config(|config| config.trustpub_audience = AUDIENCE.into())
        .with_oidc_keystore(BUILDKITE_ISSUER_URL, MockOidcKeyStore::with_test_key())
        .with_token()
        .await;
    let first = bootstrap
        .publish_crate(PublishBuilder::new("foo", "1.0.0"))
        .await;
    assert_eq!(first.status(), 200);
    CrateBuilder::new("bar", owner.as_model().id)
        .expect_build(&mut app.db_conn().await)
        .await;
    let created = owner.post::<()>(CONFIGS, registration("release")).await;
    assert_eq!(created.status(), 200);
    let settings = json!({"crate": {"trustpub_only": true}});
    let updated = owner
        .patch::<()>("/api/v1/crates/foo", settings.to_string())
        .await;
    assert_eq!(updated.status(), 200);
    let manual = bootstrap
        .publish_crate(PublishBuilder::new("foo", "1.1.0"))
        .await;
    assert_eq!(manual.status(), 403);
    let mut job = claims();
    let body = exchange(&job);
    let response = client.post::<()>(TOKENS, body.clone()).await;
    assert_eq!(response.status(), 200);
    let replay = client.post::<()>(TOKENS, body).await;
    assert_eq!(replay.status(), 400);
    assert!(replay.text().contains("JWT has already been used"));
    let token = response.json()["token"].as_str().unwrap().to_owned();
    let publisher = MockTokenUser::with_auth_header(token, app.clone());
    let unrelated = publisher
        .publish_crate(PublishBuilder::new("bar", "1.1.0"))
        .await;
    assert_eq!(unrelated.status(), 403);
    assert!(unrelated.text().contains("not valid for crate `bar`"));
    let invite = publisher
        .put::<()>("/api/v1/crates/foo/owners", r#"{"users":["other"]}"#)
        .await;
    assert_eq!(invite.status(), 403);
    assert!(invite.text().contains("authentication failed"));
    // Removing the grant blocks new exchanges but does not revoke the issued token.
    let delete = format!("{CONFIGS}/{}", created.json()["buildkite_config"]["id"]);
    assert_eq!(owner.delete::<()>(&delete).await.status(), 204);
    job["jti"] = json!("job-token-2");
    let denied = client.post::<()>(TOKENS, exchange(&job)).await;
    assert_eq!(denied.status(), 400);
    assert!(denied.text().contains("No Trusted Publishing config"));
    let publish = publisher
        .publish_crate(PublishBuilder::new("foo", "1.1.0"))
        .await;
    assert_eq!(publish.status(), 200);
    let version = client.get::<()>("/api/v1/crates/foo/1.1.0").await.json();
    assert_eq!(
        version["version"]["trustpub_data"],
        json!({
            "provider": "buildkite", "job_id": job["job_id"], "build_id": job["build_id"], "sha": job["build_commit"]
        })
    );
    assert_eq!(publisher.delete::<()>(TOKENS).await.status(), 204);
    let revoked = publisher
        .publish_crate(PublishBuilder::new("foo", "1.2.0"))
        .await;
    assert_eq!(revoked.status(), 403);
}
