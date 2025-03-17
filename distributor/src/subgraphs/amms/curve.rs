use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{
        curve_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
    },
    types::amm_pool_id::AmmPoolId,
    utils::{u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use ruint::{FromUintError, ToUintError};
use thiserror::Error;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraphs::SortableUpdate,
    types::{
        positions::{FullRangeLiquidityAmmPool, FullRangeLiquidityAmmPoolPosition},
        updates::{
            AmmPoolSwap, FullRangeLiquidityAmmPoolUpdate, FullRangeLiquidityAmmPoolUpdatePayload,
        },
    },
    utils::{humanize_u256, HumanizeAmountError},
};

use super::{FullRangeLiquidityAmmSubgraphClient, SwapsAmmSubgraphClient};

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Token")]
struct WrappedTokenDecimals {
    decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tokens: Vec<WrappedTokenDecimals>,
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

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Position")]
struct Position {
    id: SerdeBytes,
    owner: SerdeAddress,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    pool: String,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-subgraph",
    graphql_type = "Query",
    variables = "PositionsAtBlockVariables"
)]
struct PositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    positions: Vec<Position>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryVariables, Debug)]
struct PoolLiquidityChangesInRangeVariables {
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
    variables = "PoolLiquidityChangesInRangeVariables"
)]
struct PoolLiquidityChangesInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            position_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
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

