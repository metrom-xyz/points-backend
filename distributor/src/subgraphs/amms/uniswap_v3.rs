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
            ConcentratedLiquidityPoolState, ConcentratedLiquidityProcessingAmmSubgraphClient, Tick,
            TicksAmmSubgraphClient,
            uniswap_v3::UniswapV3SubgraphClient as CommonsUniswapV3SubgraphClient,
        },
        uniswap_v3_amm_subgraph_schema as schema,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::ConcentratedAmmPoolLiquidityPositions,
        updates::{ConcentratedAmmPoolUpdateEvent, Update},
    },
};
use tracing::Instrument;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    types::positions::{ConcentratedLiquidityAmmPool, TokenAddressWithDecimals},
};

use super::ConcentratedLiquidityAmmSubgraphClientExt;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tick: i32,
    sqrt_price_x96: SerdeU256,
    token0: Token,
    token1: Token,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuerry {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolInformation>,
}

pub struct UniswapV3SubgraphClient(CommonsUniswapV3SubgraphClient);

impl UniswapV3SubgraphClient {
    pub fn new(dex: String, url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self(CommonsUniswapV3SubgraphClient::new(
            dex,
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
            SUBGRAPH_PAGE_SIZE,
        )?))
    }
}

impl AmmSubgraphClient for UniswapV3SubgraphClient {
    fn dex(&self) -> String {
        self.0.dex()
    }

    fn client(&self) -> &SubgraphClient {
        self.0.client()
    }
}

#[async_trait::async_trait]
impl TicksAmmSubgraphClient for UniswapV3SubgraphClient {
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
impl ConcentratedLiquidityProcessingAmmSubgraphClient for UniswapV3SubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        self.0
            .fetch_initial_campaign_positions(block_number, pool_id)
            .in_current_span()
            .await
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        self.0
            .fetch_pool_updates_in_range(pool_id, from, to)
            .in_current_span()
            .await
    }
}

#[async_trait::async_trait]
impl ConcentratedLiquidityAmmSubgraphClientExt for UniswapV3SubgraphClient {
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let PoolInformation {
            tick,
            sqrt_price_x96,
            token0,
            token1,
        } = self
            .0
            .client()
            .query(PoolInformationAtBlockQuerry::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?
            .pool
            .with_context(|| {
                format!("No pool with id {pool_id} on Uniswap v3 at block number {block_number}")
            })?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: token0.id.0,
                decimals: token0.decimals,
            },
            token1: TokenAddressWithDecimals {
                address: token1.id.0,
                decimals: token1.decimals,
            },
            tick,
            sqrt_price_x96: sqrt_price_x96.0,
        })
    }
}

#[cfg(test)]
mockall::mock! {
    pub UniswapV3SubgraphClient {}

    impl AmmSubgraphClient for UniswapV3SubgraphClient {
        fn dex(&self) -> String;

        fn client(&self) -> &SubgraphClient;
    }

    #[async_trait::async_trait]
    impl TicksAmmSubgraphClient for UniswapV3SubgraphClient {
        async fn fetch_pool_state_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedLiquidityPoolState>;

        async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick>;

        async fn fetch_pool_ticks_in_range(
            &self,
            pool_id: AmmPoolId,
            lower_idx: i32,
            upper_idx: i32,
        ) -> anyhow::Result<Vec<Tick>>;

        async fn fetch_active_tick_and_liquidity_in_range(
            &self,
            pool_id: AmmPoolId,
            lower_idx: i32,
            upper_idx: i32,
        ) -> anyhow::Result<ActiveTickAndLiquidityInRange>;
    }

    #[async_trait::async_trait]
    impl ConcentratedLiquidityProcessingAmmSubgraphClient for UniswapV3SubgraphClient {
        async fn fetch_initial_campaign_positions(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions>;

        async fn fetch_pool_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl ConcentratedLiquidityAmmSubgraphClientExt for UniswapV3SubgraphClient {
        async fn fetch_amm_pool_at_block(
            &self,
            pool_id: AmmPoolId,
            block_number: i64,
        ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;
    }
}
