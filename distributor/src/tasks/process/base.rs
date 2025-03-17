use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::Address;
use chrono::NaiveDateTime;
use metrom_commons::types::LightBlock;
use thiserror::Error;

use crate::{
    db::ReadDbError,
    distributor::BasePositionsDistributor,
    subgraphs::liquity_v2::LiquityV2SubgraphClientError,
    types::{
        campaign::{Campaign, CampaignTarget, LiquityCollateralTarget, ProcessedCampaign},
        positions::BasePosition,
        updates::DebtUpdatePayload,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::{db::Db, subgraphs::liquity_v2::LiquityV2SubgraphClient};

#[derive(Error, Debug)]
pub enum ProcessBaseCampaignError {
    #[error("Could not find subgraph client for brand {0} for campaign with id {1}")]
    InvalidBrand(String, i32),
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
    liquity_v2_registry: Arc<HashMap<String, LiquityV2SubgraphClient>>,
    campaign: &Campaign,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    target: &LiquityCollateralTarget,
) -> Result<ProcessedCampaign, ProcessBaseCampaignError> {
    let subgraph_client =
        liquity_v2_registry
            .get(&campaign.brand)
            .ok_or(ProcessBaseCampaignError::InvalidBrand(
                campaign.brand.clone(),
                campaign.id,
            ))?;

    let positions = if let Some(activation_block) = activation_block {
        if let CampaignTarget::Debt(_) = campaign.target {
            subgraph_client
                .fetch_debt_positions_at_block(
                    activation_block.number,
                    campaign.from,
                    target.collateral,
                )
                .await
                .map_err(ProcessBaseCampaignError::FetchInitialPositions)?
        } else {
            subgraph_client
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

    let mut distributor = BasePositionsDistributor::from_base_positions(campaign, positions, false);

    if let CampaignTarget::Debt(_) = campaign.target {
        fetch_and_process_debt_updates(
            subgraph_client,
            from,
            to,
            target.collateral,
            &mut distributor,
        )
        .await
        .map_err(ProcessBaseCampaignError::FetchAndProcessDebtUpdates)?;
    } else {
        fetch_and_process_stability_pool_updates(
            subgraph_client,
            from,
            to,
            target.collateral,
            &mut distributor,
        )
        .await
        .map_err(ProcessBaseCampaignError::FetchAndProcessStabilityPoolUpdates)?;
    }

    let (_, updated_debt_positions, distributions) = distributor.finalize(to);

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: None,
        full_range_liquidity_amm_pool: None,
        base_positions: updated_debt_positions,
        concentrated_liquidity_amm_pool_positions: vec![],
        full_range_liquidity_amm_pool_positions: vec![],
        point_distributions: distributions,
    })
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
    liquity_v2_subgraph_client: &LiquityV2SubgraphClient,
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
                            position.last_accrued_at = update.timestamp;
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
                            last_accrued_at: update.timestamp,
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
    liquity_v2_subgraph_client: &LiquityV2SubgraphClient,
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
                    position.last_accrued_at = update.timestamp;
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
                    last_accrued_at: update.timestamp,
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
    use alloy::primitives::bytes;

    use crate::{
        timestamp,
        types::updates::{DebtUpdate, DebtUpdatePayload, StabilityPoolUpdate},
    };

    use super::*;

    enum MockedUpdates {
        Debt(Vec<DebtUpdate>),
        StabilityPool(Vec<StabilityPoolUpdate>),
    }

    macro_rules! test_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                target: $campaign_target:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr
            },
            positions: [$({
                id: $position_id:expr,
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr
            }),*],
            updates: $updates:expr,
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
                positions.push(BasePosition {
                    id: $position_id,
                    owner: $position_owner,
                    last_accrued_at: chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc(),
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
            match $updates {
                MockedUpdates::Debt(updates) => {
                    liquity_v2_subgraph_client.expect_fetch_debt_updates_in_range()
                        .times(1)
                        .withf(move |arg_from, arg_to, arg_collateral| {
                            assert_eq!(*arg_from, from);
                            assert_eq!(*arg_to, to);
                            assert_eq!(*arg_collateral, $campaign_target);
                            true
                        })
                        .return_once(move |_, _, _| Ok(updates));
                }
                MockedUpdates::StabilityPool(updates) => {
                    liquity_v2_subgraph_client.expect_fetch_stability_pool_updates_in_range()
                        .times(1)
                        .withf(move |arg_from, arg_to, arg_collateral| {
                            assert_eq!(*arg_from, from);
                            assert_eq!(*arg_to, to);
                            assert_eq!(*arg_collateral, $campaign_target);
                            true
                        })
                        .return_once(move |_, _, _| Ok(updates));
                }
            };

            let brand: String = "foo".into();
            let mut liquity_v2s_registry = HashMap::new();
            liquity_v2s_registry.insert(brand.clone(), liquity_v2_subgraph_client);

            let mut processed = process_base_campaign(
                Arc::new(db),
                Arc::new(liquity_v2s_registry),
                &Campaign {
                    chain_id,
                    id: campaign_id,
                    brand,
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: match $updates {
                        MockedUpdates::Debt(_) => CampaignTarget::Debt(LiquityCollateralTarget { collateral: $campaign_target }),
                        MockedUpdates::StabilityPool(_) => CampaignTarget::StabilityPool(LiquityCollateralTarget { collateral: $campaign_target }),
                    },
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                None,
                from,
                to,
                &LiquityCollateralTarget { collateral: Address::ZERO /* $campaign_target */ }
            )
            .await
            .unwrap();

            let expected_distributions: Vec<(Address, f64)> =
                vec![$(($distribution_account_assertion, $distribution_amount_assertion)),*];

            if expected_distributions.is_empty() {
                assert!(processed.point_distributions.is_empty());
            } else {
                for (account, amount) in expected_distributions.into_iter() {
                    assert_eq!(processed.point_distributions.remove(&account).unwrap(), amount);
                }
            }

        };
    }

    #[tokio::test]
    async fn test_single_position_debt_no_updates() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(vec![]),
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(vec![]),
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(vec![]),
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });
    }

    #[tokio::test]
    async fn test_single_position_stability_pool_no_updates() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::StabilityPool(vec![]),
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::StabilityPool(vec![]),
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::StabilityPool(vec![]),
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });
    }

    #[tokio::test]
    async fn test_single_position_debt_with_updates() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: -500.0
                        }
                    }
                ]
            ),
            distributions: [{ account: position_owner, amount: 500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: -500.0
                        }
                    }
                ]
            ),
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: 500.0
                        }
                    }
                ]
            ),
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: 500.0
                        }
                    }
                ]
            ),
            distributions: [{ account: position_owner, amount: 2500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: -500.0
                        }
                    },
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(7),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: -500.0
                        }
                    }
                ]
            ),
            distributions: [{ account: position_owner, amount: 500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(7),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: 500.0
                        }
                    }
                ]
            ),
            distributions: []
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(5),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: 500.0
                        }
                    }
                ]
            ),
            distributions: [{ account: position_owner, amount: 500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::TroveTransfer {
                            to: Address::ZERO
                        }
                    }
                ]
            ),
            distributions: []
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: -1000.0
                        }
                    },
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(14),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: 100.0
                        }
                    }
                ]
            ),
            distributions: [{ account: position_owner, amount: 100.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::Debt(
                vec![
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(3),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: -1000.0
                        }
                    },
                    DebtUpdate {
                        position_id: bytes!("0x01"),
                        timestamp: timestamp!(16),
                        payload: DebtUpdatePayload::Change {
                            owner: position_owner,
                            delta: 100.0
                        }
                    }
                ]
            ),
            distributions: []
        });
    }

    #[tokio::test]
    async fn test_multiple_position_debt_no_update() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::Debt(vec![]),
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::Debt(vec![]),
            distributions: [
                { account: first_owner, amount: 2000.0 },
                { account: second_owner, amount: 1000.0 }
            ]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::Debt(vec![]),
            distributions: [
                { account: first_owner, amount: 4000.0 },
                { account: second_owner, amount: 2000.0 }
            ]
        });
    }

    #[tokio::test]
    async fn test_multiple_position_debt_with_updates() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::Debt(vec![
                DebtUpdate {
                    position_id: bytes!("0x02"),
                    timestamp: timestamp!(7),
                    payload: DebtUpdatePayload::TroveTransfer {
                        to: first_owner
                    }
                }
            ]),
            distributions: [
                { account: first_owner, amount: 2500.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });
    }
}