#[derive(Error, Debug)]
pub enum FetchAmmPoolAndPositionsAtBlockError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No pool with id {0}")]
    NoPool(AmmPoolId),
    #[error("Could not convert decimals {0} to i32")]
    ConvertDecimals(U256, #[source] FromUintError<i32>),
    #[error("Could not get TVL for token")]
    NoTvl,
    #[error("Could not humanize token TVL")]
    HumanizeTvl(#[source] HumanizeAmountError),
    #[error("Could not instantiate position from subgraph data")]
    Instantiate(#[source] FromUintError<i32>),
}

#[derive(Error, Debug)]
pub enum FetchUpdatesInRangeError {
    #[error("Invalid time range given: {0} comes before or is the same as {1}")]
    InvalidRange(NaiveDateTime, NaiveDateTime),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Error while converting update timestamp to U256")]
    ConvertNaiveDateTime(#[source] ToUintError<U256>),
    #[error("Error while converting U256 timestamp to NaiveDateTime")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
}

#[derive(Error, Debug)]
pub enum FetchSwapsInRangeError {
    #[error("Invalid time range given: {0} comes before or is the same as {1}")]
    InvalidRange(NaiveDateTime, NaiveDateTime),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Error while converting update timestamp to U256")]
    ConvertNaiveDateTime(#[source] ToUintError<U256>),
    #[error("Error while converting U256 timestamp to NaiveDateTime")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
    #[error("Error while converting token decimals")]
    ConvertDecimals(#[source] FromUintError<i32>),
    #[error("Error while converting token amount")]
    ConvertAmount(#[source] HumanizeAmountError),
}

pub struct CurveSubgraphClient(SubgraphClient);

#[cfg_attr(test, mockall::automock)]
impl CurveSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }
}

#[async_trait::async_trait]
impl FullRangeLiquidityAmmSubgraphClient for CurveSubgraphClient {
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
    > {
        let pool = pool_id.encode_hex_with_prefix();

        // With this query we can ignore the block number as Curve pools are stateless
        let PoolInformation {
            tokens,
            tvls,
            liquidity,
        } = self
            .0
            .query(PoolInformationAtBlockQuerry::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .await
            .map_err(FetchAmmPoolAndPositionsAtBlockError::Query)?
            .pool
            .ok_or(FetchAmmPoolAndPositionsAtBlockError::NoPool(pool_id))?;

        let mut token_tvls = vec![];
        let mut tvls_iter = tvls.into_iter();
        for token in tokens.into_iter() {
            let decimals: i32 = token.decimals.0.try_into().map_err(|err| {
                FetchAmmPoolAndPositionsAtBlockError::ConvertDecimals(token.decimals.0, err)
            })?;
            let tvl = tvls_iter
                .next()
                .ok_or(FetchAmmPoolAndPositionsAtBlockError::NoTvl)?
                .0;
            token_tvls.push(
                humanize_u256(tvl, decimals as u8)
                    .map_err(FetchAmmPoolAndPositionsAtBlockError::HumanizeTvl)?,
            );
        }

        let amm_pool = FullRangeLiquidityAmmPool {
            token_tvls,
            liquidity: liquidity.0,
        };

        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let subgraph_positions = self
                .0
                .query(PositionsAtBlockQuery::build(PositionsAtBlockVariables {
                    block: block_number as i32,
                    page_size: SUBGRAPH_PAGE_SIZE,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.into()),
                    liquidity_gt: Some(U256::ZERO.into()),
                }))
                .await
                .map_err(FetchAmmPoolAndPositionsAtBlockError::Query)?
                .positions;

            last_id = if subgraph_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for position in subgraph_positions.into_iter() {
                positions.push(
                    FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                        &amm_pool,
                        position.owner.0,
                        campaign_start_timestamp,
                        position.liquidity.0,
                    )
                    .map_err(FetchAmmPoolAndPositionsAtBlockError::Instantiate)?,
                );
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok((amm_pool, positions))
    }

    async fn fetch_amm_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> Result<Vec<FullRangeLiquidityAmmPoolUpdate>, Box<dyn std::error::Error + Sync + Send>>
    {
        if to <= from {
            return Err(FetchUpdatesInRangeError::InvalidRange(to, from).into());
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 3;

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(
            from.try_into()
                .map_err(FetchUpdatesInRangeError::ConvertNaiveDateTime)?,
        ));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(
            to.try_into()
                .map_err(FetchUpdatesInRangeError::ConvertNaiveDateTime)?,
        ));

        let mut last_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let subgraph_liquidity_changes = self
                .0
                .query(PoolLiquidityChangesInRangeQuery::build(
                    PoolLiquidityChangesInRangeVariables {
                        from,
                        to,
                        page_size,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.clone().into()),
                    },
                ))
                .await
                .map_err(FetchUpdatesInRangeError::Query)?
                .liquidity_changes;

            last_id = if subgraph_liquidity_changes.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                subgraph_liquidity_changes.last().unwrap().id.0.clone()
            };

            for subgraph_liquidity_change in subgraph_liquidity_changes.into_iter() {
                updates.push(SortableUpdate {
                    update_id: subgraph_liquidity_change.id.0,
                    update: FullRangeLiquidityAmmPoolUpdate {
                        timestamp: u256_to_naive_date_time(subgraph_liquidity_change.timestamp.0)
                            .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                        payload: FullRangeLiquidityAmmPoolUpdatePayload::Liquidity {
                            owner: subgraph_liquidity_change.position.owner.0,
                            delta: subgraph_liquidity_change.delta.0,
                        },
                    },
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        updates.sort_by_key(|update| update.update_id.clone());

        Ok(updates.into_iter().map(|update| update.update).collect())
    }
}

#[async_trait::async_trait]
impl SwapsAmmSubgraphClient for CurveSubgraphClient {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        pool_id: AmmPoolId,
    ) -> Result<Vec<AmmPoolSwap>, Box<dyn std::error::Error + Sync + Send>> {
        if to <= from {
            return Err(FetchSwapsInRangeError::InvalidRange(to, from).into());
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 3;

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(
            from.try_into()
                .map_err(FetchSwapsInRangeError::ConvertNaiveDateTime)?,
        ));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(
            to.try_into()
                .map_err(FetchSwapsInRangeError::ConvertNaiveDateTime)?,
        ));

        let mut last_id = Bytes::new();

        let mut swaps = vec![];
        loop {
            let subgraph_swaps = self
                .0
                .query(PoolSwapsInRangeQuery::build(PoolSwapsInRangeVariables {
                    from,
                    to,
                    page_size,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.clone().into()),
                }))
                .await
                .map_err(FetchSwapsInRangeError::Query)?
                .swaps;

            last_id = if subgraph_swaps.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                subgraph_swaps.last().unwrap().id.0.clone()
            };

            for subgraph_swap in subgraph_swaps.into_iter() {
                let token_in_decimals: i32 = subgraph_swap
                    .token_in
                    .decimals
                    .0
                    .try_into()
                    .map_err(FetchSwapsInRangeError::ConvertDecimals)?;

                let token_out_decimals: i32 = subgraph_swap
                    .token_out
                    .decimals
                    .0
                    .try_into()
                    .map_err(FetchSwapsInRangeError::ConvertDecimals)?;

                swaps.push(SortableUpdate {
                    update_id: subgraph_swap.id.0,
                    update: AmmPoolSwap {
                        timestamp: u256_to_naive_date_time(subgraph_swap.timestamp.0)
                            .map_err(FetchSwapsInRangeError::ConvertTimestamp)?,
                        from: subgraph_swap.from.0,
                        token_in: subgraph_swap.token_in.id.0,
                        amount_in: humanize_u256(
                            subgraph_swap.amount_in.0,
                            token_in_decimals as u8,
                        )
                        .map_err(FetchSwapsInRangeError::ConvertAmount)?,
                        token_out: subgraph_swap.token_out.id.0,
                        amount_out: humanize_u256(
                            subgraph_swap.amount_out.0,
                            token_out_decimals as u8,
                        )
                        .map_err(FetchSwapsInRangeError::ConvertAmount)?,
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
