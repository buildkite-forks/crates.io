use crate::views::trustpub::{BuildkiteConfig, NewBuildkiteConfig};
use axum::Json;
use axum::extract::{FromRequest, FromRequestParts, Query};
use crates_io_database::models::trustpub;
use serde::{Deserialize, Serialize};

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
    #[schema(inline)]
    pub meta: ListMeta,
}

/// Saved configurations remain visible when the registry disables exchanges.
#[derive(Serialize, utoipa::ToSchema)]
pub struct ListMeta {
    pub total: usize,
    #[schema(required = true)]
    pub next_page: Option<String>,
    pub provider_enabled: bool,
}

/// Replace the internal crate ID with its published name.
pub(super) fn to_config(row: trustpub::BuildkiteConfig, name: String) -> BuildkiteConfig {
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
