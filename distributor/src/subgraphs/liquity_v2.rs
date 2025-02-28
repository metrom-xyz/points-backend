use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{
        liquity_v2_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
    },
    utils::{u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use ruint::ToUintError;
use thiserror::Error;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraphs::SortableUpdate,
    types::{
        positions::BasePosition,
        updates::{DebtUpdate, DebtUpdatePayload, StabilityPoolUpdate},
    },
    utils::{humanize_i256, humanize_u256, HumanizeAmountError},
};

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct DebtTrove {
    id: SerdeBytes,
    owner: SerdeAddress,
    minted_debt: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct DebtChangeTrove {
    id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "MintedDebtChange")]
struct DebtChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    trove: DebtChangeTrove,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct WrappedTroveId {
    id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "TroveTransfer")]
struct TroveTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    trove: WrappedTroveId,
    to: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "StabilityPoolPosition")]
struct StabilityPoolPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "StabilityPoolPosition")]
struct StabilityPoolDebtChangePosition {
    id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "StabilityPoolDebtChange"
)]
struct StabilityPoolDebtChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    position: StabilityPoolDebtChangePosition,
    delta: SerdeI256,
}

// debt troves at block by collateral query structs

#[derive(QueryVariables, Debug)]
struct DebtTrovesByCollateralVariables {
    block: i32,
    page_size: i32,
    debt_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "DebtTrovesByCollateralVariables"
)]
struct DebtTrovesByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, mintedDebt_gt: $debt_gt, collateral: $collateral }
    )]
    troves: Vec<DebtTrove>,
}

// debt updates in range by collateral query structs

#[derive(QueryVariables, Debug)]
struct DebtChangesInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_minted_debt_change_id: Option<SerdeBytes>,
    last_trove_transfer_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "DebtChangesInRangeByCollateralVariables"
)]
struct DebtChangesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_minted_debt_change_id,
            collateral: $collateral,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    minted_debt_changes: Vec<DebtChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_trove_transfer_id,
            trove_: { collateral: $collateral },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    trove_transfers: Vec<TroveTransfer>,
}

// stability pool positions at block by collateral query structs

#[derive(QueryVariables, Debug)]
struct StabilityPoolPositionsByCollateralVariables {
    block: i32,
    page_size: i32,
    tvl_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolPositionsByCollateralVariables"
)]
struct StabilityPoolPositionsByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt, collateral: $collateral }
    )]
    stability_pool_positions: Vec<StabilityPoolPosition>,
}

// stability pool updates in range by collateral query structs

#[derive(QueryVariables, Debug)]
struct StabilityPoolUpdatesInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolUpdatesInRangeByCollateralVariables"
)]
struct StabilityPoolUpdatesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            collateral: $collateral,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    stability_pool_debt_changes: Vec<StabilityPoolDebtChange>,
}

