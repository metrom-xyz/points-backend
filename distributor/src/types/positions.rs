use std::{collections::HashMap, fmt::Debug, sync::Arc};

use alloy::primitives::{Address, Bytes, I256, U256};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, Utc};
use metrom_commons::{constants::U256_1_000_000, subgraphs::SerdeAddress};
use serde::Deserialize;

use crate::utils::{concentrated_amm_pool_position_weight, full_range_amm_pool_position_weight};

pub trait BasePositionExt<E>: Debug {
    fn minimum_weight(&self) -> f64;

    fn owner(&self) -> Address;

    fn last_accrued_at(&self) -> NaiveDateTime;

    fn set_last_accrued_at(&mut self, value: NaiveDateTime);

    fn fully_reset(&mut self);

    fn reset_minimum_weight(&mut self);

    fn is_active_based_on_extra_data(&self, extra_data: &E) -> bool;
}

pub trait BasePositionsExt<E>: Debug {
    fn resolved(&mut self) -> anyhow::Result<Vec<&mut dyn BasePositionExt<E>>>;
}

#[derive(Debug)]
pub struct BasePosition {
    pub id: Bytes,
    pub owner: Address,
    pub last_accrued_at: NaiveDateTime,
    pub weight: f64,
    pub minimum_weight: f64,
}

impl<E> BasePositionExt<E> for BasePosition {
    fn minimum_weight(&self) -> f64 {
        self.minimum_weight
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.last_accrued_at
    }

    fn set_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.last_accrued_at = value;
    }

    fn fully_reset(&mut self) {
        self.weight = 0.0;
        self.minimum_weight = 0.0;
    }

    fn reset_minimum_weight(&mut self) {
        self.minimum_weight = self.weight;
    }

    fn is_active_based_on_extra_data(&self, _: &E) -> bool {
        // no extra data condition on base positions
        true
    }
}

impl<E> BasePositionsExt<E> for HashMap<Bytes, BasePosition> {
    fn resolved(&mut self) -> anyhow::Result<Vec<&mut dyn BasePositionExt<E>>> {
        Ok(self
            .values_mut()
            .map(|pos| pos as &mut dyn BasePositionExt<E>)
            .collect())
    }
}

#[derive(Debug)]
pub struct TokenAddressWithDecimals {
    pub address: Address,
    pub decimals: i32,
}

#[derive(Debug)]
pub struct ConcentratedLiquidityAmmPool {
    pub token0: TokenAddressWithDecimals,
    pub token1: TokenAddressWithDecimals,
    pub tick: i32,
    pub sqrt_price_x96: U256,
}

#[derive(Debug)]
pub struct TokenAddressWithTvl {
    pub address: Address,
    pub tvl: f64,
}

#[derive(Debug)]
pub struct FullRangeLiquidityAmmPool {
    pub liquidity: U256,
    pub tokens: Vec<TokenAddressWithTvl>,
}

#[derive(Debug)]
pub struct ConcentratedLiquidityAmmPoolPosition {
    pub base: BasePosition,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: U256,
    pub alm_strategy_id: Option<Bytes>,
}

impl BasePositionExt<ConcentratedLiquidityAmmPool> for ConcentratedLiquidityAmmPoolPosition {
    fn minimum_weight(&self) -> f64 {
        self.base.minimum_weight
    }

    fn owner(&self) -> Address {
        self.base.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.base.last_accrued_at
    }

    fn set_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.base.last_accrued_at = value;
    }

    fn fully_reset(&mut self) {
        self.base.weight = 0.0;
        self.base.minimum_weight = 0.0;
    }

    fn reset_minimum_weight(&mut self) {
        self.base.minimum_weight = self.base.weight;
    }

    fn is_active_based_on_extra_data(&self, amm_pool: &ConcentratedLiquidityAmmPool) -> bool {
        self.lower_tick <= amm_pool.tick && self.upper_tick >= amm_pool.tick
    }
}

