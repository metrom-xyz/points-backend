use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        SerdeAddress, SerdeBytes, SerdeI256, SerdeU256, SortableUpdate,
        amms::{AmmSubgraphClient, FullRangeLiquidityProcessingAmmSubgraphClient},
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::{humanize_u256, naive_date_time_to_u256, u256_to_naive_date_time},
};
use tracing::Instrument;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraphs::{
        amms::FullRangeLiquidityAmmSubgraphClientExt, curve_pool_subgraph_schema as schema,
    },
    types::positions::{FullRangeLiquidityAmmPool, TokenAddressWithTvl},
};

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-pool-subgraph", graphql_type = "Position")]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct InitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-pool-subgraph",
    graphql_type = "Query",
    variables = "InitialCampaignPositionsVariables"
)]
struct InitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-pool-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-pool-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-pool-subgraph", graphql_type = "LiquidityTransfer")]
struct LiquidityTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    to: SerdeAddress,
    amount: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-pool-subgraph",
    graphql_type = "Query",
    variables = "PoolEventsInRangeVariables"
)]
struct PoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            position_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_transfer_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_transfers: Vec<LiquidityTransfer>,
}

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-pool-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-pool-subgraph", graphql_type = "Pool")]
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
    schema = "curve-pool-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuery {
    #[arguments(id: $pool)]
    pool: Option<PoolInformation>,
}

pub struct CurvePoolSubgraphClient(SubgraphClient);

impl CurvePoolSubgraphClient {
    pub fn new(url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }
}

impl AmmSubgraphClient for CurvePoolSubgraphClient {
    fn dex(&self) -> String {
        "Curve".into()
    }

    fn client(&self) -> &SubgraphClient {
        &self.0
    }
}

#[async_trait::async_trait]
impl FullRangeLiquidityProcessingAmmSubgraphClient for CurvePoolSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .0
                .query(InitialCampaignPositionsQuery::build(
                    InitialCampaignPositionsVariables {
                        block: block_number as i32,
                        page_size: SUBGRAPH_PAGE_SIZE as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await?
                .positions;

            last_id = if initial_positions.len() < SUBGRAPH_PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(BaseWeightedPosition {
                    id: initial_position.owner.0.into(),
                    owner: initial_position.owner.0,
                    weight: initial_position.liquidity.0,
                    tokenized_vault_id: None,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 3;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .0
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: SUBGRAPH_PAGE_SIZE as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.liquidity_transfers.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: FullRangeAmmPoolUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.position.owner.0.into(),
                            owner: liquidity_change.position.owner.0,
                            delta: liquidity_change.delta.0,
                            tokenized_vault_id: None,
                        },
                    },
                )?);
            }

            for liquidity_transfer in response.liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_transfer.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                        event: FullRangeAmmPoolUpdateEvent::LiquidityTransfer {
                            from: liquidity_transfer.from.0,
                            to: liquidity_transfer.to.0,
                            amount: liquidity_transfer.amount.0,
                        },
                    },
                )?);
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }
}

#[async_trait::async_trait]
impl FullRangeLiquidityAmmSubgraphClientExt for CurvePoolSubgraphClient {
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
            .query(PoolInformationAtBlockQuery::build(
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
    pub CurvePoolSubgraphClient {}

    impl AmmSubgraphClient for CurvePoolSubgraphClient {
        fn dex(&self) -> String;

        fn client(&self) -> &SubgraphClient;
    }

    #[async_trait::async_trait]
    impl FullRangeLiquidityProcessingAmmSubgraphClient for CurvePoolSubgraphClient {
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
    impl FullRangeLiquidityAmmSubgraphClientExt for CurvePoolSubgraphClient {
        async fn fetch_amm_pool_at_block(
            &self,
            pool_id: AmmPoolId,
            block_number: i64,
        ) -> anyhow::Result<FullRangeLiquidityAmmPool>;
    }

}
