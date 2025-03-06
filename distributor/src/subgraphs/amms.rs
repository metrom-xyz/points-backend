use chrono::NaiveDateTime;

use crate::types::{
    campaign::PoolId,
    positions::{AmmPool, AmmPoolPosition},
    updates::AmmPoolUpdate,
};

pub mod croc;

#[cfg_attr(test, mockall::automock)]
#[async_trait::async_trait]
pub trait AmmSubgraphClient: Send + Sync + 'static {
    async fn fetch_amm_pool_and_positions_at_block(
        &self,
        block_number: i64,
        campaign_start_timestamp: NaiveDateTime,
        pool_id: PoolId,
    ) -> Result<(AmmPool, Vec<AmmPoolPosition>), Box<dyn std::error::Error + Sync + Send>>;

    async fn fetch_amm_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: PoolId,
    ) -> Result<Vec<AmmPoolUpdate>, Box<dyn std::error::Error + Sync + Send>>;
}
