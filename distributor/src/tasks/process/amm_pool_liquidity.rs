use std::{collections::hash_map::Entry, sync::Arc};

use alloy::primitives::{BigIntConversionError, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{amm::Amm, amm_pool_id::AmmPoolId, LightBlock};
use ruint::FromUintError;
use thiserror::Error;

use crate::{
    amms_registry::{AmmsRegistry, AmmsRegistryError},
    db::ReadDbError,
    distributor::Distributor,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition},
        updates::{
            ConcentratedLiquidityAmmPoolUpdatePayload, FullRangeLiquidityAmmPoolUpdatePayload,
        },
    },
    utils::{
        concentrated_amm_pool_position_weight, full_range_amm_pool_position_weight,
        HumanizeAmountError,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessAmmPoolLiquidityCampaignError {
    #[error("AMM {0} is not supported")]
    UnsupportedAmm(Amm),
    #[error("Could not get AMM subgraph client from registry")]
    UnsupportedDex(#[source] AmmsRegistryError),
    #[error("Could not fetch initial AMM pool state and positions for campaign with id {0}")]
    FetchInitialPoolAndPositions(#[source] Box<dyn std::error::Error + Sync + Send>),
    #[error("Could not fetch AMM pool state and positions for campaign with id {0}")]
    GetPoolAndPositions(#[source] ReadDbError),
    #[error("Could not get weight for concentrated liquidity position with id {0}")]
    GetConcentratedWeight(#[source] HumanizeAmountError),
    #[error("Could not get weight for full range liquidity position with id {0}")]
    GetFullRangeWeight(#[source] FromUintError<i32>),
    #[error("Could not fetch and process the campaign's debt updates")]
    FetchUpdatesInRange(#[source] Box<dyn std::error::Error + Sync + Send>),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeRemoval(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    RemoveMoreThanAllowed,
}

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amms_registry: Arc<AmmsRegistry>,
    campaign: &Campaign,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    amm: Amm,
    dex: &String,
    pool_id: AmmPoolId,
) -> Result<ProcessedCampaign, ProcessAmmPoolLiquidityCampaignError> {
    match amm {
        Amm::Croc => {
            process_concentrated_amm_pool_liquidity_campaign(
                db.clone(),
                amms_registry.clone(),
                campaign,
                activation_block,
                from,
                to,
                amm,
                dex,
                pool_id,
            )
            .await
        }
        Amm::Curve => {
            process_full_range_amm_pool_liquidity_campaign(
                db.clone(),
                amms_registry.clone(),
                campaign,
                activation_block,
                from,
                to,
                amm,
                dex,
                pool_id,
            )
            .await
        }
        Amm::ConcentratedLiquidityV3 | Amm::StableSwap => {
            Err(ProcessAmmPoolLiquidityCampaignError::UnsupportedAmm(amm))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_concentrated_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amms_registry: Arc<AmmsRegistry>,
    campaign: &Campaign,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    amm: Amm,
    dex: &String,
    pool_id: AmmPoolId,
) -> Result<ProcessedCampaign, ProcessAmmPoolLiquidityCampaignError> {
    let amm_subgraph_client = amms_registry
        .try_get_concentrated(dex, amm)
        .map_err(ProcessAmmPoolLiquidityCampaignError::UnsupportedDex)?;

    let (amm_pool, positions) = if let Some(activation_block) = activation_block {
        amm_subgraph_client
            .fetch_amm_pool_and_positions_at_block(activation_block.number, campaign.from, pool_id)
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::FetchInitialPoolAndPositions)?
    } else {
        db.get_campaign_concentrated_liquidity_amm_pool_and_positions(
            campaign.chain_id,
            campaign.id,
        )
        .await
        .map_err(ProcessAmmPoolLiquidityCampaignError::GetPoolAndPositions)?
    };

    let mut distributor =
        Distributor::from_concentrated_liquidity_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_amm_pool_updates_in_range(from, to, pool_id)
        .await
        .map_err(ProcessAmmPoolLiquidityCampaignError::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.payload {
            ConcentratedLiquidityAmmPoolUpdatePayload::Liquidity {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                delta,
            } => {
                let (position, amm_pool) =
                    distributor.position_by_id_with_extra_data_mut(position_id.clone());

                match position {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let previous_weight = position.base.weight;

                        let absolute_delta: U256 = delta.abs().try_into().map_err(|err| {
                            ProcessAmmPoolLiquidityCampaignError::InvalidDelta(delta, err)
                        })?;

                        if delta.is_negative() {
                            position.liquidity =
                                position.liquidity.checked_sub(absolute_delta).ok_or(
                                    ProcessAmmPoolLiquidityCampaignError::RemoveMoreThanAllowed,
                                )?;
                        } else {
                            position.liquidity += absolute_delta;
                        }

                        position.base.weight = concentrated_amm_pool_position_weight(
                            position, amm_pool,
                        )
                        .map_err(ProcessAmmPoolLiquidityCampaignError::GetConcentratedWeight)?;

                        if previous_weight == 0.0 && position.base.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.base.minimum_weight = position.base.weight;
                            position.base.last_accrued_at = update.timestamp;
                        } else if position.base.weight < position.base.minimum_weight {
                            position.base.minimum_weight = position.base.weight;
                        }
                    }
                    Entry::Vacant(entry) => {
                        let resolved_delta: U256 = delta
                            .try_into()
                            .map_err(ProcessAmmPoolLiquidityCampaignError::NegativeRemoval)?;

                        entry.insert(
                            ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                                amm_pool,
                                position_id,
                                owner,
                                update.timestamp,
                                lower_tick,
                                upper_tick,
                                resolved_delta,
                            )
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetConcentratedWeight)?,
                        );
                    }
                };
            }
            ConcentratedLiquidityAmmPoolUpdatePayload::Transfer { position_id, to } => {
                let (position, _) = distributor.position_by_id_with_extra_data_mut(position_id);
                if let Entry::Occupied(entry) = position {
                    entry.into_mut().base.owner = to;
                }
            }
            ConcentratedLiquidityAmmPoolUpdatePayload::Tick(new_tick) => {
                distributor.extra_data_mut().tick = new_tick
            }
        }
    }

    let (amm_pool, updated_amm_pool_positions, distributions) = distributor.finalize(to);

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: Some(amm_pool),
        full_range_liquidity_amm_pool: None,
        base_positions: vec![],
        concentrated_liquidity_amm_pool_positions: updated_amm_pool_positions,
        full_range_liquidity_amm_pool_positions: vec![],
        point_distributions: distributions,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn process_full_range_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amms_registry: Arc<AmmsRegistry>,
    campaign: &Campaign,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    amm: Amm,
    dex: &String,
    pool_id: AmmPoolId,
) -> Result<ProcessedCampaign, ProcessAmmPoolLiquidityCampaignError> {
    let amm_subgraph_client = amms_registry
        .try_get_full_range(dex, amm)
        .map_err(ProcessAmmPoolLiquidityCampaignError::UnsupportedDex)?;

    let (amm_pool, positions) = if let Some(activation_block) = activation_block {
        amm_subgraph_client
            .fetch_amm_pool_and_positions_at_block(activation_block.number, campaign.from, pool_id)
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::FetchInitialPoolAndPositions)?
    } else {
        db.get_campaign_full_range_liquidity_amm_pool_and_positions(campaign.chain_id, campaign.id)
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::GetPoolAndPositions)?
    };

    let mut distributor =
        Distributor::from_full_range_liquidity_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_amm_pool_updates_in_range(from, to, pool_id)
        .await
        .map_err(ProcessAmmPoolLiquidityCampaignError::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.payload {
            FullRangeLiquidityAmmPoolUpdatePayload::Liquidity { owner, delta } => {
                let (position, amm_pool) =
                    distributor.position_by_id_with_extra_data_mut(owner.0.into());

                match position {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let previous_weight = position.base.weight;

                        let absolute_delta: U256 = delta.abs().try_into().map_err(|err| {
                            ProcessAmmPoolLiquidityCampaignError::InvalidDelta(delta, err)
                        })?;

                        if delta.is_negative() {
                            position.liquidity =
                                position.liquidity.checked_sub(absolute_delta).ok_or(
                                    ProcessAmmPoolLiquidityCampaignError::RemoveMoreThanAllowed,
                                )?;
                        } else {
                            position.liquidity += absolute_delta;
                        }

                        position.base.weight = full_range_amm_pool_position_weight(
                            position, amm_pool,
                        )
                        .map_err(ProcessAmmPoolLiquidityCampaignError::GetFullRangeWeight)?;

                        if previous_weight == 0.0 && position.base.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.base.minimum_weight = position.base.weight;
                            position.base.last_accrued_at = update.timestamp;
                        } else if position.base.weight < position.base.minimum_weight {
                            position.base.minimum_weight = position.base.weight;
                        }
                    }
                    Entry::Vacant(entry) => {
                        let resolved_delta: U256 = delta
                            .try_into()
                            .map_err(ProcessAmmPoolLiquidityCampaignError::NegativeRemoval)?;

                        entry.insert(
                            FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                amm_pool,
                                owner,
                                update.timestamp,
                                resolved_delta,
                            )
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetFullRangeWeight)?,
                        );
                    }
                };
            }
            FullRangeLiquidityAmmPoolUpdatePayload::Transfer { from, to, amount } => {
                let (from_position, _) =
                    distributor.position_by_id_with_extra_data_mut(from.0.into());
                if let Entry::Occupied(entry) = from_position {
                    entry.into_mut().liquidity -= amount;

                    let (to_position, amm_pool) =
                        distributor.position_by_id_with_extra_data_mut(to.0.into());
                    match to_position {
                        Entry::Vacant(entry) => {
                            entry.insert(
                                FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                    amm_pool,
                                    to,
                                    update.timestamp,
                                    amount,
                                )
                                .map_err(
                                    ProcessAmmPoolLiquidityCampaignError::GetFullRangeWeight,
                                )?,
                            );
                        }
                        Entry::Occupied(entry) => {
                            entry.into_mut().liquidity += amount;
                        }
                    }
                }
            }
        }
    }

    let (amm_pool, updated_amm_pool_positions, distributions) = distributor.finalize(to);

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: None,
        full_range_liquidity_amm_pool: Some(amm_pool),
        base_positions: vec![],
        concentrated_liquidity_amm_pool_positions: vec![],
        full_range_liquidity_amm_pool_positions: updated_amm_pool_positions,
        point_distributions: distributions,
    })
}

