use alloy::hex::ToHexExt;
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        SerdeAddress, SerdeU256,
        amms::{
            AmmSubgraphClient, FullRangeLiquidityProcessingAmmSubgraphClient,
            curve::CurveSubgraphClient as CommonsCurveSubgraphClient,
        },
        curve_amm_subgraph_schema as schema,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::BaseWeightedPositions,
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::humanize_u256,
};
use tracing::Instrument;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    types::positions::{FullRangeLiquidityAmmPool, TokenAddressWithTvl},
};

use super::FullRangeLiquidityAmmSubgraphClientExt;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tokens: Vec<Token>,
    tvls: Vec<SerdeU256>,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuerry {
    #[arguments(id: $pool)]
    pool: Option<PoolInformation>,
}

pub struct CurveSubgraphClient(CommonsCurveSubgraphClient);

impl CurveSubgraphClient {
    pub fn new(url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self(CommonsCurveSubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
            SUBGRAPH_PAGE_SIZE,
        )?))
    }
}

impl AmmSubgraphClient for CurveSubgraphClient {
    fn dex(&self) -> String {
        "Curve".into()
    }

    fn client(&self) -> &SubgraphClient {
        self.0.client()
    }
}

#[async_trait::async_trait]
impl FullRangeLiquidityProcessingAmmSubgraphClient for CurveSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<BaseWeightedPositions> {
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
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        self.0
            .fetch_pool_updates_in_range(pool_id, from, to)
            .in_current_span()
            .await
    }
}

#[async_trait::async_trait]
impl FullRangeLiquidityAmmSubgraphClientExt for CurveSubgraphClient {
    async fn fetch_amm_pool_at_block(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        // With this query we can ignore the block number as Curve pools are stateless
        let PoolInformation {
            tokens,
            tvls,
            liquidity,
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
                format!("No pool with id {pool_id} on Curve at block number {block_number}")
            })?;

        let mut resolved_tokens = vec![];
        let mut tvls_iter = tvls.into_iter();
        for token in tokens.into_iter() {
            let decimals: i32 = token.decimals.0.try_into()?;
            let tvl = tvls_iter.next().context("Missing TVL")?.0;
            let tvl = humanize_u256(tvl, decimals as u8)?;

            resolved_tokens.push(TokenAddressWithTvl {
                address: token.id.0,
                tvl,
            });
        }

        Ok(FullRangeLiquidityAmmPool {
            tokens: resolved_tokens,
            liquidity: liquidity.0,
        })
    }
}

#[cfg(test)]
mockall::mock! {
    pub CurveSubgraphClient {}

    impl AmmSubgraphClient for CurveSubgraphClient {
        fn dex(&self) -> String;

        fn client(&self) -> &SubgraphClient;
    }

    #[async_trait::async_trait]
    impl FullRangeLiquidityProcessingAmmSubgraphClient for CurveSubgraphClient {
        async fn fetch_initial_campaign_positions(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_pool_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl FullRangeLiquidityAmmSubgraphClientExt for CurveSubgraphClient {
        async fn fetch_amm_pool_at_block(
            &self,
            pool_id: AmmPoolId,
            block_number: i64,
        ) -> anyhow::Result<FullRangeLiquidityAmmPool>;
    }
}
