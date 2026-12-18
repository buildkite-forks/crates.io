use super::emails::{ConfigCreatedEmail, ConfigDeletedEmail, ConfigType};
use crate::auth::{AuthCheck, Authentication};
use crate::controllers::krate::load_crate;
use crate::server::ServerContext;
use crate::util::errors::{AppResult, bad_request, custom, forbidden, not_found};
use crate::util::no_store;
use crate::views::trustpub::{BuildkiteConfig, NewBuildkiteConfig};
use axum::Json;
use axum::extract::{FromRequest, FromRequestParts, Path, Query};
use axum_extra::TypedHeader;
use axum_extra::headers::CacheControl;
use crates_io_database::models::token::EndpointScope;
use crates_io_database::models::{Crate, OwnerKind, trustpub};
use crates_io_database::schema::{
    crate_owners, crates, emails, trustpub_configs_buildkite as configs, users,
};
use crates_io_trustpub::buildkite::BUILDKITE_ISSUER_URL;
use diesel::prelude::*;
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};
use http::StatusCode;
use http::request::Parts;
use serde::{Deserialize, Serialize};
use tracing::warn;

const MAX_CONFIGS_PER_CRATE: i64 = 5;

/// Register a Buildkite release step.
#[derive(Deserialize, FromRequest, utoipa::ToSchema)]
#[from_request(via(Json))]
pub struct CreateRequest {
    pub buildkite_config: NewBuildkiteConfig,
}

/// Newly created publisher.
#[derive(Serialize, utoipa::ToSchema)]
pub struct CreateResponse {
    pub buildkite_config: BuildkiteConfig,
}

/// Select an existing crate by name.
#[derive(Deserialize, FromRequestParts, utoipa::IntoParams)]
#[from_request(via(Query))]
#[into_params(parameter_in = Query)]
pub struct ListParams {
    #[serde(rename = "crate")]
    pub krate: String,
}

/// All Buildkite publishers for a single crate (at most five).
#[derive(Serialize, utoipa::ToSchema)]
pub struct ListResponse {
    pub buildkite_configs: Vec<BuildkiteConfig>,
}

/// Replace the internal crate ID with its published name.
fn to_config(row: trustpub::BuildkiteConfig, name: String) -> BuildkiteConfig {
    BuildkiteConfig {
        id: row.id,
        created_at: row.created_at,
        config: NewBuildkiteConfig {
            krate: name,
            organization_id: row.organization_id,
            pipeline_id: row.pipeline_id,
            step_key: row.step_key,
        },
    }
}

