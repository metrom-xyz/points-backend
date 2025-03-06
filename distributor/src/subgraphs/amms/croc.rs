use alloy::primitives::{BigIntConversionError, Bytes, I256, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{
        concentrated_liquidity_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256,
        SerdeU256,
    },
    utils::{u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use ruint::{FromUintError, ToUintError};
use thiserror::Error;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraphs::SortableUpdate,
    types::{
        campaign::PoolId,
        positions::{AmmPool, AmmPoolPosition},
        updates::{AmmPoolUpdate, AmmPoolUpdatePayload},
    },
    utils::HumanizeAmountError,
};

use super::AmmSubgraphClient;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Token")]
struct WrappedTokenDecimals {
    decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tick: SerdeI256,
    token0: WrappedTokenDecimals,
    token1: WrappedTokenDecimals,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuerry {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolInformation>,
}

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Position")]
struct Position {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: SerdeI256,
    upper_tick: SerdeI256,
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
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PositionsAtBlockVariables"
)]
struct PositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: {
            pool: $pool,
            id_gt: $last_id,
            liquidity_gt: $liquidity_gt,
            // FIXME: for now direct positions are ignored, address this once direct
            // positions are supported
            direct: false
        }
    )]
    positions: Vec<Position>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    direct: bool,
    lower_tick: SerdeI256,
    upper_tick: SerdeI256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Position")]
struct LiquidityTransferEventPosition {
    id: SerdeBytes,
    direct: bool,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "LiquidityTransfer")]
struct LiquidityTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    position: LiquidityTransferEventPosition,
    to: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "TickMovingSwap")]
struct TickMovingSwap {
    id: SerdeBytes,
    timestamp: SerdeU256,
    new_tick: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct PoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
    last_tick_update_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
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
            position_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_transfers: Vec<LiquidityTransfer>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tick_update_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    tick_moving_swaps: Vec<TickMovingSwap>,
}

