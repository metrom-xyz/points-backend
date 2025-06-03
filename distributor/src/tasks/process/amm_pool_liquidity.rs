use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{Address, Bytes, U256};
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
            ConcentratedLiquidityAmmPoolPositions, FullRangeLiquidityAmmPool,
            FullRangeLiquidityAmmPoolPosition,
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
    weight_target_token: Option<Address>,
) -> anyhow::Result<ProcessedCampaign> {
    match amm {
        SupportedAmm::Croc | SupportedAmm::UniswapV3 => {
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
                weight_target_token,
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
                weight_target_token,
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
                weight_target_token,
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
    weight_target_token: Option<Address>,
) -> anyhow::Result<ProcessedCampaign> {
    let (amm_pool, positions) = if let Some(activation_block) = activation_block {
        let (amm_pool, raw_positions) = try_join!(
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

        let mut positions = ConcentratedLiquidityAmmPoolPositions::default();

        for (_, position) in raw_positions.standalone.into_iter() {
            positions.insert_concentrated(
                ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                    &amm_pool,
                    invert_tokens,
                    weight_target_token,
                    resolved_token_prices.clone(),
                    position.id.clone(),
                    position.owner,
                    campaign.from,
                    position.lower_tick,
                    position.upper_tick,
                    position.liquidity,
                    position.alm_strategy_id,
                )?,
            );
        }

        for strategy in raw_positions.alm_strategies.into_values() {
            for (_, position) in strategy.underlying_positions.into_iter() {
                positions.insert_concentrated(
                    ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                        &amm_pool,
                        invert_tokens,
                        weight_target_token,
                        resolved_token_prices.clone(),
                        position.id.clone(),
                        position.owner,
                        campaign.from,
                        position.lower_tick,
                        position.upper_tick,
                        position.liquidity,
                        position.alm_strategy_id,
                    )?,
                );
            }

            for (_, position) in strategy.positions.into_iter() {
                positions.insert_alm_strategy_position(
                    position.owner,
                    campaign.from,
                    None,
                    None,
                    position.liquidity,
                    position.strategy_id,
                )?;
            }
        }

        positions.update_alm_weights(campaign.from)?;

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
        weight_target_token,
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
    weight_target_token: Option<Address>,
    amm_pool: ConcentratedLiquidityAmmPool,
    positions: ConcentratedLiquidityAmmPoolPositions,
) -> anyhow::Result<ProcessedCampaign> {
    let mut distributor =
        Distributor::from_concentrated_liquidity_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(pool_id, from, to)
        .await?;

    if campaign.id == 17 {
        let mut seen = HashSet::new();
        for item in updates.iter() {
            if !seen.insert(item.timestamp) {
                tracing::info!("UPDATES ARE DUPLICATEEEEEEED");
            }
        }
    }

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp)?;

        let (positions, amm_pool) = distributor.positions_with_extra_data_mut();

        match update.event {
            ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                delta,
                alm_strategy_id,
            } => {
                match positions.concentrated_position_by_id(&position_id) {
                    Some(position) => {
                        if campaign.id == 17 {
                            tracing::info!("LIQUIDITY CHANGE - Position id: {position_id}, owner: {owner} - POSITION FOUND, UPDATING IT");
                        }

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
                            weight_target_token,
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
                    None => {
                        if campaign.id == 17 {
                            tracing::info!("LIQUIDITY CHANGE - Position id: {position_id}, owner: {owner} - POSITION NOT FOUND, ADDING IT");
                        }

                        let resolved_delta: U256 = delta.try_into().context("Negative removal")?;

                        positions.insert_concentrated(
                            ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                                amm_pool,
                                invert_tokens,
                                weight_target_token,
                                resolved_token_prices.clone(),
                                position_id,
                                owner,
                                update.timestamp,
                                lower_tick,
                                upper_tick,
                                resolved_delta,
                                alm_strategy_id,
                            )?,
                        );
                    }
                };
            }
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to } => {
                if let Some(position) = positions.concentrated_position_by_id(&position_id) {
                    position.base.owner = to;
                }
            }
            ConcentratedAmmPoolUpdateEvent::TickChange(new_tick) => {
                amm_pool.tick = new_tick;
            }
            ConcentratedAmmPoolUpdateEvent::PriceChange(new_price) => {
                amm_pool.price = new_price;
            }
            ConcentratedAmmPoolUpdateEvent::AlmLiquidityChange {
                strategy_id,
                owner,
                delta,
            } => {
                if let Some(alm_strategy) = positions.alm_strategy_by_id(&strategy_id) {
                    if let Some(position) = alm_strategy.position_by_owner(&owner) {
                        let absolute_delta: U256 = delta.abs().try_into()?;
                        if delta.is_negative() {
                            position.liquidity = position
                                .liquidity
                                .checked_sub(absolute_delta)
                                .with_context(|| {
                                    format!(
                                        "Tried to burn more than allowed on ALM position for owner {}",
                                        owner
                                    )
                                })?;
                        } else {
                            position.liquidity += absolute_delta;
                        }
                    } else {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!("Negative delta for new ALM position for owner {}", owner)
                        })?;

                        positions.insert_alm_strategy_position(
                            owner,
                            update.timestamp,
                            None,
                            None,
                            resolved_delta,
                            strategy_id,
                        )?;
                    }
                }
            }
            ConcentratedAmmPoolUpdateEvent::AlmLiquidityTransfer {
                strategy_id,
                owner,
                to,
                amount,
            } => {
                if let Some(alm_strategy) = positions.alm_strategy_by_id(&strategy_id) {
                    if let Some(position) = alm_strategy.position_by_owner(&owner) {
                        position.liquidity -= amount;
                    } else {
                        return Err(anyhow::anyhow!("No source position owned by {owner} while processing a liquidity transfer event"));
                    }

                    if let Some(position) = alm_strategy.position_by_owner(&to) {
                        position.liquidity += amount;
                    } else {
                        positions.insert_alm_strategy_position(
                            to,
                            update.timestamp,
                            None,
                            None,
                            amount,
                            strategy_id,
                        )?;
                    }
                }
            }
        }

        positions.update_alm_weights(update.timestamp)?;
    }

    let finalized_bundle = distributor.finalize(to)?;

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: Some(finalized_bundle.extra_data),
        full_range_liquidity_amm_pool: None,
        base_positions: vec![],
        concentrated_liquidity_amm_pool_positions: finalized_bundle.positions,
        full_range_liquidity_amm_pool_positions: vec![],
        point_distributions: finalized_bundle.distributions,
        point_distribution_snapshots: finalized_bundle.distribution_snapshots,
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
    weight_target_token: Option<Address>,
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
                weight_target_token,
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
        weight_target_token,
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
    weight_target_token: Option<Address>,
    amm_pool: FullRangeLiquidityAmmPool,
    positions: Vec<FullRangeLiquidityAmmPoolPosition>,
) -> anyhow::Result<ProcessedCampaign> {
    let mut distributor =
        Distributor::from_full_range_liquidity_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(pool_id, from, to)
        .await?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp)?;

        let (positions, amm_pool) = distributor.positions_with_extra_data_mut();

        match update.event {
            FullRangeAmmPoolUpdateEvent::LiquidityChange { owner, delta } => {
                let owner_bytes: Bytes = owner.0.into();

                match positions.get_mut(&owner_bytes) {
                    Some(position) => {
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
                            weight_target_token,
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
                    None => {
                        let resolved_delta: U256 = delta.try_into().context("Negative removal")?;

                        positions.insert(
                            owner_bytes,
                            FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                amm_pool,
                                resolved_token_prices.clone(),
                                weight_target_token,
                                owner,
                                update.timestamp,
                                resolved_delta,
                            )?,
                        );
                    }
                };
            }
            FullRangeAmmPoolUpdateEvent::LiquidityTransfer { from, to, amount } => {
                let from_bytes: Bytes = from.0.into();
                if let Some(position) = positions.get_mut(&from_bytes) {
                    position.liquidity -= amount;

                    let to_bytes: Bytes = to.0.into();
                    match positions.get_mut(&to_bytes) {
                        None => {
                            positions.insert(
                                to_bytes,
                                FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                    amm_pool,
                                    resolved_token_prices.clone(),
                                    weight_target_token,
                                    to,
                                    update.timestamp,
                                    amount,
                                )?,
                            );
                        }
                        Some(position) => {
                            position.liquidity += amount;
                        }
                    }
                }
            }
        }
    }

    let finalized_bundle = distributor.finalize(to)?;

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: None,
        full_range_liquidity_amm_pool: Some(finalized_bundle.extra_data),
        base_positions: vec![],
        concentrated_liquidity_amm_pool_positions: ConcentratedLiquidityAmmPoolPositions::default(),
        full_range_liquidity_amm_pool_positions: finalized_bundle.positions.into_values().collect(),
        point_distributions: finalized_bundle.distributions,
        point_distribution_snapshots: finalized_bundle.distribution_snapshots,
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
    weight_target_token: Option<Address>,
) -> anyhow::Result<ProcessedCampaign> {
    enum AmmPoolAndPositions {
        Concentrated(
            (
                ConcentratedLiquidityAmmPool,
                ConcentratedLiquidityAmmPoolPositions,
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
        if campaign.id == 17 {
            tracing::info!("ACTIVATING CAMPAIGN WITH BLOCK {}", activation_block.number);
        }

        let amm_pool = amm_subgraph_client
            .fetch_amm_pool_at_block(pool_id, activation_block.number)
            .await?;

        if campaign.id == 17 {
            tracing::info!("CAMPAIGN POOL: {:?}", amm_pool);
        }

        match amm_pool {
            MixedLiquidityAmmPool::Concentrated(amm_pool) => {
                let raw_positions = amm_subgraph_client
                    .as_concentrated()
                    .fetch_initial_campaign_positions(activation_block.number, pool_id)
                    .await?;

                if campaign.id == 17 {
                    tracing::info!("INITIAL CAMPAIGN POSITIONS: {:?}", raw_positions);
                }

                let mut positions = ConcentratedLiquidityAmmPoolPositions::default();

                for (_, raw_position) in raw_positions.standalone {
                    positions.insert_concentrated(
                        ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                            &amm_pool,
                            invert_tokens,
                            weight_target_token,
                            resolved_token_prices.clone(),
                            raw_position.id.clone(),
                            raw_position.owner,
                            campaign.from,
                            raw_position.lower_tick,
                            raw_position.upper_tick,
                            raw_position.liquidity,
                            raw_position.alm_strategy_id,
                        )?,
                    );
                }

                for alm_strategy in raw_positions.alm_strategies.into_values() {
                    for (_, raw_position) in alm_strategy.underlying_positions {
                        positions.insert_concentrated(
                            ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                                &amm_pool,
                                invert_tokens,
                                weight_target_token,
                                resolved_token_prices.clone(),
                                raw_position.id.clone(),
                                raw_position.owner,
                                campaign.from,
                                raw_position.lower_tick,
                                raw_position.upper_tick,
                                raw_position.liquidity,
                                raw_position.alm_strategy_id,
                            )?,
                        );
                    }

                    for (_, position) in alm_strategy.positions {
                        positions.insert_alm_strategy_position(
                            position.owner,
                            campaign.from,
                            None,
                            None,
                            position.liquidity,
                            position.strategy_id,
                        )?;
                    }
                }

                positions.update_alm_weights(campaign.from)?;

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
                        weight_target_token,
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
                weight_target_token,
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
                weight_target_token,
                amm_pool,
                positions,
            )
            .await
        }
    }
}

