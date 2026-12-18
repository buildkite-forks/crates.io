use super::json::{CreateRequest, CreateResponse, to_config};
use super::{authorize_change, notify};
use crate::controllers::krate::load_crate;
use crate::controllers::trustpub::emails::{ConfigCreatedEmail, ConfigType};
use crate::server::ServerContext;
use crate::util::errors::{AppResult, bad_request, custom, not_found};
use axum::Json;
use crates_io_database::{models::trustpub, schema::crates};
use crates_io_trustpub::buildkite::{BUILDKITE_ISSUER_URL, valid_step_key};
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};
use http::StatusCode;
use http::request::Parts;

const MAX_CONFIGS_PER_CRATE: i64 = 5;

/// Create a Trusted Publishing configuration for Buildkite.
#[utoipa::path(
    post,
    path = "/api/v1/trusted_publishing/buildkite_configs",
    security(("cookie" = []), ("api_token" = [])),
    tag = "trusted_publishing",
    request_body = inline(CreateRequest),
    responses(
        (status = 200, description = "Successful Response", body = inline(CreateResponse)),
        (status = "4XX", description = "Client Error", body = crate::util::errors::ApiErrorResponse<'_>),
        (status = "5XX", description = "Server Error", body = crate::util::errors::ApiErrorResponse<'_>),
    ),
)]
pub async fn create_trustpub_buildkite_config(
    ctx: ServerContext,
    parts: Parts,
    json: CreateRequest,
) -> AppResult<Json<CreateResponse>> {
    if !ctx.oidc_key_stores.contains_key(BUILDKITE_ISSUER_URL) {
        return Err(not_found());
    }
    let input = json.buildkite_config;
    if !valid_step_key(&input.step_key) {
        return Err(bad_request(
            "Expected a non-UUID step key of 1–100 ASCII letters, digits, hyphens, underscores or colons",
        ));
    }
    let mut conn = ctx.db_write().await?;
    let krate = load_crate(&conn, &input.krate).await?;
    let (auth, recipients) = authorize_change(&mut conn, &parts, &krate).await?;
    let new_config = trustpub::NewBuildkiteConfig {
        crate_id: krate.id,
        organization_id: input.organization_id,
        pipeline_id: input.pipeline_id,
        step_key: input.step_key,
    };
    let saved = conn
        .transaction::<_, crate::util::errors::BoxedAppError, _>(async |conn| {
            // Serialize registrations for this crate before checking the limit.
            crates::table
                .find(krate.id)
                .select(crates::id)
                .for_update()
                .first::<i32>(conn)
                .await?;
            let count = trustpub::BuildkiteConfig::count_for_crate(conn, krate.id).await?;
            if count >= MAX_CONFIGS_PER_CRATE {
                return Err(custom(
                    StatusCode::CONFLICT,
                    "This crate already has the maximum number of Buildkite configurations (5)",
                ));
            }
            new_config.insert(conn).await?.ok_or_else(|| {
                custom(
                    StatusCode::CONFLICT,
                    "This Buildkite release step is already registered",
                )
            })
        })
        .await?;
    for (recipient, address) in recipients {
        let email = ConfigCreatedEmail {
            domain: &ctx.emails.domain,
            recipient: &recipient,
            auth_user: auth.user(),
            krate: &krate,
            saved_config: ConfigType::Buildkite(&saved),
        };
        notify(&ctx, &address, email.render()).await;
    }
    Ok(Json(CreateResponse {
        buildkite_config: to_config(saved, krate.name),
    }))
}