/// Check direct ownership and collect the verified owners to notify on changes.
async fn authorize(
    conn: &mut AsyncPgConnection,
    parts: &Parts,
    krate: &Crate,
) -> AppResult<(Authentication, Vec<(String, String)>)> {
    let auth = AuthCheck::default()
        .with_endpoint_scope(EndpointScope::TrustedPublishing)
        .for_crate(&krate.name)
        .reject_legacy_tokens()
        .check(parts, conn)
        .await?;
    let owners = crate_owners::table
        .filter(crate_owners::crate_id.eq(krate.id))
        .filter(crate_owners::deleted.eq(false))
        .filter(crate_owners::owner_kind.eq(OwnerKind::User))
        .inner_join(users::table)
        .left_join(emails::table.on(users::id.eq(emails::user_id).and(emails::verified.eq(true))))
        .select((users::id, users::username, emails::email.nullable()))
        .load::<(i32, String, Option<String>)>(conn)
        .await?;
    let (_, _, email) = owners
        .iter()
        .find(|(id, _, _)| *id == auth.user_id())
        .ok_or_else(|| bad_request("You are not an owner of this crate"))?;
    if parts.method != http::Method::GET && email.is_none() {
        return Err(forbidden(
            "You must verify your email address to change a Trusted Publishing config",
        ));
    }
    let recipients = owners
        .into_iter()
        .filter_map(|(_, name, email)| Some((name, email?)))
        .collect();
    Ok((auth, recipients))
}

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
    if input.step_key.is_empty()
        || input.step_key.len() > 100
        || (input.step_key.len() == 36 && uuid::Uuid::parse_str(&input.step_key).is_ok())
        || !input
            .step_key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
    {
        return Err(bad_request(
            "Expected a non-UUID step key of 1–100 ASCII letters, digits, hyphens, underscores or colons",
        ));
    }
    let mut conn = ctx.db_write().await?;
    let krate = load_crate(&conn, &input.krate).await?;
    let (auth, recipients) = authorize(&mut conn, &parts, &krate).await?;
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
            let count = configs::table
                .filter(configs::crate_id.eq(krate.id))
                .count()
                .get_result::<i64>(conn)
                .await?;
            if count >= MAX_CONFIGS_PER_CRATE {
                return Err(custom(
                    StatusCode::CONFLICT,
                    "This crate already has the maximum number of Buildkite configurations (5)",
                ));
            }
            new_config
                .insert_into(configs::table)
                .on_conflict_do_nothing()
                .returning(trustpub::BuildkiteConfig::as_returning())
                .get_result(conn)
                .await
                .optional()?
                .ok_or_else(|| {
                    custom(
                        StatusCode::CONFLICT,
                        "This Buildkite release step is already registered",
                    )
                })
        })
        .await?;
    for (recipient, address) in recipients {
        let email = ConfigCreatedEmail {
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

/// List a crate's Buildkite configurations, including when exchanges are disabled.
#[utoipa::path(
    get,
    path = "/api/v1/trusted_publishing/buildkite_configs",
    security(("cookie" = []), ("api_token" = [])),
    tag = "trusted_publishing",
    params(ListParams),
    responses(
        (status = 200, description = "Successful Response", body = inline(ListResponse)),
        (status = "4XX", description = "Client Error", body = crate::util::errors::ApiErrorResponse<'_>),
        (status = "5XX", description = "Server Error", body = crate::util::errors::ApiErrorResponse<'_>),
    ),
)]
pub async fn list_trustpub_buildkite_configs(
    ctx: ServerContext,
    params: ListParams,
    parts: Parts,
) -> AppResult<(TypedHeader<CacheControl>, Json<ListResponse>)> {
    let mut conn = ctx.db_read().await?;
    let krate = load_crate(&conn, &params.krate).await?;
    authorize(&mut conn, &parts, &krate).await?;
    let rows = trustpub::BuildkiteConfig::query()
        .filter(configs::crate_id.eq(krate.id))
        .order(configs::id)
        .load(&mut conn)
        .await?;
    let buildkite_configs = rows
        .into_iter()
        .map(|row| to_config(row, krate.name.clone()))
        .collect();
    Ok((no_store(), Json(ListResponse { buildkite_configs })))
}

/// Delete a Buildkite configuration without invalidating existing credentials.
#[utoipa::path(
    delete,
    path = "/api/v1/trusted_publishing/buildkite_configs/{id}",
    security(("cookie" = []), ("api_token" = [])),
    tag = "trusted_publishing",
    params(("id" = i64, Path, description = "ID of the Trusted Publishing configuration")),
    responses(
        (status = 204, description = "Successful Response"),
        (status = "4XX", description = "Client Error", body = crate::util::errors::ApiErrorResponse<'_>),
        (status = "5XX", description = "Server Error", body = crate::util::errors::ApiErrorResponse<'_>),
    ),
)]
pub async fn delete_trustpub_buildkite_config(
    ctx: ServerContext,
    Path(id): Path<i64>,
    parts: Parts,
) -> AppResult<StatusCode> {
    let mut conn = ctx.db_write().await?;
    let krate = configs::table
        .inner_join(crates::table)
        .filter(configs::id.eq(id))
        .select(Crate::as_select())
        .first(&mut conn)
        .await
        .optional()?
        .ok_or_else(not_found)?;
    let (auth, recipients) = authorize(&mut conn, &parts, &krate).await?;
    let config = diesel::delete(configs::table.find(id))
        .returning(trustpub::BuildkiteConfig::as_returning())
        .get_result(&mut conn)
        .await
        .optional()?
        .ok_or_else(not_found)?;
    for (recipient, address) in recipients {
        let email = ConfigDeletedEmail {
            recipient: &recipient,
            auth_user: auth.user(),
            krate: &krate,
            config: ConfigType::Buildkite(&config),
        };
        notify(&ctx, &address, email.render()).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Failure to notify an owner must not undo a completed configuration change.
async fn notify(
    ctx: &ServerContext,
    address: &str,
    email: Result<crate::email::EmailMessage, minijinja::Error>,
) {
    match email {
        Ok(message) => {
            if let Err(err) = ctx.emails.send(address, message).await {
                warn!("Failed to send trusted publishing notification: {err:#}");
            }
        }
        Err(err) => warn!("Failed to render trusted publishing notification: {err:#}"),
    }
}
