pub mod croc;
pub mod curve;

use chrono::NaiveDateTime;
use metrom_commons::{
    subgraphs::amms::CampaignsProcessingAmmSubgraphClient,
    types::{
        amm_pool_id::AmmPoolId,
        positions::{ConcentratedAmmPoolLiquidityPosition, FullRangeAmmPoolLiquidityPosition},
        updates::{ConcentratedAmmPoolUpdateEvent, FullRangeAmmPoolUpdateEvent},
    },
};

use crate::types::{
    positions::{ConcentratedLiquidityAmmPool, FullRangeLiquidityAmmPool},
    updates::AmmPoolSwap,
};

#[async_trait::async_trait]
pub trait ConcentratedLiquidityAmmSubgraphClientExt:
    CampaignsProcessingAmmSubgraphClient<
    ConcentratedAmmPoolLiquidityPosition,
    ConcentratedAmmPoolUpdateEvent,
>
{
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;
}

#[async_trait::async_trait]
pub trait FullRangeLiquidityAmmSubgraphClientExt:
    CampaignsProcessingAmmSubgraphClient<FullRangeAmmPoolLiquidityPosition, FullRangeAmmPoolUpdateEvent>
{
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool>;
}

#[async_trait::async_trait]
pub trait SwapsAmmSubgraphClient: Sync + Send + 'static {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<AmmPoolSwap>>;
}