#[cfg(test)]
mod test {
    use alloy::primitives::{Address, Bytes, I256};
    use metrom_commons::types::updates::Update;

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
                tick: $amm_pool_tick:expr,
                price: $amm_pool_price:expr
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr,
                lower_tick: $position_lower_tick:expr,
                upper_tick: $position_upper_tick:expr,
                liquidity: $position_liquidity:expr,
                alm_strategy_id: $position_alm_strategy_id:expr
            }),*],
            alm_strategy_positions: [$({
                owner: $alm_strategy_position_owner:expr,
                weight: $alm_strategy_position_weight:expr,
                minimum_weight: $alm_strategy_position_minimum_weight:expr,
                liquidity: $alm_strategy_position_liquidity:expr,
                strategy_id: $alm_strategy_position_strategy_id:expr,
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

            let mut positions = ConcentratedLiquidityAmmPoolPositions::default();
            $(
                let id = alloy::primitives::B256::random().0;
                positions.insert_concentrated(ConcentratedLiquidityAmmPoolPosition {
                    base: BasePosition {
                        id: id.into(),
                        owner: $position_owner,
                        last_accrued_at: from,
                        weight: $position_weight,
                        minimum_weight: $position_minimum_weight,
                    },
                    lower_tick: $position_lower_tick,
                    upper_tick: $position_upper_tick,
                    liquidity: $position_liquidity,
                    alm_strategy_id: $position_alm_strategy_id
                });
            )*
            $(
                positions.insert_alm_strategy_position(
                    $alm_strategy_position_owner,
                    from,
                    None,
                    None,
                    $alm_strategy_position_liquidity,
                    $alm_strategy_position_strategy_id
                ).unwrap();
            )*

            positions.update_alm_weights(from).unwrap();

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
                price: $amm_pool_price,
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
            let weight_target_token = None;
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
                        invert_tokens,
                        weight_target_token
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
                invert_tokens,
                weight_target_token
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
                tick: 0,
                price: 0.0
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                alm_strategy_id: None
            }],
            alm_strategy_positions: [],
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
                tick: 0,
                price: 0.0
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                alm_strategy_id: None
            }],
            alm_strategy_positions: [],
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
                tick: 0,
                price: 0.0
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                alm_strategy_id: None
            }],
            alm_strategy_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });
    }

    #[tokio::test]
    async fn test_multiple_positions_asdfasdf() {
        let first_owner = Address::random();
        let second_owner = Address::random();
        let third_owner = Address::random();
        let fourth_owner = Address::random();

        let alm_strategy_id = Bytes::from_static(&[1]);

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
                tick: 0,
                price: 0.0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                }
            ],
            alm_strategy_positions: [],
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
                tick: 0,
                price: 0.0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                }
            ],
            alm_strategy_positions: [],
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
                tick: 0,
                price: 0.0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                }
            ],
            alm_strategy_positions: [],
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
                tick: 0,
                price: 0.0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                },
                {
                    owner: first_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -20,
                    upper_tick: -10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                }
            ],
            alm_strategy_positions: [],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 }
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
                tick: 0,
                price: 0.0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                },
                {
                    owner: second_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: Some(alm_strategy_id.clone())
                }
            ],
            alm_strategy_positions: [
                {
                    owner: third_owner,
                    weight: 200.0,
                    minimum_weight: 200.0,
                    liquidity: U256::from_str_radix("200000", 10).unwrap(),
                    strategy_id: alm_strategy_id.clone(),
                },
                {
                    owner: fourth_owner,
                    weight: 800.0,
                    minimum_weight: 800.0,
                    liquidity: U256::from_str_radix("800000", 10).unwrap(),
                    strategy_id: alm_strategy_id.clone(),
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 },
                { account: third_owner, amount: 800.0 },
                { account: fourth_owner, amount: 3200.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 15,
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
                tick: 0,
                price: 0.0
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: None
                },
                {
                    owner: second_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    alm_strategy_id: Some(alm_strategy_id.clone())
                }
            ],
            alm_strategy_positions: [
                {
                    owner: third_owner,
                    weight: 200.0,
                    minimum_weight: 200.0,
                    liquidity: U256::from_str_radix("200000", 10).unwrap(),
                    strategy_id: alm_strategy_id.clone(),
                },
                {
                    owner: fourth_owner,
                    weight: 800.0,
                    minimum_weight: 800.0,
                    liquidity: U256::from_str_radix("800000", 10).unwrap(),
                    strategy_id: alm_strategy_id.clone(),
                }
            ],
            updates: [
                Update {
                    timestamp: chrono::DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::AlmLiquidityChange {
                        strategy_id: alm_strategy_id.clone(),
                        owner: third_owner,
                        delta: I256::from_dec_str("600000").unwrap(),
                    }
                }
            ],
            distributions: [
                { account: first_owner, amount: 3000.0 },
                { account: third_owner, amount: 900.0 },
                { account: fourth_owner, amount: 1800.0 }
            ]
        });
    }
}