#[cfg(test)]
mod test {
    use alloy::primitives::Address;

    use super::*;

    use crate::types::{
        campaign::{AmmPoolLiquidityTarget, CampaignTarget},
        positions::{BasePosition, ConcentratedLiquidityAmmPool},
    };

    #[cfg_attr(test, mockall_double::double)]
    use crate::subgraphs::amms::ConcentratedLiquidityAmmSubgraphClient;

    macro_rules! test_concentrated_liquidity_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr
            },
            amm_pool: {
                token0_decimals: $amm_pool_token0_decimals:expr,
                token1_decimals: $amm_pool_token1_decimals:expr,
                tick: $amm_pool_tick:expr
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr,
                lower_tick: $position_lower_tick:expr,
                upper_tick: $position_upper_tick:expr,
                liquidity: $position_liquidity:expr
            }),*],
            updates: [$($update:expr),*],
            distributions: [$({
                account: $distribution_account_assertion:expr,
                amount: $distribution_amount_assertion:expr
            }),*]
        }) => {
            let chain_id = 1;
            let campaign_id = 1;
            let from = chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc();
            let to = chrono::DateTime::from_timestamp($campaign_to, 0).unwrap().naive_utc();

            let mut positions = vec![];
            $(
                let id = alloy::primitives::B256::random().0;
                positions.push(ConcentratedLiquidityAmmPoolPosition {
                    base: BasePosition {
                        id: id.into(),
                        owner: $position_owner,
                        last_accrued_at: chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc(),
                        weight: $position_weight,
                        minimum_weight: $position_minimum_weight,
                    },
                    lower_tick: $position_lower_tick,
                    upper_tick: $position_upper_tick,
                    liquidity: $position_liquidity,
                });
            )*

            let amm_pool = ConcentratedLiquidityAmmPool {
                token0_decimals: $amm_pool_token0_decimals,
                token1_decimals: $amm_pool_token1_decimals,
                tick: $amm_pool_tick,
            };

            let mut db = Db::default();
            db.expect_get_campaign_concentrated_liquidity_amm_pool_and_positions()
                .times(1)
                .withf(move |arg_chain_id, arg_campaign_id| {
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_campaign_id, campaign_id);
                    true
                })
                .return_once(move |_, _| Ok((amm_pool, positions)));

            let pool_id = AmmPoolId::B256(alloy::primitives::B256::random());
            let mut amm_subgraph_client = ConcentratedLiquidityAmmSubgraphClient::default();
            amm_subgraph_client.expect_fetch_amm_pool_updates_in_range()
                .times(1)
                .withf(move |arg_from, arg_to, _| {
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                })
                .return_once(move |_, _, _| Ok(vec![$($update),*]));

            let mut amms_registry = AmmsRegistry::default();
            let dex: String = "foo".into();
            let amm = Amm::Croc;
            amms_registry.add_concentrated(dex.clone(), amm, Box::new(amm_subgraph_client));

            let mut processed = process_amm_pool_liquidity_campaign(
                Arc::new(db),
                Arc::new(amms_registry),
                &Campaign {
                    chain_id,
                    id: campaign_id,
                    brand: "foo".into(),
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: CampaignTarget::AmmPoolLiquidity(AmmPoolLiquidityTarget { dex: dex.clone(), amm, pool_id }),
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                None,
                from,
                to,
                amm,
                &dex,
                pool_id
            )
            .await
            .unwrap();

            $(
                assert_eq!(
                    processed.point_distributions.remove(&$distribution_account_assertion).unwrap(),
                    $distribution_amount_assertion
                );
            )*
        };
    }

    #[tokio::test]
    async fn test_single_position() {
        let position_owner = Address::random();

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 7,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0_decimals: 18,
                token1_decimals: 18,
                tick: 0
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0_decimals: 18,
                token1_decimals: 18,
                tick: 0
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0_decimals: 18,
                token1_decimals: 18,
                tick: 0
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });
    }

    #[tokio::test]
    async fn test_multiple_position() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 7,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0_decimals: 18,
                token1_decimals: 18,
                tick: 0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0_decimals: 18,
                token1_decimals: 18,
                tick: 0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 2000.0 },
                { account: second_owner, amount: 1000.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0_decimals: 18,
                token1_decimals: 18,
                tick: 0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 },
                { account: second_owner, amount: 2000.0 }
            ]
        });
    }
}
