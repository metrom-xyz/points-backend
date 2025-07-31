use alloy::hex::ToHexExt;
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        SerdeAddress, SerdeU256,
        amms::{
            ActiveTick, ActiveTickAndLiquidityInRange, AmmSubgraphClient,
            ConcentratedLiquidityPoolState, ConcentratedLiquidityProcessingAmmSubgraphClient,
            FullRangeLiquidityProcessingAmmSubgraphClient, Tick, TicksAmmSubgraphClient,
            velodrome::VelodromeSubgraphClient as CommonsVelodromeSubgraphClient,
        },
        velodrome_amm_subgraph_schema as schema,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::{BaseWeightedPositions, ConcentratedAmmPoolLiquidityPositions},
        updates::{ConcentratedAmmPoolUpdateEvent, FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::humanize_u256,
};
use tracing::Instrument;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    types::positions::{
        ConcentratedLiquidityAmmPool, FullRangeLiquidityAmmPool, TokenAddressWithDecimals,
        TokenAddressWithTvl,
    },
};

use super::{
    ConcentratedLiquidityAmmSubgraphClientExt, FullRangeLiquidityAmmSubgraphClientExt,
    MixedLiquidityAmmPool, MixedLiquidityAmmSubgraphClientExt,
};

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-subgraph", graphql_type = "ConcentratedPool")]
struct ConcentratedPoolInformation {
    tick: i32,
    sqrt_price_x96: SerdeU256,
    token0: Token,
    token1: Token,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-subgraph", graphql_type = "FullRangePool")]
struct FullRangePoolInformation {
    token0: Token,
    token1: Token,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct ConcentratedPoolInformationAtBlockQuerry {
    #[arguments(id: $pool, block: { number: $block })]
    concentrated_pool: Option<ConcentratedPoolInformation>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct FullRangePoolInformationAtBlockQuerry {
    #[arguments(id: $pool, block: { number: $block })]
    full_range_pool: Option<FullRangePoolInformation>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct MixedPoolInformationAtBlockQuerry {
    #[arguments(id: $pool, block: { number: $block })]
    concentrated_pool: Option<ConcentratedPoolInformation>,
    #[arguments(id: $pool, block: { number: $block })]
    full_range_pool: Option<FullRangePoolInformation>,
}

pub struct VelodromeSubgraphClient(CommonsVelodromeSubgraphClient);

impl VelodromeSubgraphClient {
    pub fn new(dex: String, url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self(CommonsVelodromeSubgraphClient::new(
            dex,
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
            SUBGRAPH_PAGE_SIZE,
        )?))
    }
}

impl AmmSubgraphClient for VelodromeSubgraphClient {
    fn dex(&self) -> String {
        self.0.dex()
    }

    fn client(&self) -> &SubgraphClient {
        self.0.client()
    }
}

#[async_trait::async_trait]
impl TicksAmmSubgraphClient for VelodromeSubgraphClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        self.0
            .fetch_pool_state_at_block(block_number, pool_id)
            .in_current_span()
            .await
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        self.0
            .fetch_pool_active_tick(pool_id)
            .in_current_span()
            .await
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<Vec<Tick>> {
        self.0
            .fetch_pool_ticks_in_range(pool_id, lower_idx, upper_idx)
            .in_current_span()
            .await
    }

    async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<ActiveTickAndLiquidityInRange> {
        self.0
            .fetch_active_tick_and_liquidity_in_range(pool_id, lower_idx, upper_idx)
            .in_current_span()
            .await
    }
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessingAmmSubgraphClient for VelodromeSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        <CommonsVelodromeSubgraphClient as ConcentratedLiquidityProcessingAmmSubgraphClient>::fetch_initial_campaign_positions(
            &self.0,
            block_number,
            pool_id,
        ).in_current_span()
        .await
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        <CommonsVelodromeSubgraphClient as ConcentratedLiquidityProcessingAmmSubgraphClient>::fetch_pool_updates_in_range(
            &self.0,
            pool_id,
            from,
            to
        ).in_current_span()
        .await
    }
}

#[async_trait::async_trait]
impl ConcentratedLiquidityAmmSubgraphClientExt for VelodromeSubgraphClient {
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let pool = self
            .0
            .client()
            .query(ConcentratedPoolInformationAtBlockQuerry::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?
            .concentrated_pool
            .with_context(|| format!("No concentrated pool with id {pool_id}"))?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: pool.token0.id.0,
                decimals: pool.token0.decimals,
            },
            token1: TokenAddressWithDecimals {
                address: pool.token1.id.0,
                decimals: pool.token1.decimals,
            },
            tick: pool.tick,
            sqrt_price_x96: pool.sqrt_price_x96.0,
        })
    }
}