#[derive(Error, Debug)]
pub enum FetchAmmPoolPositionsAtBlockError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No pool with id {0}")]
    NoPool(PoolId),
    #[error("Could not convert tick {0} to i32")]
    ConvertTick(I256, #[source] BigIntConversionError),
    #[error("Could not convert decimals {0} to i32")]
    ConvertDecimals(U256, #[source] FromUintError<i32>),
    #[error("Could not instantiate position from subgraph data")]
    Instantiate(#[source] HumanizeAmountError),
}

#[derive(Error, Debug)]
pub enum FetchAmmPoolUpdatesInRangeError {
    #[error("Invalid time range given: {0} comes before or is the same as {1}")]
    InvalidRange(NaiveDateTime, NaiveDateTime),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Error while converting update timestamp to U256")]
    ConvertNaiveDateTime(#[source] ToUintError<U256>),
    #[error("Error while converting U256 timestamp to NaiveDateTime")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
    #[error("Could not convert tick {0} to i32")]
    ConvertTick(#[source] BigIntConversionError),
}

pub struct CrocSubgraphClient(SubgraphClient);

#[cfg_attr(test, mockall::automock)]
impl CrocSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }
}

#[async_trait::async_trait]
impl AmmSubgraphClient for CrocSubgraphClient {
    async fn fetch_amm_pool_and_positions_at_block(
        &self,
        block_number: i64,
        campaign_start_timestamp: NaiveDateTime,
        pool_id: PoolId,
    ) -> Result<(AmmPool, Vec<AmmPoolPosition>), Box<dyn std::error::Error + Sync + Send>> {
        let pool = pool_id.encode_hex_with_prefix();

        let PoolInformation {
            tick,
            token0,
            token1,
        } = self
            .0
            .query(PoolInformationAtBlockQuerry::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .await
            .map_err(FetchAmmPoolPositionsAtBlockError::Query)?
            .pool
            .ok_or(FetchAmmPoolPositionsAtBlockError::NoPool(pool_id))?;

        let amm_pool = AmmPool {
            token0_decimals: token0.decimals.0.try_into().map_err(|err| {
                FetchAmmPoolPositionsAtBlockError::ConvertDecimals(token0.decimals.0, err)
            })?,
            token1_decimals: token1.decimals.0.try_into().map_err(|err| {
                FetchAmmPoolPositionsAtBlockError::ConvertDecimals(token1.decimals.0, err)
            })?,
            tick: tick
                .0
                .try_into()
                .map_err(|err| FetchAmmPoolPositionsAtBlockError::ConvertTick(tick.0, err))?,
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
                .map_err(FetchAmmPoolPositionsAtBlockError::Query)?
                .positions;

            last_id = if subgraph_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for position in subgraph_positions.into_iter() {
                let lower_tick = position.lower_tick.0.try_into().map_err(|err| {
                    FetchAmmPoolPositionsAtBlockError::ConvertTick(position.lower_tick.0, err)
                })?;
                let upper_tick = position.upper_tick.0.try_into().map_err(|err| {
                    FetchAmmPoolPositionsAtBlockError::ConvertTick(position.upper_tick.0, err)
                })?;

                positions.push(
                    AmmPoolPosition::new_without_usd_value(
                        &amm_pool,
                        position.id.0,
                        position.owner.0,
                        campaign_start_timestamp,
                        lower_tick,
                        upper_tick,
                        position.liquidity.0,
                    )
                    .map_err(FetchAmmPoolPositionsAtBlockError::Instantiate)?,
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
        pool_id: PoolId,
    ) -> Result<Vec<AmmPoolUpdate>, Box<dyn std::error::Error + Sync + Send>> {
        if to <= from {
            return Err(FetchAmmPoolUpdatesInRangeError::InvalidRange(to, from).into());
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 3;

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(
            from.try_into()
                .map_err(FetchAmmPoolUpdatesInRangeError::ConvertNaiveDateTime)?,
        ));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(
            to.try_into()
                .map_err(FetchAmmPoolUpdatesInRangeError::ConvertNaiveDateTime)?,
        ));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();
        let mut last_tick_update_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .0
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                    last_tick_update_id: Some(last_tick_update_id.clone().into()),
                }))
                .await
                .map_err(FetchAmmPoolUpdatesInRangeError::Query)?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.tick_moving_swaps.last() {
                last_tick_update_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size as usize
                && response.liquidity_transfers.len() < page_size as usize
                && response.tick_moving_swaps.len() < page_size as usize;

            for liquidity_change in response.liquidity_changes.into_iter() {
                if !liquidity_change.position.direct {
                    updates.push(SortableUpdate {
                        update_id: liquidity_change.id.0,
                        update: AmmPoolUpdate {
                            timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)
                                .map_err(FetchAmmPoolUpdatesInRangeError::ConvertTimestamp)?,
                            payload: AmmPoolUpdatePayload::Liquidity {
                                position_id: liquidity_change.position.id.0,
                                owner: liquidity_change.position.owner.0,
                                lower_tick: liquidity_change
                                    .position
                                    .lower_tick
                                    .0
                                    .try_into()
                                    .map_err(FetchAmmPoolUpdatesInRangeError::ConvertTick)?,
                                upper_tick: liquidity_change
                                    .position
                                    .upper_tick
                                    .0
                                    .try_into()
                                    .map_err(FetchAmmPoolUpdatesInRangeError::ConvertTick)?,
                                delta: liquidity_change.delta.0,
                            },
                        },
                    });
                }
            }

            for liquidity_transfer in response.liquidity_transfers.into_iter() {
                if !liquidity_transfer.position.direct {
                    updates.push(SortableUpdate {
                        update_id: liquidity_transfer.id.0,
                        update: AmmPoolUpdate {
                            timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)
                                .map_err(FetchAmmPoolUpdatesInRangeError::ConvertTimestamp)?,
                            payload: AmmPoolUpdatePayload::Transfer {
                                position_id: liquidity_transfer.position.id.0,
                                to: liquidity_transfer.to.0,
                            },
                        },
                    });
                }
            }

            for tick_moving_swap in response.tick_moving_swaps.into_iter() {
                updates.push(SortableUpdate {
                    update_id: tick_moving_swap.id.0,
                    update: AmmPoolUpdate {
                        timestamp: u256_to_naive_date_time(tick_moving_swap.timestamp.0)
                            .map_err(FetchAmmPoolUpdatesInRangeError::ConvertTimestamp)?,
                        payload: AmmPoolUpdatePayload::Tick(
                            tick_moving_swap
                                .new_tick
                                .0
                                .try_into()
                                .map_err(FetchAmmPoolUpdatesInRangeError::ConvertTick)?,
                        ),
                    },
                });
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.update_id.clone());

        Ok(updates.into_iter().map(|update| update.update).collect())
    }
}
