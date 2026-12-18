use crate::schema::trustpub_configs_buildkite;
use diesel::prelude::*;
use jiff::Timestamp;
use uuid::Uuid;

/// A Buildkite release step trusted by one crate.
#[derive(Debug, Identifiable, HasQuery, serde::Serialize)]
#[diesel(table_name = trustpub_configs_buildkite)]
pub struct BuildkiteConfig {
    pub id: i64,
    pub created_at: Timestamp,
    pub crate_id: i32,
    pub organization_id: Uuid,
    pub pipeline_id: Uuid,
    pub step_key: String,
}

/// Both identities are pinned before the first exchange.
#[derive(Insertable)]
#[diesel(table_name = trustpub_configs_buildkite)]
pub struct NewBuildkiteConfig {
    pub crate_id: i32,
    pub organization_id: Uuid,
    pub pipeline_id: Uuid,
    pub step_key: String,
}
