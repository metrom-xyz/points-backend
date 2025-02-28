use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::{Address, BigIntConversionError, I256, U256};
use chrono::{NaiveDateTime, Utc};
use metrom_commons::types::LightBlock;
use thiserror::Error;

use crate::{
    amms_registry::{AmmsRegistry, AmmsRegistryError},
    db::ReadDbError,
    distributor::AmmPoolPositionsDistributor,
    subgraphs::amm::{FetchAmmPoolPositionsAtBlockError, FetchAmmPoolUpdatesInRangeError},
    types::{
        campaign::{Campaign, PoolId},
        positions::{AmmPool, AmmPoolPosition, BasePosition},
        updates::AmmPoolUpdatePayload,
    },
    utils::{amm_pool_position_weight, HumanizeAmountError},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessAmmPoolLiquidityCampaignError {
    #[error("Could not get AMM subgraph client from registry")]
    UnsupportedDex(#[source] AmmsRegistryError),
    #[error("Could not fetch initial AMM pool state and positions for campaign with id {0}")]
    FetchInitialPoolAndPositions(#[source] FetchAmmPoolPositionsAtBlockError),
    #[error("Could not fetch AMM pool state and positions for campaign with id {0}")]
    GetPoolAndPositions(#[source] ReadDbError),
    #[error("Could not get weight for position with id {0}")]
    GetWeight(#[source] HumanizeAmountError),
    #[error("Could not fetch and process the campaign's debt updates")]
    FetchUpdatesInRange(#[source] FetchAmmPoolUpdatesInRangeError),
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
    brand: &String,
    pool_id: PoolId,
) -> Result<
    (
        Option<AmmPool>,
        Vec<BasePosition>,
        Vec<AmmPoolPosition>,
        HashMap<Address, f64>,
    ),
    ProcessAmmPoolLiquidityCampaignError,
> {
    let amm_subgraph_client = amms_registry
        .try_get(brand)
        .map_err(ProcessAmmPoolLiquidityCampaignError::UnsupportedDex)?;

    let (amm_pool, positions) = if let Some(activation_block) = activation_block {
        amm_subgraph_client
            .fetch_amm_pool_and_positions_at_block(activation_block.number, campaign.from, pool_id)
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::FetchInitialPoolAndPositions)?
    } else {
        db.get_campaign_amm_pool_and_positions(campaign.chain_id, campaign.id)
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::GetPoolAndPositions)?
    };

    let mut distributor =
        AmmPoolPositionsDistributor::from_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_amm_pool_updates_in_range(from, to, pool_id)
        .await
        .map_err(ProcessAmmPoolLiquidityCampaignError::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.payload {
            AmmPoolUpdatePayload::Liquidity {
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

                        position.base.weight = amm_pool_position_weight(position, amm_pool)
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetWeight)?;

                        if previous_weight == 0.0 && position.base.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.base.minimum_weight = position.base.weight;
                            position.base.accrued_for_seconds = 0;
                            position.base.last_accrued_at = Utc::now().naive_utc();
                        } else if position.base.weight < position.base.minimum_weight {
                            position.base.minimum_weight = position.base.weight;
                        }
                    }
                    Entry::Vacant(entry) => {
                        let resolved_delta: U256 = delta
                            .try_into()
                            .map_err(ProcessAmmPoolLiquidityCampaignError::NegativeRemoval)?;

                        entry.insert(
                            AmmPoolPosition::new_without_usd_value(
                                amm_pool,
                                position_id,
                                owner,
                                update.timestamp,
                                lower_tick,
                                upper_tick,
                                resolved_delta,
                            )
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetWeight)?,
                        );
                    }
                };
            }
            AmmPoolUpdatePayload::Transfer { position_id, to } => {
                let (position, _) = distributor.position_by_id_with_extra_data_mut(position_id);
                if let Entry::Occupied(entry) = position {
                    entry.into_mut().base.owner = to;
                }
            }
            AmmPoolUpdatePayload::Tick(new_tick) => distributor.extra_data_mut().tick = new_tick,
        }
    }

    let (amm_pool, updated_amm_pool_positions, distributions) = distributor.finalize(to);

    Ok((
        Some(amm_pool),
        vec![],
        updated_amm_pool_positions,
        distributions,
    ))
}

