use super::{authorize_change, notify};
use crate::controllers::trustpub::emails::{ConfigDeletedEmail, ConfigType};
use crate::server::ServerContext;
use crate::util::errors::{AppResult, not_found};
use axum::extract::Path;
use crates_io_database::models::{Crate, trustpub};
use crates_io_database::schema::{crates, trustpub_configs_buildkite as configs};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use http::StatusCode;
use http::request::Parts;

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
    let (auth, recipients) = authorize_change(&mut conn, &parts, &krate).await?;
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