impl ConcentratedLiquidityAmmPoolPosition {
    #[allow(clippy::too_many_arguments)]
    pub fn new_without_usd_value(
        amm_pool: &ConcentratedLiquidityAmmPool,
        invert_tokens: bool,
        weight_target_token: Option<Address>,
        resolved_token_prices: Arc<HashMap<Address, f64>>,
        id: Bytes,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        lower_tick: i32,
        upper_tick: i32,
        liquidity: U256,
        alm_strategy_id: Option<Bytes>,
    ) -> anyhow::Result<Self> {
        let mut position = Self {
            base: BasePosition {
                id,
                owner,
                last_accrued_at,
                weight: 0.0,
                minimum_weight: 0.0,
            },
            lower_tick,
            upper_tick,
            liquidity,
            alm_strategy_id,
        };

        let weight = concentrated_amm_pool_position_weight(
            &position,
            amm_pool,
            invert_tokens,
            weight_target_token,
            resolved_token_prices,
        )?;
        position.base.weight = weight;
        position.base.minimum_weight = weight;

        Ok(position)
    }

    pub fn update(
        &mut self,
        liquidity_delta: I256,
        timestamp: NaiveDateTime,
        amm_pool: &ConcentratedLiquidityAmmPool,
        invert_tokens: bool,
        weight_target_token: Option<Address>,
        resolved_token_prices: Arc<HashMap<Address, f64>>,
    ) -> anyhow::Result<()> {
        let previous_weight = self.base.weight;

        let absolute_delta: U256 = liquidity_delta
            .abs()
            .try_into()
            .with_context(|| format!("Invalid liquidity delta {liquidity_delta}"))?;

        if liquidity_delta.is_negative() {
            self.liquidity = self
                .liquidity
                .checked_sub(absolute_delta)
                .with_context(|| {
                    format!(
                        "Removed more than allowed on position owned by {} (has {}, removed {})",
                        self.base.owner, self.liquidity, absolute_delta
                    )
                })?;
        } else {
            self.liquidity += absolute_delta;
        }

        self.base.weight = concentrated_amm_pool_position_weight(
            self,
            amm_pool,
            invert_tokens,
            weight_target_token,
            resolved_token_prices,
        )?;

        if previous_weight == 0.0 && self.base.weight > 0.0 {
            // the position is now ready to accrue points
            // again, let's reset every counter
            self.base.minimum_weight = self.base.weight;
            self.base.last_accrued_at = timestamp;
        } else if self.base.weight < self.base.minimum_weight {
            self.base.minimum_weight = self.base.weight;
        }

        Ok(())
    }
}

#[derive(Debug)]
pub struct AlmStrategyPosition {
    pub base: BasePosition,
    pub liquidity: U256,
    pub strategy_id: Bytes,
}

impl BasePositionExt<ConcentratedLiquidityAmmPool> for AlmStrategyPosition {
    fn minimum_weight(&self) -> f64 {
        self.base.minimum_weight
    }

    fn owner(&self) -> Address {
        self.base.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.base.last_accrued_at
    }

    fn set_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.base.last_accrued_at = value;
    }

    fn fully_reset(&mut self) {
        self.base.weight = 0.0;
        self.base.minimum_weight = 0.0;
    }

    fn reset_minimum_weight(&mut self) {
        self.base.minimum_weight = self.base.weight;
    }

    fn is_active_based_on_extra_data(&self, _: &ConcentratedLiquidityAmmPool) -> bool {
        // We assume ALM positions to always be active
        true
    }
}

#[derive(Debug, Default)]
pub struct AlmStrategy {
    underlying_positions: HashMap<Bytes, ConcentratedLiquidityAmmPoolPosition>,
    positions: HashMap<Address, AlmStrategyPosition>,
}

impl AlmStrategy {
    pub fn insert_underlying_position(&mut self, position: ConcentratedLiquidityAmmPoolPosition) {
        self.underlying_positions
            .insert(position.base.id.clone(), position);
    }

    pub fn insert_position(
        &mut self,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        weight: Option<f64>,
        minimum_weight: Option<f64>,
        liquidity: U256,
        strategy_id: Bytes,
    ) {
        let owner_bytes: Bytes = owner.0.into();

        self.positions.insert(
            owner,
            AlmStrategyPosition {
                base: BasePosition {
                    id: Bytes::from([strategy_id.clone(), owner_bytes].concat()),
                    owner,
                    last_accrued_at,
                    weight: weight.unwrap_or(0.0),
                    minimum_weight: minimum_weight.unwrap_or(0.0),
                },
                liquidity,
                strategy_id,
            },
        );
    }

