use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::Address;
use chrono::{NaiveDateTime, Utc};
use metrom_commons::types::LightBlock;
use thiserror::Error;

use crate::{
    db::ReadDbError,
    distributor::BasePositionsDistributor,
    subgraphs::liquity_v2::LiquityV2SubgraphClientError,
    types::{
        campaign::{Campaign, CampaignTarget, CollateralTarget},
        positions::{AmmPool, AmmPoolPosition, BasePosition},
        updates::DebtUpdatePayload,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::{db::Db, subgraphs::liquity_v2::LiquityV2SubgraphClient};

#[derive(Error, Debug)]
pub enum ProcessBaseCampaignError {
    #[error("Could not fetch initial positions for campaign with id {0}")]
    FetchInitialPositions(LiquityV2SubgraphClientError),
    #[error("Could not fetch positions for campaign with id {0}")]
    GetPositions(ReadDbError),
    #[error("Could not fetch and process the campaign's debt updates")]
    FetchAndProcessDebtUpdates(#[source] FetchAndProcessDebtUpdates),
    #[error("Could not fetch and process the campaign's stability pool updates")]
    FetchAndProcessStabilityPoolUpdates(#[source] FetchAndProcessStabilityPoolUpdates),
}

pub async fn process_base_campaign(
    db: Arc<Db>,
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    campaign: &Campaign,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    target: &CollateralTarget,
) -> Result<
    (
        Option<AmmPool>,
        Vec<BasePosition>,
        Vec<AmmPoolPosition>,
        HashMap<Address, f64>,
    ),
    ProcessBaseCampaignError,
> {
    let positions = if let Some(activation_block) = activation_block {
        if let CampaignTarget::Debt(_) = campaign.target {
            liquity_v2_subgraph_client
                .fetch_debt_positions_at_block(
                    activation_block.number,
                    campaign.from,
                    target.collateral,
                )
                .await
                .map_err(ProcessBaseCampaignError::FetchInitialPositions)?
        } else {
            liquity_v2_subgraph_client
                .fetch_stability_pool_positions_at_block(
                    activation_block.number,
                    campaign.from,
                    target.collateral,
                )
                .await
                .map_err(ProcessBaseCampaignError::FetchInitialPositions)?
        }
    } else {
        db.get_campaign_base_positions(campaign.chain_id, campaign.id)
            .await
            .map_err(ProcessBaseCampaignError::GetPositions)?
    };

    let mut distributor = BasePositionsDistributor::from_base_positions(campaign, positions);

    if let CampaignTarget::Debt(_) = campaign.target {
        fetch_and_process_debt_updates(
            liquity_v2_subgraph_client,
            from,
            to,
            target.collateral,
            &mut distributor,
        )
        .await
        .map_err(ProcessBaseCampaignError::FetchAndProcessDebtUpdates)?;
    } else {
        fetch_and_process_stability_pool_updates(
            liquity_v2_subgraph_client,
            from,
            to,
            target.collateral,
            &mut distributor,
        )
        .await
        .map_err(ProcessBaseCampaignError::FetchAndProcessStabilityPoolUpdates)?;
    }

    let (_, updated_debt_positions, distributions) = distributor.finalize(to);

    Ok((None, updated_debt_positions, vec![], distributions))
}

#[derive(Error, Debug)]
pub enum FetchAndProcessDebtUpdates {
    #[error("Could not fetch the on-chain debt updates in range")]
    FetchUpdatesInRange(#[source] LiquityV2SubgraphClientError),
    #[error("The provided delta causes the position's weight to become negative")]
    NegativeDebtUpdate,
    #[error("A position was seemingly created with a negative debt")]
    NegativeBasePosition,
}

async fn fetch_and_process_debt_updates(
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    collateral: Address,
    distributor: &mut BasePositionsDistributor<'_>,
) -> Result<(), FetchAndProcessDebtUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_debt_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessDebtUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.payload {
            DebtUpdatePayload::Change { owner, delta } => {
                match distributor.position_by_id_mut(update.position_id.clone()) {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let previous_weight = position.weight;

                        position.weight += delta;
                        if position.weight < 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeDebtUpdate);
                        }

                        if previous_weight == 0.0 && position.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.minimum_weight = position.weight;
                            position.accrued_for_seconds = 0;
                            position.last_accrued_at = Utc::now().naive_utc();
                        } else if position.weight < position.minimum_weight {
                            position.minimum_weight = position.weight;
                        }
                    }
                    Entry::Vacant(entry) => {
                        if delta <= 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeBasePosition);
                        }

                        entry.insert(BasePosition {
                            id: update.position_id,
                            owner,
                            accrued_for_seconds: 0,
                            last_accrued_at: update.timestamp,
                            previously_accrued: 0.0,
                            weight: delta,
                            minimum_weight: delta,
                        });
                    }
                };
            }
            DebtUpdatePayload::TroveTransfer { to } => {
                if let Entry::Occupied(entry) = distributor.position_by_id_mut(update.position_id) {
                    entry.into_mut().owner = to;
                }
            }
        }
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum FetchAndProcessStabilityPoolUpdates {
    #[error("Could not fetch the on-chain debt updates in range")]
    FetchUpdatesInRange(#[source] LiquityV2SubgraphClientError),
    #[error("Could not apply delta in update: the weight would become negative")]
    NegativeStabilityPoolUpdate,
    #[error("A position was seemingly created with a negative debt")]
    NegativeStabilityPoolPosition,
}

async fn fetch_and_process_stability_pool_updates(
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    collateral: Address,
    distributor: &mut BasePositionsDistributor<'_>,
) -> Result<(), FetchAndProcessStabilityPoolUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_stability_pool_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessStabilityPoolUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        match distributor.position_by_id_mut(update.position_id.clone()) {
            Entry::Occupied(mut entry) => {
                let position = entry.get_mut();

                let previous_weight = position.weight;

                position.weight += update.delta;
                if position.weight < 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolUpdate);
                }

                if previous_weight == 0.0 && position.weight > 0.0 {
                    // the position is now ready to accrue points
                    // again, let's reset every counter
                    position.minimum_weight = position.weight;
                    position.accrued_for_seconds = 0;
                    position.last_accrued_at = Utc::now().naive_utc();
                } else if position.weight < position.minimum_weight {
                    position.minimum_weight = position.weight;
                }
            }
            Entry::Vacant(entry) => {
                if update.delta <= 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolPosition);
                }

                entry.insert(BasePosition {
                    id: update.position_id,
                    owner: update.owner,
                    accrued_for_seconds: 0,
                    last_accrued_at: update.timestamp,
                    previously_accrued: 0.0,
                    weight: update.delta,
                    minimum_weight: update.delta,
                });
            }
        };
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    enum Variant {
        Debt,
        StabilityPool,
    }

    macro_rules! test_scenario {
        ({
            variant: $variant:expr,
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                target: $campaign_target:expr,
                multipliers: [$({
                    interval_seconds: $campaign_multiplier_interval_seconds:expr,
                    factor: $campaign_multiplier_factor:expr
                }),*]
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr,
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
                positions.push(BasePosition {
                    id: id.into(),
                    owner: $position_owner,
                    accrued_for_seconds: 0,
                    last_accrued_at: chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc(),
                    previously_accrued: 0.0,
                    weight: $position_weight,
                    minimum_weight: $position_minimum_weight
                });
            )*

            let mut db = Db::default();
            db.expect_get_campaign_base_positions()
                .times(1)
                .withf(move |arg_chain_id, arg_campaign_id| {
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_campaign_id, campaign_id);
                    true
                })
                .return_once(move |_, _| Ok(positions));

            let mut liquity_v2_subgraph_client = LiquityV2SubgraphClient::default();
            match $variant {
                Variant::Debt => {
                    liquity_v2_subgraph_client.expect_fetch_debt_updates_in_range()
                        .times(1)
                        .withf(move |arg_from, arg_to, arg_collateral| {
                            assert_eq!(*arg_from, from);
                            assert_eq!(*arg_to, to);
                            assert_eq!(*arg_collateral, $campaign_target);
                            true
                        })
                        .return_once(move |_, _, _| Ok(vec![$($update),*]));
                }
                Variant::StabilityPool => {
                    liquity_v2_subgraph_client.expect_fetch_stability_pool_updates_in_range()
                        .times(1)
                        .withf(move |arg_from, arg_to, arg_collateral| {
                            assert_eq!(*arg_from, from);
                            assert_eq!(*arg_to, to);
                            assert_eq!(*arg_collateral, $campaign_target);
                            true
                        })
                        .return_once(move |_, _, _| Ok(vec![$($update),*]));
                }
            };

            let mut multipliers = std::collections::BTreeMap::new();
            $(multipliers.insert($campaign_multiplier_interval_seconds, $campaign_multiplier_factor);)*

            let (_, _, _, mut distributions) = process_base_campaign(
                Arc::new(db),
                Arc::new(liquity_v2_subgraph_client),
                &Campaign {
                    chain_id,
                    id: campaign_id,
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: match $variant {
                        Variant::Debt => CampaignTarget::Debt(CollateralTarget { collateral: $campaign_target }),
                        Variant::StabilityPool => CampaignTarget::StabilityPool(CollateralTarget { collateral: $campaign_target }),
                    },
                    multipliers,
                },
                None,
                from,
                to,
                &CollateralTarget { collateral: Address::ZERO /* $campaign_target */ }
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

    macro_rules! test_scenario_all_variants {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                target: $campaign_target:expr,
                multipliers: [
                    $({
                        interval_seconds: $campaign_multiplier_interval_seconds:expr,
                        factor: $campaign_multiplier_factor:expr
                    }),*
                ]
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr,
            }),*],
            updates: [$($update:expr),*],
            distributions: [$({
                account: $distribution_account_assertion:expr,
                amount: $distribution_amount_assertion:expr
            }),*]
        }) => {
            test_scenario!({
                variant: Variant::Debt,
                campaign: {
                    from: $campaign_from,
                    to: $campaign_to,
                    target: $campaign_target,
                    multipliers: [$({
                        interval_seconds: $campaign_multiplier_interval_seconds,
                        factor: $campaign_multiplier_factor
                    }),*]
                },
                positions: [$({
                    owner: $position_owner,
                    weight: $position_weight,
                    minimum_weight: $position_minimum_weight,
                }),*],
                updates: [$($update:expr),*],
                distributions: [$({
                    account: $distribution_account_assertion,
                    amount: $distribution_amount_assertion
                }),*]
            });

            test_scenario!({
                variant: Variant::StabilityPool,
                campaign: {
                    from: $campaign_from,
                    to: $campaign_to,
                    target: $campaign_target,
                    multipliers: [$({
                        interval_seconds: $campaign_multiplier_interval_seconds,
                        factor: $campaign_multiplier_factor
                    }),*]
                },
                positions: [$({
                    owner: $position_owner,
                    weight: $position_weight,
                    minimum_weight: $position_minimum_weight,
                }),*],
                updates: [$($update:expr),*],
                distributions: [$({
                    account: $distribution_account_assertion,
                    amount: $distribution_amount_assertion
                }),*]
            });
        };
    }

    #[tokio::test]
    async fn test_single_position() {
        let position_owner = Address::random();

        test_scenario_all_variants!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                multipliers: [{ interval_seconds: 5, factor: 1.0 }]
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario_all_variants!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 3000.0 }]
        });

        test_scenario_all_variants!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 5000.0 }]
        });
    }

    #[tokio::test]
    async fn test_multiple_position() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario_all_variants!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                multipliers: [{ interval_seconds: 5, factor: 1.0 }]
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });

        test_scenario_all_variants!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 3000.0 },
                { account: second_owner, amount: 1500.0 }
            ]
        });

        test_scenario_all_variants!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO,
                multipliers: [
                    { interval_seconds: 5, factor: 1.0 },
                    { interval_seconds: 10, factor: 2.0 }
                ]
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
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