#[async_trait::async_trait]
impl FullRangeLiquidityAmmSubgraphClientExt for VelodromeSubgraphClient {
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let pool = self
            .0
            .client()
            .query(FullRangePoolInformationAtBlockQuerry::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?
            .full_range_pool
            .with_context(|| format!("No full range pool with id {pool_id}"))?;

        let token0_address = pool.token0.id.0;
        let token0_tvl = humanize_u256(pool.token0_tvl.0, pool.token0.decimals as u8)?;

        let token1_address = pool.token1.id.0;
        let token1_tvl = humanize_u256(pool.token1_tvl.0, pool.token1.decimals as u8)?;

        Ok(FullRangeLiquidityAmmPool {
            liquidity: pool.liquidity.0,
            tokens: vec![
                TokenAddressWithTvl {
                    address: token0_address,
                    tvl: token0_tvl,
                },
                TokenAddressWithTvl {
                    address: token1_address,
                    tvl: token1_tvl,
                },
            ],
        })
    }
}

#[async_trait::async_trait]
impl FullRangeLiquidityProcessingAmmSubgraphClient for VelodromeSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<BaseWeightedPositions> {
        <CommonsVelodromeSubgraphClient as FullRangeLiquidityProcessingAmmSubgraphClient>::fetch_initial_campaign_positions(
            &self.0,
            block_number,
            pool_id,
        ).in_current_span()
        .await
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        <CommonsVelodromeSubgraphClient as FullRangeLiquidityProcessingAmmSubgraphClient>::fetch_pool_updates_in_range(
            &self.0,
            pool_id,
            from,
            to
        ).in_current_span()
        .await
    }
}

#[async_trait::async_trait]
impl MixedLiquidityAmmSubgraphClientExt for VelodromeSubgraphClient {
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<MixedLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let MixedPoolInformationAtBlockQuerry {
            concentrated_pool,
            full_range_pool,
        } = self
            .0
            .client()
            .query(MixedPoolInformationAtBlockQuerry::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?;

        if let Some(concentrated_pool) = concentrated_pool {
            Ok(MixedLiquidityAmmPool::Concentrated(
                ConcentratedLiquidityAmmPool {
                    token0: TokenAddressWithDecimals {
                        address: concentrated_pool.token0.id.0,
                        decimals: concentrated_pool.token0.decimals,
                    },
                    token1: TokenAddressWithDecimals {
                        address: concentrated_pool.token1.id.0,
                        decimals: concentrated_pool.token1.decimals,
                    },
                    tick: concentrated_pool.tick,
                    sqrt_price_x96: concentrated_pool.sqrt_price_x96.0,
                },
            ))
        } else if let Some(full_range_pool) = full_range_pool {
            let token0_address = full_range_pool.token0.id.0;
            let token0_tvl = humanize_u256(
                full_range_pool.token0_tvl.0,
                full_range_pool.token0.decimals as u8,
            )?;

            let token1_address = full_range_pool.token1.id.0;
            let token1_tvl = humanize_u256(
                full_range_pool.token1_tvl.0,
                full_range_pool.token1.decimals as u8,
            )?;

            Ok(MixedLiquidityAmmPool::FullRange(
                FullRangeLiquidityAmmPool {
                    liquidity: full_range_pool.liquidity.0,
                    tokens: vec![
                        TokenAddressWithTvl {
                            address: token0_address,
                            tvl: token0_tvl,
                        },
                        TokenAddressWithTvl {
                            address: token1_address,
                            tvl: token1_tvl,
                        },
                    ],
                },
            ))
        } else {
            anyhow::bail!("No pool with id {pool_id} on Velodrome at block number {block_number}");
        }
    }

    fn as_concentrated(&self) -> &dyn ConcentratedLiquidityAmmSubgraphClientExt {
        self
    }

    fn as_full_range(&self) -> &dyn FullRangeLiquidityAmmSubgraphClientExt {
        self
    }
}