    pub fn underlying_position_by_id(
        &mut self,
        id: &Bytes,
    ) -> Option<&mut ConcentratedLiquidityAmmPoolPosition> {
        self.underlying_positions.get_mut(id)
    }

    pub fn position_by_owner(&mut self, owner: &Address) -> Option<&mut AlmStrategyPosition> {
        self.positions.get_mut(owner)
    }
}

#[derive(Debug, Default)]
pub struct ConcentratedLiquidityAmmPoolPositions {
    standalone: HashMap<Bytes, ConcentratedLiquidityAmmPoolPosition>,
    alm_strategies: HashMap<Bytes, AlmStrategy>,
}

impl ConcentratedLiquidityAmmPoolPositions {
    pub fn insert_concentrated(&mut self, position: ConcentratedLiquidityAmmPoolPosition) {
        if let Some(ref alm_strategy_id) = position.alm_strategy_id {
            self.alm_strategies
                .entry(alm_strategy_id.clone())
                .or_default()
                .insert_underlying_position(position);
        } else {
            self.standalone.insert(position.base.id.clone(), position);
        }
    }

    pub fn insert_alm_strategy_position(
        &mut self,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        weight: Option<f64>,
        minimum_weight: Option<f64>,
        liquidity: U256,
        strategy_id: Bytes,
    ) -> anyhow::Result<()> {
        if let Some(alm_strategy) = self.alm_strategies.get_mut(&strategy_id) {
            alm_strategy.insert_position(
                owner,
                last_accrued_at,
                weight,
                minimum_weight,
                liquidity,
                strategy_id,
            );
        } else {
            anyhow::bail!("Tried to add an ALM strategy position for a non-registered ALM strategy with id {strategy_id}");
        }

        Ok(())
    }

    pub fn alm_strategy_ids(&self) -> Vec<Bytes> {
        self.alm_strategies.keys().cloned().collect()
    }

    pub fn concentrated_position_by_id(
        &mut self,
        id: &Bytes,
    ) -> Option<&mut ConcentratedLiquidityAmmPoolPosition> {
        let standalone = self.standalone.get_mut(id);
        if standalone.is_some() {
            return standalone;
        }

        for alm_strategy in self.alm_strategies.values_mut() {
            let underlying = alm_strategy.underlying_position_by_id(id);
            if underlying.is_some() {
                return underlying;
            }
        }

        None
    }

    pub fn alm_strategy_by_id(&mut self, id: &Bytes) -> Option<&mut AlmStrategy> {
        self.alm_strategies.get_mut(id)
    }

    pub fn update_weights(
        &mut self,
        timestamp: NaiveDateTime,
        amm_pool: &ConcentratedLiquidityAmmPool,
        invert_tokens: bool,
        weight_target_token: Option<Address>,
        resolved_token_prices: Arc<HashMap<Address, f64>>,
    ) -> anyhow::Result<()> {
        // update standalone positions
        for position in self.standalone.values_mut() {
            position.update(
                I256::ZERO,
                timestamp,
                amm_pool,
                invert_tokens,
                weight_target_token,
                resolved_token_prices.clone(),
            )?;
        }

        // update underlying alm positions
        for alm_strategy in self.alm_strategies.values_mut() {
            for position in alm_strategy.underlying_positions.values_mut() {
                position.update(
                    I256::ZERO,
                    timestamp,
                    amm_pool,
                    invert_tokens,
                    weight_target_token,
                    resolved_token_prices.clone(),
                )?;
            }
        }

        self.update_alm_weights(timestamp)?;

        Ok(())
    }

    pub fn update_alm_weights(&mut self, timestamp: NaiveDateTime) -> anyhow::Result<()> {
        for alm_strategy in self.alm_strategies.values_mut() {
            let total_alm_strategy_liquidity = alm_strategy
                .positions
                .iter()
                .fold(U256::ZERO, |acc, (_, position)| acc + position.liquidity);

            for alm_position in alm_strategy.positions.values_mut() {
                let liquidity_share: f64 =
                    (alm_position.liquidity * U256_1_000_000 / total_alm_strategy_liquidity).into();
                let liquidity_share = liquidity_share / 1_000_000.0;

                let previous_weight = alm_position.base.weight;

                alm_position.base.weight = alm_strategy
                    .underlying_positions
                    .values()
                    .fold(0.0, |acc, position| {
                        acc + position.base.weight * liquidity_share
                    });

                if previous_weight == 0.0 && alm_position.base.weight > 0.0 {
                    // the position is now ready to accrue points
                    // again, let's reset every counter
                    alm_position.base.minimum_weight = alm_position.base.weight;
                    alm_position.base.last_accrued_at = timestamp;
                } else if alm_position.base.weight < alm_position.base.minimum_weight {
                    alm_position.base.minimum_weight = alm_position.base.weight;
                }
            }
        }

        Ok(())
    }

