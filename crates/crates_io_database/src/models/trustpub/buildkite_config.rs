use crate::schema::trustpub_configs_buildkite;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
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

impl BuildkiteConfig {
    /// Count registrations while the caller holds the crate lock.
    pub async fn count_for_crate(mut conn: &AsyncPgConnection, crate_id: i32) -> QueryResult<i64> {
        trustpub_configs_buildkite::table
            .filter(trustpub_configs_buildkite::crate_id.eq(crate_id))
            .count()
            .get_result(&mut conn)
            .await
    }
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

impl NewBuildkiteConfig {
    /// Return `None` if the release step was already registered.
    pub async fn insert(
        &self,
        mut conn: &AsyncPgConnection,
    ) -> QueryResult<Option<BuildkiteConfig>> {
        self.insert_into(trustpub_configs_buildkite::table)
            .on_conflict_do_nothing()
            .returning(BuildkiteConfig::as_returning())
            .get_result(&mut conn)
            .await
            .optional()
    }
}
