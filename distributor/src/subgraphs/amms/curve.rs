use alloy::primitives::Bytes;
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        amms::{
            curve::CurveSubgraphClient as CommonsCurveSubgraphClient, AmmSubgraphClient,
            FullRangeLiquidityProcessingAmmSubgraphClient,
        },
        curve_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeU256,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::FullRangeAmmPoolLiquidityPositions,
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::{humanize_u256, u256_to_naive_date_time},
};

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraphs::SortableUpdate,
    types::{
        positions::{FullRangeLiquidityAmmPool, TokenAddressWithTvl},
        updates::AmmPoolSwap,
    },
};

use super::{FullRangeLiquidityAmmSubgraphClientExt, SwapsAmmSubgraphClient};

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

// swaps in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Token")]
struct WrappedTokenData {
    id: SerdeAddress,
    decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Swap")]
struct Swap {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    token_in: WrappedTokenData,
    amount_in: SerdeU256,
    token_out: WrappedTokenData,
    amount_out: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolSwapsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-subgraph",
    graphql_type = "Query",
    variables = "PoolSwapsInRangeVariables"
)]
struct PoolSwapsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    swaps: Vec<Swap>,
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
    ) -> anyhow::Result<FullRangeAmmPoolLiquidityPositions> {
        self.0
            .fetch_initial_campaign_positions(block_number, pool_id)
            .await
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        self.0.fetch_pool_updates_in_range(pool_id, from, to).await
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

#[async_trait::async_trait]
impl SwapsAmmSubgraphClient for CurveSubgraphClient {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<AmmPoolSwap>> {
        if to <= from {
            anyhow::bail!("Invalid range {to} <= {from}");
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 3;

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(from.try_into()?));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(to.try_into()?));

        let mut last_id = Bytes::new();

        let mut swaps = vec![];
        loop {
            let subgraph_swaps = self
                .0
                .client()
                .query(PoolSwapsInRangeQuery::build(PoolSwapsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.clone().into()),
                }))
                .await?
                .swaps;

            last_id = if subgraph_swaps.len() < SUBGRAPH_PAGE_SIZE {
                Bytes::new()
            } else {
                subgraph_swaps.last().unwrap().id.0.clone()
            };

            for subgraph_swap in subgraph_swaps.into_iter() {
                let token_in_decimals: i32 = subgraph_swap.token_in.decimals.0.try_into()?;
                let token_out_decimals: i32 = subgraph_swap.token_out.decimals.0.try_into()?;

                swaps.push(SortableUpdate {
                    update_id: subgraph_swap.id.0,
                    update: AmmPoolSwap {
                        timestamp: u256_to_naive_date_time(subgraph_swap.timestamp.0)?,
                        from: subgraph_swap.from.0,
                        token_in: subgraph_swap.token_in.id.0,
                        amount_in: humanize_u256(
                            subgraph_swap.amount_in.0,
                            token_in_decimals as u8,
                        )?,
                        token_out: subgraph_swap.token_out.id.0,
                        amount_out: humanize_u256(
                            subgraph_swap.amount_out.0,
                            token_out_decimals as u8,
                        )?,
                    },
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        swaps.sort_by_key(|update| update.update_id.clone());

        Ok(swaps.into_iter().map(|update| update.update).collect())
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
        ) -> anyhow::Result<FullRangeAmmPoolLiquidityPositions>;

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


    #[async_trait::async_trait]
    impl SwapsAmmSubgraphClient for CurveSubgraphClient {
        async fn fetch_swaps_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<Vec<AmmPoolSwap>>;
    }
}
