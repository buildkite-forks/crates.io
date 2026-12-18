use crate::builders::{CrateBuilder, PublishBuilder};
use crate::util::{MockTokenUser, RequestHelper, TestApp};
use crates_io_database::models::token::{CrateScope, EndpointScope};
use crates_io_trustpub::buildkite::BUILDKITE_ISSUER_URL;
use crates_io_trustpub::keystore::MockOidcKeyStore;
use crates_io_trustpub::test_keys::encode_for_testing;
use jiff::Timestamp;
use serde_json::{Value, json};

const CONFIGS: &str = "/api/v1/trusted_publishing/buildkite_configs";
const TOKENS: &str = "/api/v1/trusted_publishing/tokens";
const ORG: &str = "0184990a-477b-4fa8-9968-496074483cee";
const PIPELINE: &str = "0184990a-4782-42b5-afc1-16715b10b8ff";
const AUDIENCE: &str = "registry.example.com";

/// Request the owner sends before the first exchange.
fn registration(step: &str) -> String {
    json!({"buildkite_config": {
        "crate": "foo", "organization_id": ORG, "pipeline_id": PIPELINE, "step_key": step
    }})
    .to_string()
}

/// A synthetic job with a custom subject, independent of the release step.
fn claims() -> Value {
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
fn exchange(claims: &Value) -> String {
    json!({"jwt": encode_for_testing(claims).unwrap()}).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn disabled_by_default() {
    use crates_io_database::models::trustpub::NewBuildkiteConfig;
    use crates_io_database::schema::trustpub_configs_buildkite as configs;
    use diesel_async::RunQueryDsl;

    let (app, client, owner) = TestApp::full().with_user().await;
    let krate = CrateBuilder::new("foo", owner.as_model().id)
        .expect_build(&mut app.db_conn().await)
        .await;
    assert_eq!(
        owner
            .post::<()>(CONFIGS, registration("release"))
            .await
            .status(),
        404
    );
    let response = client.post::<()>(TOKENS, exchange(&claims())).await;
    assert_eq!(response.status(), 400);
    assert!(response.text().contains("Unsupported JWT issuer"));

    // Owners can still revoke a grant made before the provider was disabled.
    let id = diesel::insert_into(configs::table)
        .values(NewBuildkiteConfig {
            crate_id: krate.id,
            organization_id: ORG.parse().unwrap(),
            pipeline_id: PIPELINE.parse().unwrap(),
            step_key: "release".into(),
        })
        .returning(configs::id)
        .get_result::<i64>(&mut app.db_conn().await)
        .await
        .unwrap();
    let list = owner.get::<()>(&format!("{CONFIGS}?crate=foo")).await;
    assert_eq!(list.json()["buildkite_configs"][0]["id"], id);
    assert_eq!(
        owner
            .delete::<()>(&format!("{CONFIGS}/{id}"))
            .await
            .status(),
        204
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn owner_registration() {
    let (app, _, owner, scoped) = TestApp::full()
        .with_oidc_keystore(BUILDKITE_ISSUER_URL, MockOidcKeyStore::with_test_key())
        .with_scoped_token(
            Some(vec![CrateScope::try_from("foo").unwrap()]),
            Some(vec![EndpointScope::TrustedPublishing]),
        )
        .await;
    let stranger = app.db_new_user("stranger").await;
    assert_eq!(
        scoped
            .post::<()>(CONFIGS, registration("release"))
            .await
            .status(),
        404
    );
    CrateBuilder::new("foo", owner.as_model().id)
        .expect_build(&mut app.db_conn().await)
        .await;
    for step in ["", " ", "release\n", ORG, &PIPELINE.to_uppercase()] {
        assert_eq!(
            owner.post::<()>(CONFIGS, registration(step)).await.status(),
            400
        );
    }
    assert_eq!(
        stranger
            .post::<()>(CONFIGS, registration("release"))
            .await
            .status(),
        400
    );
    let created = scoped.post::<()>(CONFIGS, registration("release")).await;
    assert_eq!(created.status(), 200);
    let config = &created.json()["buildkite_config"];
    assert_eq!(config["organization_id"], ORG);
    assert_eq!(config["pipeline_id"], PIPELINE);
    assert_eq!(config["step_key"], "release");
    let list = format!("{CONFIGS}?crate=foo");
    let delete = format!("{CONFIGS}/{}", config["id"]);
    let legacy = owner.db_new_token("legacy").await;
    let wrong_crate = owner
        .db_new_scoped_token(
            "bar",
            Some(vec![CrateScope::try_from("bar").unwrap()]),
            Some(vec![EndpointScope::TrustedPublishing]),
            None,
        )
        .await;
    let publish_only = owner
        .db_new_scoped_token(
            "publish",
            None,
            Some(vec![EndpointScope::PublishUpdate]),
            None,
        )
        .await;
    for token in [legacy, wrong_crate, publish_only] {
        let response = token.post::<()>(CONFIGS, registration("other")).await;
        assert_eq!(response.status(), 403);
        assert_eq!(token.get::<()>(&list).await.status(), 403);
        assert_eq!(token.delete::<()>(&delete).await.status(), 403);
    }
    assert_eq!(stranger.get::<()>(&list).await.status(), 400);
    assert_eq!(stranger.delete::<()>(&delete).await.status(), 400);
    assert_eq!(
        scoped.get::<()>(&list).await.json()["buildkite_configs"],
        json!([config])
    );
    assert_eq!(
        owner
            .post::<()>(CONFIGS, registration("release"))
            .await
            .status(),
        409
    );
    for step in ["release:one", "release-two", "release_3", "Release"] {
        assert_eq!(
            owner.post::<()>(CONFIGS, registration(step)).await.status(),
            200
        );
    }
    assert_eq!(
        owner
            .post::<()>(CONFIGS, registration("extra"))
            .await
            .status(),
        409
    );
    assert_eq!(scoped.delete::<()>(&delete).await.status(), 204);
    assert_eq!(
        owner.get::<()>(&list).await.json()["buildkite_configs"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let emails = app.emails_snapshot().await;
    assert!(
        emails.contains("Buildkite") && emails.contains(PIPELINE) && emails.contains("removed")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_require_verified_email() {
    use crates_io_database::schema::emails;
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;

    let (app, _, owner) = TestApp::full()
        .with_oidc_keystore(BUILDKITE_ISSUER_URL, MockOidcKeyStore::with_test_key())
        .with_user()
        .await;
    let mut conn = app.db_conn().await;
    let id = owner.as_model().id;
    CrateBuilder::new("foo", id).expect_build(&mut conn).await;
    let saved = owner.post::<()>(CONFIGS, registration("release")).await;
    assert_eq!(saved.status(), 200);
    let delete = format!("{CONFIGS}/{}", saved.json()["buildkite_config"]["id"]);
    diesel::update(emails::table.filter(emails::user_id.eq(id)))
        .set(emails::verified.eq(false))
        .execute(&mut conn)
        .await
        .unwrap();
    let create = owner.post::<()>(CONFIGS, registration("other")).await;
    assert_eq!(create.status(), 403);
    assert_eq!(owner.delete::<()>(&delete).await.status(), 403);
}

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
    let delete = format!("{CONFIGS}/{}", created.json()["buildkite_config"]["id"]);
    assert_eq!(owner.delete::<()>(&delete).await.status(), 204);
    job["jti"] = json!("job-token-2");
    assert_eq!(
        client.post::<()>(TOKENS, exchange(&job)).await.status(),
        400
    );
}