#[cfg(test)]
mod test {
    use super::*;

    use crate::types::campaign::{AmmPoolTarget, CampaignTarget};

    #[cfg_attr(test, mockall_double::double)]
    use crate::subgraphs::amm::AmmSubgraphClient;

    macro_rules! test_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                multipliers: [$({
                    interval_seconds: $campaign_multiplier_interval_seconds:expr,
                    factor: $campaign_multiplier_factor:expr
                }),*]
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
                positions.push(AmmPoolPosition {
                    base: BasePosition {
                        id: id.into(),
                        owner: $position_owner,
                        accrued_for_seconds: 0,
                        last_accrued_at: chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc(),
                        previously_accrued: 0.0,
                        weight: $position_weight,
                        minimum_weight: $position_minimum_weight,
                    },
                    lower_tick: $position_lower_tick,
                    upper_tick: $position_upper_tick,
                    liquidity: $position_liquidity,
                });
            )*

            let amm_pool = AmmPool {
                token0_decimals: $amm_pool_token0_decimals,
                token1_decimals: $amm_pool_token1_decimals,
                tick: $amm_pool_tick,
            };

            let mut db = Db::default();
            db.expect_get_campaign_amm_pool_and_positions()
                .times(1)
                .withf(move |arg_chain_id, arg_campaign_id| {
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_campaign_id, campaign_id);
                    true
                })
                .return_once(move |_, _| Ok((amm_pool, positions)));

            let pool_id = PoolId::B256(alloy::primitives::B256::random());
            let mut amm_subgraph_client = AmmSubgraphClient::default();
            amm_subgraph_client.expect_fetch_amm_pool_updates_in_range()
                .times(1)
                .withf(move |arg_from, arg_to, _| {
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                })
                .return_once(move |_, _, _| Ok(vec![$($update),*]));

            let mut amms_registry = AmmsRegistry::default();
            let brand: String = "foo".into();
            amms_registry.add(brand.clone(), amm_subgraph_client);

            let mut multipliers = std::collections::BTreeMap::new();
            $(multipliers.insert($campaign_multiplier_interval_seconds, $campaign_multiplier_factor);)*

            let (_, _, _, mut distributions) = process_amm_pool_liquidity_campaign(
                Arc::new(db),
                Arc::new(amms_registry),
                &Campaign {
                    chain_id,
                    id: campaign_id,
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: CampaignTarget::AmmPoolLiquidity(AmmPoolTarget { brand: brand.clone(), pool_id }),
                    multipliers,
                },
                None,
                from,
                to,
                &brand,
                pool_id
            )
            .await
            .unwrap();

            $(
                assert_eq!(
                    distributions.remove(&$distribution_account_assertion).unwrap(),
                    $distribution_amount_assertion
                );
            )*
        };
    }

    #[tokio::test]
    async fn test_single_position() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                multipliers: [{ interval_seconds: 5, factor: 1.0 }]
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
        
        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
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
            distributions: [{ account: position_owner, amount: 3000.0 }]
        });
        
        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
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
            distributions: [{ account: position_owner, amount: 5000.0 }]
        });
    }

    #[tokio::test]
    async fn test_multiple_position() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                multipliers: [{ interval_seconds: 5, factor: 1.0 }]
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

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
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
                { account: first_owner, amount: 3000.0 },
                { account: second_owner, amount: 1500.0 }
            ]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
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
                { account: first_owner, amount: 5000.0 },
                { account: second_owner, amount: 2500.0 }
            ]
        });
    }
}
