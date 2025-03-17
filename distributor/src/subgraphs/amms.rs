pub mod croc;
pub mod curve;

use chrono::NaiveDateTime;
use metrom_commons::types::amm_pool_id::AmmPoolId;

use crate::types::{
    positions::{
        ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolPosition,
        FullRangeLiquidityAmmPool, FullRangeLiquidityAmmPoolPosition,
    },
    updates::{AmmPoolSwap, ConcentratedLiquidityAmmPoolUpdate, FullRangeLiquidityAmmPoolUpdate},
};

#[cfg_attr(test, mockall::automock)]
#[async_trait::async_trait]
pub trait ConcentratedLiquidityAmmSubgraphClient: Sync + Send + 'static {
    async fn fetch_amm_pool_and_positions_at_block(
        &self,
        block_number: i64,
        campaign_start_timestamp: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> Result<
        (
            ConcentratedLiquidityAmmPool,
            Vec<ConcentratedLiquidityAmmPoolPosition>,
        ),
        Box<dyn std::error::Error + Sync + Send>,
    >;

    async fn fetch_amm_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> Result<Vec<ConcentratedLiquidityAmmPoolUpdate>, Box<dyn std::error::Error + Sync + Send>>;
}

#[cfg_attr(test, mockall::automock)]
#[async_trait::async_trait]
pub trait FullRangeLiquidityAmmSubgraphClient: Sync + Send + 'static {
    async fn fetch_amm_pool_and_positions_at_block(
        &self,
        block_number: i64,
        campaign_start_timestamp: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> Result<
        (
            FullRangeLiquidityAmmPool,
            Vec<FullRangeLiquidityAmmPoolPosition>,
        ),
        Box<dyn std::error::Error + Sync + Send>,
    >;

    async fn fetch_amm_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> Result<Vec<FullRangeLiquidityAmmPoolUpdate>, Box<dyn std::error::Error + Sync + Send>>;
}

#[cfg_attr(test, mockall::automock)]
#[async_trait::async_trait]
pub trait SwapsAmmSubgraphClient: Sync + Send + 'static {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> Result<Vec<AmmPoolSwap>, Box<dyn std::error::Error + Sync + Send>>;
}
