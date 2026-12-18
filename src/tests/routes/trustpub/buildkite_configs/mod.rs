use crate::builders::CrateBuilder;
use crate::util::buildkite::*;
use crate::util::{RequestHelper, TestApp};
use crates_io_database::models::token::{CrateScope, EndpointScope};
use crates_io_trustpub::buildkite::BUILDKITE_ISSUER_URL;
use crates_io_trustpub::keystore::MockOidcKeyStore;
use serde_json::json;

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
        list.json()["meta"],
        json!({"total":1,"next_page":null,"provider_enabled":false})
    );
    assert_eq!(
        owner
            .delete::<()>(&format!("{CONFIGS}/{id}"))
            .await
            .status(),
        204
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn registration_requires_existing_crate_and_valid_step() {
    let (app, _, owner) = TestApp::full()
        .with_oidc_keystore(BUILDKITE_ISSUER_URL, MockOidcKeyStore::with_test_key())
        .with_user()
        .await;
    assert_eq!(
        owner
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
}

#[tokio::test(flavor = "multi_thread")]
async fn only_owner_with_correct_scope_can_manage_grants() {
    let (app, _, owner, scoped) = TestApp::full()
        .with_oidc_keystore(BUILDKITE_ISSUER_URL, MockOidcKeyStore::with_test_key())
        .with_scoped_token(
            Some(vec![CrateScope::try_from("foo").unwrap()]),
            Some(vec![EndpointScope::TrustedPublishing]),
        )
        .await;
    let stranger = app.db_new_user("stranger").await;
    CrateBuilder::new("foo", owner.as_model().id)
        .expect_build(&mut app.db_conn().await)
        .await;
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
    let listed = scoped.get::<()>(&list).await.json();
    assert_eq!(listed["buildkite_configs"], json!([config]));
    assert_eq!(
        listed["meta"],
        json!({"total":1,"next_page":null,"provider_enabled":true})
    );
    assert_eq!(scoped.delete::<()>(&delete).await.status(), 204);
    assert_eq!(
        owner.get::<()>(&list).await.json()["buildkite_configs"],
        json!([])
    );
    let emails = app.emails_snapshot().await;
    assert!(
        emails.contains("Buildkite") && emails.contains(PIPELINE) && emails.contains("removed")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_duplicates_and_limits_distinct_grants() {
    let (app, _, owner) = TestApp::full()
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
    assert_eq!(
        owner
            .get::<()>(&format!("{CONFIGS}?crate=foo"))
            .await
            .json()["meta"]["total"],
        5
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
    assert_eq!(
        owner
            .get::<()>(&format!("{CONFIGS}?crate=foo"))
            .await
            .status(),
        200
    );
    assert_eq!(create.status(), 403);
    assert_eq!(owner.delete::<()>(&delete).await.status(), 403);
}
