use super::authorize_owner;
use super::json::{ListMeta, ListParams, ListResponse, to_config};
use crate::controllers::krate::load_crate;
use crate::server::ServerContext;
use crate::util::errors::AppResult;
use crate::util::no_store;
use axum::Json;
use axum_extra::TypedHeader;
use axum_extra::headers::CacheControl;
use crates_io_database::{models::trustpub, schema::trustpub_configs_buildkite as configs};
use crates_io_trustpub::buildkite::BUILDKITE_ISSUER_URL;
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use http::request::Parts;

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
    authorize_owner(&mut conn, &parts, &krate).await?;
    let rows = trustpub::BuildkiteConfig::query()
        .filter(configs::crate_id.eq(krate.id))
        .order(configs::id)
        .load(&mut conn)
        .await?;
    let meta = ListMeta {
        total: rows.len(),
        next_page: None,
        provider_enabled: ctx.oidc_key_stores.contains_key(BUILDKITE_ISSUER_URL),
    };
    let buildkite_configs = rows
        .into_iter()
        .map(|row| to_config(row, krate.name.clone()))
        .collect();
    Ok((
        no_store(),
        Json(ListResponse {
            buildkite_configs,
            meta,
        }),
    ))
}
