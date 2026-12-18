use crate::auth::{AuthCheck, Authentication};
use crate::server::ServerContext;
use crate::util::errors::{AppResult, bad_request, forbidden};
use crates_io_database::models::token::EndpointScope;
use crates_io_database::models::{Crate, OwnerKind};
use crates_io_database::schema::{crate_owners, emails, users};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use http::request::Parts;
use tracing::warn;

pub mod create;
pub mod delete;
pub mod json;
pub mod list;

/// Authenticate the caller and check direct ownership without loading email addresses.
async fn authorize_owner(
    conn: &mut AsyncPgConnection,
    parts: &Parts,
    krate: &Crate,
) -> AppResult<Authentication> {
    let auth = AuthCheck::default()
        .with_endpoint_scope(EndpointScope::TrustedPublishing)
        .for_crate(&krate.name)
        .reject_legacy_tokens()
        .check(parts, conn)
        .await?;
    let is_owner = diesel::select(diesel::dsl::exists(
        crate_owners::table
            .filter(crate_owners::crate_id.eq(krate.id))
            .filter(crate_owners::deleted.eq(false))
            .filter(crate_owners::owner_kind.eq(OwnerKind::User))
            .filter(crate_owners::owner_id.eq(auth.user_id())),
    ))
    .get_result::<bool>(conn)
    .await?;
    if !is_owner {
        return Err(bad_request("You are not an owner of this crate"));
    }
    Ok(auth)
}

/// Require a verified address for the acting owner and notify all verified owners.
async fn authorize_change(
    conn: &mut AsyncPgConnection,
    parts: &Parts,
    krate: &Crate,
) -> AppResult<(Authentication, Vec<(String, String)>)> {
    let auth = authorize_owner(conn, parts, krate).await?;
    let owners = crate_owners::table
        .filter(crate_owners::crate_id.eq(krate.id))
        .filter(crate_owners::deleted.eq(false))
        .filter(crate_owners::owner_kind.eq(OwnerKind::User))
        .inner_join(users::table)
        .inner_join(emails::table.on(users::id.eq(emails::user_id).and(emails::verified.eq(true))))
        .select((users::id, users::username, emails::email))
        .load::<(i32, String, String)>(conn)
        .await?;
    if !owners.iter().any(|(id, _, _)| *id == auth.user_id()) {
        return Err(forbidden(
            "You must verify your email address to change a Trusted Publishing config",
        ));
    }
    let recipients = owners
        .into_iter()
        .map(|(_, name, email)| (name, email))
        .collect();
    Ok((auth, recipients))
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
