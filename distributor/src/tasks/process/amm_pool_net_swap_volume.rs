use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::amm_pool_id::AmmPoolId;

use crate::{
    distributor::Distributor,
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition,
            Positions,
        },
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_net_swap_volume_campaign(
    db: Arc<Db>,
    protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    target_token_address: Address,
) -> anyhow::Result<ProcessedCampaign> {
    let target_token_usd_price = resolved_token_prices
        .get(&target_token_address)
        .with_context(|| {
            format!(
                "Could not get USD price for target token with address {}",
                target_token_address
            )
        })?;

    let amm_subgraph_client =
        protocols_subgraph_registry.try_get_swaps(campaign.chain_id, &pool_id)?;

    let mut distributor = Distributor::from_base_positions(
        campaign,
        db.get_campaign_base_positions(campaign.chain_id, campaign.id)
            .await?,
        None,
        true,
    );

    let swaps = amm_subgraph_client.fetch_swaps_in_range(from, to).await?;

    for swap in swaps.into_iter() {
        distributor.distribute_points(swap.timestamp)?;

        let (positions, _) = distributor.positions_with_data_mut();

        let volume_delta = if swap.token_in == target_token_address {
            // selling the target token here
            -swap.amount_in
        } else if swap.token_out == target_token_address {
            // buying the target token here
            swap.amount_out
        } else {
            anyhow::bail!("The targeted token {target_token_address} is not contained in the target pool {pool_id}");
        };
        let volume_delta = volume_delta * target_token_usd_price;

        if let Some(position) = positions.base_position_by_id(&swap.from.0.into()) {
            position.weight += volume_delta;
            position.minimum_weight += volume_delta;
        } else {
            positions.insert_base_position(BasePosition {
                id: swap.from.0.into(),
                owner: swap.from,
                last_accrued_at: swap.timestamp,
                weight: volume_delta,
                minimum_weight: volume_delta,
                tokenized_vault_id: None,
            });
        }
    }

    let finalized_bundle = distributor.finalize(to)?;

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: None,
        full_range_liquidity_amm_pool: None,
        base_positions: finalized_bundle.positions,
        concentrated_liquidity_amm_pool_positions:
            Positions::<ConcentratedLiquidityAmmPoolPosition>::default(),
        full_range_liquidity_amm_pool_positions:
            Positions::<FullRangeLiquidityAmmPoolPosition>::default(),
        point_distributions: finalized_bundle.distributions,
        point_distribution_snapshots: finalized_bundle.distribution_snapshots,
    })
}

#[cfg(test)]
mod test {
    use super::*;

    use crate::{
        timestamp,
        types::{
            campaign::{AmmPoolNetSwapVolumeTarget, CampaignTarget},
            updates::AmmPoolSwap,
        },
    };

    use commons::SupportedAmm;

    #[cfg_attr(test, mockall_double::double)]
    use crate::subgraphs::amms::curve_swaps::CurveSwapSubgraphClient;

    macro_rules! test_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr,
                target_token_address: $campaign_target_token_address:expr
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr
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

            let mut positions = Positions::<BasePosition>::default();
            $(
                let id = alloy::primitives::B256::random().0;
                positions.insert_base_position(BasePosition {
                    id: id.into(),
                    owner: $position_owner,
                    last_accrued_at: chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc(),
                    weight: $position_weight,
                    minimum_weight: $position_minimum_weight,
                    tokenized_vault_id: None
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

            let pool_id = AmmPoolId::B256(alloy::primitives::B256::random());
            let mut amm_subgraph_client = CurveSwapSubgraphClient::default();
            amm_subgraph_client.expect_fetch_swaps_in_range()
                .times(1)
                .withf(move |arg_from, arg_to| {
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                })
                .return_once(move |_, _| Ok(vec![$($update),*]));

            let mut amms_registry = ProtocolsSubgraphRegistry::default();
            let dex: String = "foo".into();
            let amm = SupportedAmm::Croc;
            amms_registry.add_mocked_swaps_amm(chain_id, pool_id, Box::new(amm_subgraph_client)).unwrap();

            let mut resolved_token_prices = HashMap::new();
            resolved_token_prices.insert($campaign_target_token_address, 1.0);

            #[allow(unused_mut)]
            let mut _processed_campaign = process_amm_pool_net_swap_volume_campaign(
                Arc::new(db),
                Arc::new(amms_registry),
                &Campaign {
                    chain_id,
                    id: campaign_id,
                    brand: "foo".into(),
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: CampaignTarget::AmmPoolNetSwapVolume(AmmPoolNetSwapVolumeTarget {
                        dex: dex.clone(),
                        amm,
                        pool_id,
                        token_address: $campaign_target_token_address
                    }),
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                Arc::new(resolved_token_prices),
                from,
                to,
                pool_id,
                $campaign_target_token_address
            )
            .await
            .unwrap();

            $(
                assert_eq!(
                    _processed_campaign.point_distributions.remove(&$distribution_account_assertion).unwrap(),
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
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        let target_token_address = Address::random();
        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: target_token_address
            },
            positions: [{
                owner: position_owner,
                weight: 0.0,
                minimum_weight: 0.0
            }],
            updates: [
                AmmPoolSwap {
                    timestamp: timestamp!(0),
                    from: position_owner,
                    token_in: target_token_address,
                    amount_in: 10.0,
                    token_out: Address::ZERO,
                    amount_out: 0.0
                },
                AmmPoolSwap {
                    timestamp: timestamp!(5),
                    from: position_owner,
                    token_in: target_token_address,
                    amount_in: 20.0,
                    token_out: Address::ZERO,
                    amount_out: 0.0
                }
            ],
            distributions: []
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: target_token_address
            },
            positions: [{
                owner: position_owner,
                weight: 0.0,
                minimum_weight: 0.0
            }],
            updates: [
                AmmPoolSwap {
                    timestamp: timestamp!(0),
                    from: position_owner,
                    token_in: Address::ZERO,
                    amount_in: 0.0,
                    token_out: target_token_address,
                    amount_out: 10.0,
                },
                AmmPoolSwap {
                    timestamp: timestamp!(5),
                    from: position_owner,
                    token_in: Address::ZERO,
                    amount_in: 0.0,
                    token_out: target_token_address,
                    amount_out: 20.0
                }
            ],
            distributions: [{ account: position_owner, amount: 30.0 }]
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
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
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
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });
    }
}
