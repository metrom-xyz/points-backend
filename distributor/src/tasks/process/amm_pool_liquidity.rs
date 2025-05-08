use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::{Address, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use commons::SupportedAmm;
use metrom_commons::types::{
    amm_pool_id::AmmPoolId,
    updates::{ConcentratedAmmPoolUpdateEvent, FullRangeAmmPoolUpdateEvent},
    LightBlock,
};
use tokio::try_join;

use crate::{
    distributor::Distributor,
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    subgraphs::amms::{
        ConcentratedLiquidityAmmSubgraphClientExt, FullRangeLiquidityAmmSubgraphClientExt,
        MixedLiquidityAmmPool, MixedLiquidityAmmSubgraphClientExt,
    },
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolPosition,
            FullRangeLiquidityAmmPool, FullRangeLiquidityAmmPoolPosition,
        },
    },
    utils::{concentrated_amm_pool_position_weight, full_range_amm_pool_position_weight},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    amm: SupportedAmm,
    dex: &String,
    pool_id: AmmPoolId,
    invert_tokens: bool,
) -> anyhow::Result<ProcessedCampaign> {
    match amm {
        SupportedAmm::Croc => {
            process_concentrated_amm_pool_liquidity_campaign(
                db.clone(),
                protocols_subgraph_registry
                    .try_get_concentrated_liquidity(dex)
                    .with_context(|| format!("No Croc subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                pool_id,
                invert_tokens,
            )
            .await
        }
        SupportedAmm::Curve => {
            process_full_range_amm_pool_liquidity_campaign(
                db.clone(),
                protocols_subgraph_registry
                    .try_get_full_range_liquidity(dex)
                    .with_context(|| format!("No Curve subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                pool_id,
            )
            .await
        }
        SupportedAmm::Nuri | SupportedAmm::Velodrome => {
            process_mixed_amm_pool_liquidity_campaign(
                db.clone(),
                protocols_subgraph_registry
                    .try_get_mixed_liquidity(dex)
                    .with_context(|| format!("No mixed subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                pool_id,
                invert_tokens,
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_concentrated_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amm_subgraph_client: &dyn ConcentratedLiquidityAmmSubgraphClientExt,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    invert_tokens: bool,
) -> anyhow::Result<ProcessedCampaign> {
    let (amm_pool, positions) = if let Some(activation_block) = activation_block {
        let (amm_pool, mut raw_positions) = try_join!(
            amm_subgraph_client.fetch_amm_pool_at_block(pool_id, activation_block.number),
            amm_subgraph_client.fetch_initial_campaign_positions(activation_block.number, pool_id)
        )
        .with_context(|| {
            format!(
                "Could not fetch AMM pool and initial campaign positions for pool with id {} at block {}",
                pool_id,
                activation_block.number
            )
        })?;

        let mut positions = vec![];
        // TODO: this inherently doesn't handle ALM strategies. Add support for them.
        for raw_position in raw_positions.resolved_positions() {
            positions.push(ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                &amm_pool,
                invert_tokens,
                resolved_token_prices.clone(),
                raw_position.id.clone(),
                raw_position.owner,
                campaign.from,
                raw_position.lower_tick,
                raw_position.upper_tick,
                raw_position.liquidity,
            )?);
        }

        (amm_pool, positions)
    } else {
        db.get_campaign_concentrated_liquidity_amm_pool_and_positions(
            campaign.chain_id,
            campaign.id,
        )
        .await?
        .with_context(|| {
            format!(
                "No concentrated AMM pool and positions for campaign with id {} in chain with id {}",
                campaign.id, campaign.chain_id
            )
        })?
    };

    process_initialized_concentrated_amm_pool_liquidity_campaign(
        amm_subgraph_client,
        campaign,
        resolved_token_prices,
        from,
        to,
        pool_id,
        invert_tokens,
        amm_pool,
        positions,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_concentrated_amm_pool_liquidity_campaign(
    amm_subgraph_client: &dyn ConcentratedLiquidityAmmSubgraphClientExt,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    invert_tokens: bool,
    amm_pool: ConcentratedLiquidityAmmPool,
    positions: Vec<ConcentratedLiquidityAmmPoolPosition>,
) -> anyhow::Result<ProcessedCampaign> {
    let mut distributor =
        Distributor::from_concentrated_liquidity_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(pool_id, from, to)
        .await?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.event {
            ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                delta,
                ..
            } => {
                let (position, amm_pool) =
                    distributor.position_by_id_with_extra_data_mut(position_id.clone());

                match position {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let previous_weight = position.base.weight;

                        let absolute_delta: U256 = delta
                            .abs()
                            .try_into()
                            .with_context(|| format!("Invalid delta {delta}"))?;

                        if delta.is_negative() {
                            position.liquidity =
                                position.liquidity.checked_sub(absolute_delta).with_context(|| format!(
                                    "Removed more than allowed on position owned by {} (has {}, removed {})",
                                    owner,
                                    position.liquidity,
                                    absolute_delta
                                ))?;
                        } else {
                            position.liquidity += absolute_delta;
                        }

                        position.base.weight = concentrated_amm_pool_position_weight(
                            position,
                            amm_pool,
                            invert_tokens,
                            resolved_token_prices.clone(),
                        )?;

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
                        let resolved_delta: U256 = delta.try_into().context("Negative removal")?;

                        entry.insert(ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                            amm_pool,
                            invert_tokens,
                            resolved_token_prices.clone(),
                            position_id,
                            owner,
                            update.timestamp,
                            lower_tick,
                            upper_tick,
                            resolved_delta,
                        )?);
                    }
                };
            }
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to } => {
                let (position, _) = distributor.position_by_id_with_extra_data_mut(position_id);
                if let Entry::Occupied(entry) = position {
                    entry.into_mut().base.owner = to;
                }
            }
            ConcentratedAmmPoolUpdateEvent::TickChange(new_tick) => {
                distributor.extra_data_mut().tick = new_tick
            }
            // TODO: handle ALM strategies
            ConcentratedAmmPoolUpdateEvent::AlmLiquidityChange { .. } => {}
            ConcentratedAmmPoolUpdateEvent::AlmLiquidityTransfer { .. } => {}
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
    amm_subgraph_client: &dyn FullRangeLiquidityAmmSubgraphClientExt,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
) -> anyhow::Result<ProcessedCampaign> {
    let (amm_pool, positions) = if let Some(activation_block) = activation_block {
        let (amm_pool, raw_positions) = try_join!(
            amm_subgraph_client.fetch_amm_pool_at_block(pool_id, activation_block.number),
            amm_subgraph_client.fetch_initial_campaign_positions(activation_block.number, pool_id)
        )?;

        let mut positions = vec![];
        for raw_position in raw_positions.as_ref_vec() {
            positions.push(FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                &amm_pool,
                resolved_token_prices.clone(),
                raw_position.owner,
                campaign.from,
                raw_position.liquidity,
            )?);
        }

        (amm_pool, positions)
    } else {
        db.get_campaign_full_range_liquidity_amm_pool_and_positions(campaign.chain_id, campaign.id)
            .await?.with_context(|| format!("No full range AMM pool and positions for campaign with id {} in chain with id {}", campaign.id, campaign.chain_id))?
    };

    process_initialized_full_range_amm_pool_liquidity_campaign(
        amm_subgraph_client,
        campaign,
        resolved_token_prices,
        from,
        to,
        pool_id,
        amm_pool,
        positions,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_full_range_amm_pool_liquidity_campaign(
    amm_subgraph_client: &dyn FullRangeLiquidityAmmSubgraphClientExt,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    amm_pool: FullRangeLiquidityAmmPool,
    positions: Vec<FullRangeLiquidityAmmPoolPosition>,
) -> anyhow::Result<ProcessedCampaign> {
    let mut distributor =
        Distributor::from_full_range_liquidity_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(pool_id, from, to)
        .await?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.event {
            FullRangeAmmPoolUpdateEvent::LiquidityChange { owner, delta } => {
                let (position, amm_pool) =
                    distributor.position_by_id_with_extra_data_mut(owner.0.into());

                match position {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let previous_weight = position.base.weight;

                        let absolute_delta: U256 = delta
                            .abs()
                            .try_into()
                            .with_context(|| format!("Invalid delta {delta}"))?;

                        if delta.is_negative() {
                            position.liquidity =
                                position.liquidity.checked_sub(absolute_delta).with_context(|| format!(
                                    "Removed more than allowed on position owned by {} (has {}, removed {})",
                                    owner,
                                    position.liquidity,
                                    absolute_delta
                                ))?;
                        } else {
                            position.liquidity += absolute_delta;
                        }

                        position.base.weight = full_range_amm_pool_position_weight(
                            position,
                            amm_pool,
                            resolved_token_prices.clone(),
                        )?;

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
                        let resolved_delta: U256 = delta.try_into().context("Negative removal")?;

                        entry.insert(FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                            amm_pool,
                            resolved_token_prices.clone(),
                            owner,
                            update.timestamp,
                            resolved_delta,
                        )?);
                    }
                };
            }
            FullRangeAmmPoolUpdateEvent::LiquidityTransfer { from, to, amount } => {
                let (from_position, _) =
                    distributor.position_by_id_with_extra_data_mut(from.0.into());
                if let Entry::Occupied(entry) = from_position {
                    entry.into_mut().liquidity -= amount;

                    let (to_position, amm_pool) =
                        distributor.position_by_id_with_extra_data_mut(to.0.into());
                    match to_position {
                        Entry::Vacant(entry) => {
                            entry.insert(FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                amm_pool,
                                resolved_token_prices.clone(),
                                to,
                                update.timestamp,
                                amount,
                            )?);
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

#[allow(clippy::too_many_arguments)]
pub async fn process_mixed_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amm_subgraph_client: &dyn MixedLiquidityAmmSubgraphClientExt,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    invert_tokens: bool,
) -> anyhow::Result<ProcessedCampaign> {
    enum AmmPoolAndPositions {
        Concentrated(
            (
                ConcentratedLiquidityAmmPool,
                Vec<ConcentratedLiquidityAmmPoolPosition>,
            ),
        ),
        FullRange(
            (
                FullRangeLiquidityAmmPool,
                Vec<FullRangeLiquidityAmmPoolPosition>,
            ),
        ),
    }

    let amm_pool_and_positions = if let Some(activation_block) = activation_block {
        let amm_pool = amm_subgraph_client
            .fetch_amm_pool_at_block(pool_id, activation_block.number)
            .await?;

        match amm_pool {
            MixedLiquidityAmmPool::Concentrated(amm_pool) => {
                let mut raw_positions = amm_subgraph_client
                    .as_concentrated()
                    .fetch_initial_campaign_positions(activation_block.number, pool_id)
                    .await?;

                let mut positions = vec![];
                // TODO: this does not handle ALM strategies: address
                for raw_position in raw_positions.resolved_positions() {
                    positions.push(ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                        &amm_pool,
                        invert_tokens,
                        resolved_token_prices.clone(),
                        raw_position.id.clone(),
                        raw_position.owner,
                        campaign.from,
                        raw_position.lower_tick,
                        raw_position.upper_tick,
                        raw_position.liquidity,
                    )?);
                }

                AmmPoolAndPositions::Concentrated((amm_pool, positions))
            }
            MixedLiquidityAmmPool::FullRange(amm_pool) => {
                let raw_positions = amm_subgraph_client
                    .as_full_range()
                    .fetch_initial_campaign_positions(activation_block.number, pool_id)
                    .await?;

                let mut positions = vec![];
                for raw_position in raw_positions.as_ref_vec() {
                    positions.push(FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                        &amm_pool,
                        resolved_token_prices.clone(),
                        raw_position.owner,
                        campaign.from,
                        raw_position.liquidity,
                    )?);
                }

                AmmPoolAndPositions::FullRange((amm_pool, positions))
            }
        }
    } else if let Some(amm_pool_and_position) = db
        .get_campaign_concentrated_liquidity_amm_pool_and_positions(campaign.chain_id, campaign.id)
        .await?
    {
        AmmPoolAndPositions::Concentrated(amm_pool_and_position)
    } else if let Some(amm_pool_and_position) = db
        .get_campaign_full_range_liquidity_amm_pool_and_positions(campaign.chain_id, campaign.id)
        .await?
    {
        AmmPoolAndPositions::FullRange(amm_pool_and_position)
    } else {
        anyhow::bail!("No concentrated nor full range AMM pool and positions for campaign {} in chain with id {}", campaign.id, campaign.chain_id);
    };

    match amm_pool_and_positions {
        AmmPoolAndPositions::Concentrated((amm_pool, positions)) => {
            process_initialized_concentrated_amm_pool_liquidity_campaign(
                amm_subgraph_client.as_concentrated(),
                campaign,
                resolved_token_prices.clone(),
                from,
                to,
                pool_id,
                invert_tokens,
                amm_pool,
                positions,
            )
            .await
        }
        AmmPoolAndPositions::FullRange((amm_pool, positions)) => {
            process_initialized_full_range_amm_pool_liquidity_campaign(
                amm_subgraph_client.as_full_range(),
                campaign,
                resolved_token_prices.clone(),
                from,
                to,
                pool_id,
                amm_pool,
                positions,
            )
            .await
        }
    }
}

#[cfg(test)]
mod test {
    use alloy::primitives::Address;

    use super::*;

    use crate::types::{
        campaign::{AmmPoolLiquidityTarget, CampaignTarget},
        positions::{BasePosition, ConcentratedLiquidityAmmPool, TokenAddressWithDecimals},
    };

    #[cfg_attr(test, mockall_double::double)]
    use crate::subgraphs::amms::croc::CrocSubgraphClient;

    macro_rules! test_concentrated_liquidity_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr
            },
            amm_pool: {
                token0: {
                    address: $amm_pool_token0_address:expr,
                    decimals: $amm_pool_token0_decimals:expr
                },
                token1: {
                    address: $amm_pool_token1_address:expr,
                    decimals: $amm_pool_token1_decimals:expr
                },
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
                token0: TokenAddressWithDecimals {
                    address: $amm_pool_token0_address,
                    decimals: $amm_pool_token0_decimals,
                },
                token1: TokenAddressWithDecimals {
                    address: $amm_pool_token1_address,
                    decimals: $amm_pool_token1_decimals,
                },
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
                .return_once(move |_, _| Ok(Some((amm_pool, positions))));

            let pool_id = AmmPoolId::B256(alloy::primitives::B256::random());
            let invert_tokens = false;
            let mut amm_subgraph_client = CrocSubgraphClient::default();
            amm_subgraph_client.expect_fetch_pool_updates_in_range()
                .times(1)
                .withf(move |_, arg_from, arg_to| {
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                })
                .return_once(move |_, _, _| Ok(vec![$($update),*]));

            let mut amms_registry = ProtocolsSubgraphRegistry::default();
            let dex: String = "foo".into();
            let amm = SupportedAmm::Croc;
            amms_registry.add_mocked_concentrated_liquidity_amm(
                dex.clone(),
                Box::new(amm_subgraph_client)
            ).unwrap();

            let mut resolved_token_prices = HashMap::new();
            resolved_token_prices.insert($amm_pool_token0_address, 1.0);
            resolved_token_prices.insert($amm_pool_token1_address, 1.0);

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
                    target: CampaignTarget::AmmPoolLiquidity(AmmPoolLiquidityTarget {
                        dex: dex.clone(),
                        amm,
                        pool_id,
                        invert_tokens
                    }),
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                Arc::new(resolved_token_prices),
                None,
                from,
                to,
                amm,
                &dex,
                pool_id,
                invert_tokens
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
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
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
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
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
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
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
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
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
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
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
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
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

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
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
                    owner: first_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -20,
                    upper_tick: -10,
                    liquidity: U256::ZERO
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 }
            ]
        });
    }
}
