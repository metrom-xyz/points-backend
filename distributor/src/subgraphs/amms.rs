pub mod croc;
pub mod curve_pool;
pub mod curve_swaps;
pub mod nuri;
pub mod uniswap_v3;
pub mod velodrome;

use chrono::NaiveDateTime;
use metrom_commons::{
    subgraphs::amms::{
        ConcentratedLiquidityProcessingAmmSubgraphClient,
        FullRangeLiquidityProcessingAmmSubgraphClient,
    },
    types::amm_pool_id::AmmPoolId,
};

use crate::types::{
    positions::{ConcentratedLiquidityAmmPool, FullRangeLiquidityAmmPool},
    updates::AmmPoolSwap,
};

#[async_trait::async_trait]
pub trait ConcentratedLiquidityAmmSubgraphClientExt:
    ConcentratedLiquidityProcessingAmmSubgraphClient
{
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;
}

#[async_trait::async_trait]
pub trait FullRangeLiquidityAmmSubgraphClientExt:
    FullRangeLiquidityProcessingAmmSubgraphClient
{
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool>;
}

#[derive(Debug)]
pub enum MixedLiquidityAmmPool {
    Concentrated(ConcentratedLiquidityAmmPool),
    FullRange(FullRangeLiquidityAmmPool),
}

#[async_trait::async_trait]
pub trait MixedLiquidityAmmSubgraphClientExt:
    ConcentratedLiquidityProcessingAmmSubgraphClient + FullRangeLiquidityProcessingAmmSubgraphClient
{
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<MixedLiquidityAmmPool>;

    fn as_concentrated(&self) -> &dyn ConcentratedLiquidityAmmSubgraphClientExt;

    fn as_full_range(&self) -> &dyn FullRangeLiquidityAmmSubgraphClientExt;
}

#[async_trait::async_trait]
pub trait SwapsAmmSubgraphClient: Sync + Send + 'static {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        token_decimals: i32,
    ) -> anyhow::Result<Vec<AmmPoolSwap>>;
}