    pub fn finalize(
        self,
    ) -> (
        Vec<ConcentratedLiquidityAmmPoolPosition>,
        Vec<AlmStrategyPosition>,
    ) {
        let mut concentrated_positions: Vec<ConcentratedLiquidityAmmPoolPosition> =
            self.standalone.into_values().collect();
        let mut alm_strategy_positions = vec![];

        for alm_strategy in self.alm_strategies.into_values() {
            concentrated_positions.extend(alm_strategy.underlying_positions.into_values());
            alm_strategy_positions.extend(alm_strategy.positions.into_values());
        }

        (concentrated_positions, alm_strategy_positions)
    }
}

impl BasePositionsExt<ConcentratedLiquidityAmmPool> for ConcentratedLiquidityAmmPoolPositions {
    fn resolved(
        &mut self,
    ) -> anyhow::Result<Vec<&mut dyn BasePositionExt<ConcentratedLiquidityAmmPool>>> {
        let mut resolved_positions: Vec<&mut dyn BasePositionExt<ConcentratedLiquidityAmmPool>> =
            self.standalone
                .values_mut()
                .map(|pos| pos as &mut dyn BasePositionExt<ConcentratedLiquidityAmmPool>)
                .collect();

        for alm_strategy in self.alm_strategies.values_mut() {
            for alm_position in alm_strategy.positions.values_mut() {
                resolved_positions
                    .push(alm_position as &mut dyn BasePositionExt<ConcentratedLiquidityAmmPool>);
            }
        }

        Ok(resolved_positions)
    }
}

#[derive(Debug)]
pub struct FullRangeLiquidityAmmPoolPosition {
    pub base: BasePosition,
    pub liquidity: U256,
}

impl FullRangeLiquidityAmmPoolPosition {
    pub fn new_without_usd_value(
        amm_pool: &FullRangeLiquidityAmmPool,
        resolved_token_prices: Arc<HashMap<Address, f64>>,
        weight_target_token: Option<Address>,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        liquidity: U256,
    ) -> anyhow::Result<Self> {
        let mut position = Self {
            base: BasePosition {
                id: owner.0.into(),
                owner,
                last_accrued_at,
                weight: 0.0,
                minimum_weight: 0.0,
            },
            liquidity,
        };

        let weight = full_range_amm_pool_position_weight(
            &position,
            amm_pool,
            weight_target_token,
            resolved_token_prices,
        )?;
        position.base.weight = weight;
        position.base.minimum_weight = weight;

        Ok(position)
    }
}

impl<E> BasePositionExt<E> for FullRangeLiquidityAmmPoolPosition {
    fn minimum_weight(&self) -> f64 {
        self.base.minimum_weight
    }

    fn owner(&self) -> Address {
        self.base.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.base.last_accrued_at
    }

    fn set_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.base.last_accrued_at = value;
    }

    fn fully_reset(&mut self) {
        self.base.weight = 0.0;
        self.base.minimum_weight = 0.0;
    }

    fn reset_minimum_weight(&mut self) {
        self.base.minimum_weight = self.base.weight;
    }

    fn is_active_based_on_extra_data(&self, _: &E) -> bool {
        // no extra data condition on full range positions
        true
    }
}

impl<E> BasePositionsExt<E> for HashMap<Bytes, FullRangeLiquidityAmmPoolPosition> {
    fn resolved(&mut self) -> anyhow::Result<Vec<&mut dyn BasePositionExt<E>>> {
        Ok(self
            .values_mut()
            .map(|pos| pos as &mut dyn BasePositionExt<E>)
            .collect())
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiquidityLandPosition {
    pub wallet_address: SerdeAddress,
    pub date: DateTime<Utc>,
    #[allow(dead_code)]
    pub total_value_usd: Option<f64>,
    #[allow(dead_code)]
    pub referal_address: Option<SerdeAddress>,
}