#[derive(Error, Debug)]
pub enum LiquityV2SubgraphClientError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("An error occurred while humanizing an amount")]
    HumanizeAmount(#[source] HumanizeAmountError),
    #[error("An error occurred while converting an i64 to an U256")]
    ConvertI64ToU256(#[source] ToUintError<U256>),
    #[error("An error occurred while converting an U256 to a NaiveDateTime")]
    ConvertU256ToNaiveDateTime(#[source] NaiveDateTimeFromU256Error),
    #[error("Invalid time range given: {0} comes before or is the same as {1}")]
    InvalidRange(NaiveDateTime, NaiveDateTime),
}

pub struct LiquityV2SubgraphClient(SubgraphClient);

#[cfg_attr(test, mockall::automock)]
impl LiquityV2SubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }

    pub async fn fetch_debt_positions_at_block(
        &self,
        block_number: i64,
        campaign_start_timestamp: NaiveDateTime,
        collateral: Address,
    ) -> Result<Vec<BasePosition>, LiquityV2SubgraphClientError> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let troves = self
                .0
                .query(DebtTrovesByCollateralQuery::build(
                    DebtTrovesByCollateralVariables {
                        block: block_number as i32,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(last_id.into()),
                        debt_gt: Some(U256::ZERO.into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .await
                .map_err(LiquityV2SubgraphClientError::Query)?
                .troves;

            last_id = if troves.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                troves.last().unwrap().id.0.clone()
            };

            for trove in troves.into_iter() {
                let weight = humanize_u256(trove.minted_debt.0, 18)
                    .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?;

                positions.push(BasePosition {
                    id: trove.id.0,
                    owner: trove.owner.0,
                    accrued_for_seconds: 0,
                    last_accrued_at: campaign_start_timestamp,
                    previously_accrued: 0.0,
                    weight,
                    minimum_weight: weight,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    pub async fn fetch_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> Result<Vec<DebtUpdate>, LiquityV2SubgraphClientError> {
        if to <= from {
            return Err(LiquityV2SubgraphClientError::InvalidRange(to, from));
        }

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(
            from.try_into()
                .map_err(LiquityV2SubgraphClientError::ConvertI64ToU256)?,
        ));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(
            to.try_into()
                .map_err(LiquityV2SubgraphClientError::ConvertI64ToU256)?,
        ));

        const PAGE_SIZE: i32 = SUBGRAPH_PAGE_SIZE / 2;

        let mut last_minted_debt_change_id = Bytes::new();
        let mut last_trove_transfer_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .0
                .query(DebtChangesInRangeByCollateralQuery::build(
                    DebtChangesInRangeByCollateralVariables {
                        from,
                        to,
                        page_size: PAGE_SIZE,
                        last_minted_debt_change_id: Some(last_minted_debt_change_id.clone().into()),
                        last_trove_transfer_id: Some(last_trove_transfer_id.clone().into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .await
                .map_err(LiquityV2SubgraphClientError::Query)?;

            let minted_debt_changes = response.minted_debt_changes;
            let trove_transfers = response.trove_transfers;

            if let Some(last) = minted_debt_changes.last() {
                last_minted_debt_change_id = last.id.0.clone();
            }
            if let Some(last) = trove_transfers.last() {
                last_trove_transfer_id = last.id.0.clone();
            }

            let should_break = minted_debt_changes.len() < PAGE_SIZE as usize
                && trove_transfers.len() < PAGE_SIZE as usize;

            for minted_debt_change in minted_debt_changes.into_iter() {
                updates.push(SortableUpdate {
                    update_id: minted_debt_change.id.0,
                    update: DebtUpdate {
                        position_id: minted_debt_change.trove.id.0,
                        timestamp: u256_to_naive_date_time(minted_debt_change.timestamp.0)
                            .map_err(LiquityV2SubgraphClientError::ConvertU256ToNaiveDateTime)?,
                        payload: DebtUpdatePayload::Change {
                            owner: minted_debt_change.trove.owner.0,
                            delta: humanize_i256(minted_debt_change.delta.0, 18)
                                .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?,
                        },
                    },
                });
            }

            for trove_transfer in trove_transfers.into_iter() {
                updates.push(SortableUpdate {
                    update_id: trove_transfer.id.0,
                    update: DebtUpdate {
                        timestamp: u256_to_naive_date_time(trove_transfer.timestamp.0)
                            .map_err(LiquityV2SubgraphClientError::ConvertU256ToNaiveDateTime)?,
                        position_id: trove_transfer.trove.id.0,
                        payload: DebtUpdatePayload::TroveTransfer {
                            to: trove_transfer.to.0,
                        },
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

    pub async fn fetch_stability_pool_positions_at_block(
        &self,
        block_number: i64,
        campaign_start_timestamp: NaiveDateTime,
        collateral: Address,
    ) -> Result<Vec<BasePosition>, LiquityV2SubgraphClientError> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let subgraph_positions = self
                .0
                .query(StabilityPoolPositionsByCollateralQuery::build(
                    StabilityPoolPositionsByCollateralVariables {
                        block: block_number as i32,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(last_id.into()),
                        tvl_gt: Some(U256::ZERO.into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .await
                .map_err(LiquityV2SubgraphClientError::Query)?
                .stability_pool_positions;

            last_id = if subgraph_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                let weight = humanize_u256(subgraph_position.tvl.0, 18)
                    .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?;

                positions.push(BasePosition {
                    id: subgraph_position.id.0,
                    owner: subgraph_position.owner.0,
                    accrued_for_seconds: 0,
                    last_accrued_at: campaign_start_timestamp,
                    previously_accrued: 0.0,
                    weight,
                    minimum_weight: weight,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    pub async fn fetch_stability_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> Result<Vec<StabilityPoolUpdate>, LiquityV2SubgraphClientError> {
        if to <= from {
            return Err(LiquityV2SubgraphClientError::InvalidRange(to, from));
        }

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(
            from.try_into()
                .map_err(LiquityV2SubgraphClientError::ConvertI64ToU256)?,
        ));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(
            to.try_into()
                .map_err(LiquityV2SubgraphClientError::ConvertI64ToU256)?,
        ));

        let mut last_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let stability_pool_debt_changes = self
                .0
                .query(StabilityPoolUpdatesInRangeByCollateralQuery::build(
                    StabilityPoolUpdatesInRangeByCollateralVariables {
                        from,
                        to,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(last_id.clone().into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .await
                .map_err(LiquityV2SubgraphClientError::Query)?
                .stability_pool_debt_changes;

            last_id = if stability_pool_debt_changes.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                stability_pool_debt_changes.last().unwrap().id.0.clone()
            };

            for stability_pool_debt_change in stability_pool_debt_changes.into_iter() {
                updates.push(SortableUpdate {
                    update_id: stability_pool_debt_change.id.0,
                    update: StabilityPoolUpdate {
                        position_id: stability_pool_debt_change.position.id.0,
                        timestamp: u256_to_naive_date_time(stability_pool_debt_change.timestamp.0)
                            .map_err(LiquityV2SubgraphClientError::ConvertU256ToNaiveDateTime)?,
                        owner: stability_pool_debt_change.position.owner.0,
                        delta: humanize_i256(stability_pool_debt_change.delta.0, 18)
                            .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?,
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
