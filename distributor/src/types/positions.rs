use std::{collections::HashMap, fmt::Debug, sync::Arc};

use alloy::primitives::{Address, Bytes, U256};
use chrono::NaiveDateTime;
use metrom_commons::constants::U256_1_000_000;

use crate::utils::{concentrated_amm_pool_position_weight, full_range_amm_pool_position_weight};

pub trait BasePositionExt<E> {
    fn base_mut(&mut self) -> &mut BasePosition;

    fn is_active_based_on_extra_data(&self, extra_data: &E) -> bool;
}

pub trait BasePositionsExt<E> {
    type Position: BasePositionExt<E> + Debug;

    fn resolved(&mut self) -> anyhow::Result<Vec<&mut Self::Position>>;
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
    fn base_mut(&mut self) -> &mut BasePosition {
        self
    }

    fn is_active_based_on_extra_data(&self, _: &E) -> bool {
        // no extra data condition on base positions
        true
    }
}

impl<E> BasePositionsExt<E> for HashMap<Bytes, BasePosition> {
    type Position = BasePosition;

    fn resolved(&mut self) -> anyhow::Result<Vec<&mut Self::Position>> {
        Ok(self.values_mut().collect())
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
    fn base_mut(&mut self) -> &mut BasePosition {
        &mut self.base
    }

    fn is_active_based_on_extra_data(&self, amm_pool: &ConcentratedLiquidityAmmPool) -> bool {
        self.lower_tick <= amm_pool.tick && self.upper_tick >= amm_pool.tick
    }
}

impl ConcentratedLiquidityAmmPoolPosition {
    pub fn new_without_usd_value(
        amm_pool: &ConcentratedLiquidityAmmPool,
        invert_tokens: bool,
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
            resolved_token_prices,
        )?;
        position.base.weight = weight;
        position.base.minimum_weight = weight;

        Ok(position)
    }
}

#[derive(Debug)]
pub struct AlmStrategyPosition {
    pub owner: Address,
    pub last_accrued_at: NaiveDateTime,
    pub liquidity: U256,
    pub strategy_id: Bytes,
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

    pub fn insert_position(&mut self, position: AlmStrategyPosition) {
        self.positions.insert(position.owner, position);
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

    // used to return a references vec in the resolved_positions function
    // to avoid the borrow checker complaining
    resolved_alm_positions: Vec<ConcentratedLiquidityAmmPoolPosition>,
}

impl From<Vec<ConcentratedLiquidityAmmPoolPosition>> for ConcentratedLiquidityAmmPoolPositions {
    fn from(value: Vec<ConcentratedLiquidityAmmPoolPosition>) -> Self {
        Self {
            standalone: value
                .into_iter()
                .map(|pos| (pos.base.id.clone(), pos))
                .collect(),
            ..Default::default()
        }
    }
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
        position: AlmStrategyPosition,
    ) -> anyhow::Result<()> {
        if let Some(alm_strategy) = self.alm_strategies.get_mut(&position.strategy_id) {
            alm_strategy.insert_position(position);
        } else {
            anyhow::bail!("Tried to add an ALM strategy position for a non-registered ALM strategy with id {}", position.strategy_id)
        }

        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.standalone.is_empty() && self.alm_strategies.is_empty()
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

    pub fn resolved_positions(
        &mut self,
    ) -> anyhow::Result<Vec<&mut ConcentratedLiquidityAmmPoolPosition>> {
        let mut resolved_alm_positions = vec![];

        for (alm_strategy_id, alm_strategy) in self.alm_strategies.iter() {
            let total_alm_strategy_liquidity = alm_strategy
                .positions
                .iter()
                .fold(U256::ZERO, |acc, (_, position)| acc + position.liquidity);

            for (_, alm_position) in alm_strategy.positions.iter() {
                let liquidity_share_u256 =
                    alm_position.liquidity * U256_1_000_000 / total_alm_strategy_liquidity;
                let liquidity_share_f64: f64 = liquidity_share_u256.try_into()?;
                let liquidity_share_f64 = liquidity_share_f64 / 1_000_000.0;

                for (_, underlying_position) in alm_strategy.underlying_positions.iter() {
                    let owner_bytes: Bytes = alm_position.owner.0.into();

                    resolved_alm_positions.push(ConcentratedLiquidityAmmPoolPosition {
                        base: BasePosition {
                            id: Bytes::from([alm_strategy_id.clone(), owner_bytes].concat()),
                            owner: alm_position.owner,
                            last_accrued_at: alm_position.last_accrued_at,
                            weight: underlying_position.base.weight * liquidity_share_f64,
                            minimum_weight: underlying_position.base.minimum_weight
                                * liquidity_share_f64,
                        },
                        lower_tick: underlying_position.lower_tick,
                        upper_tick: underlying_position.upper_tick,
                        liquidity: underlying_position.liquidity * liquidity_share_u256
                            / U256_1_000_000,
                        alm_strategy_id: None,
                    });
                }
            }
        }

        self.resolved_alm_positions = resolved_alm_positions;

        let mut out: Vec<&mut ConcentratedLiquidityAmmPoolPosition> =
            self.standalone.values_mut().collect();
        out.extend(self.resolved_alm_positions.iter_mut());

        Ok(out)
    }

    pub fn finalize(
        self,
    ) -> (
        Vec<ConcentratedLiquidityAmmPoolPosition>,
        Vec<AlmStrategyPosition>,
    ) {
        let mut alm_strategy_positions = vec![];

        for alm_strategy in self.alm_strategies.into_values() {
            for (_, position) in alm_strategy.positions.into_iter() {
                alm_strategy_positions.push(position);
            }
        }

        (
            self.standalone.into_values().collect(),
            alm_strategy_positions,
        )
    }
}

impl BasePositionsExt<ConcentratedLiquidityAmmPool> for ConcentratedLiquidityAmmPoolPositions {
    type Position = ConcentratedLiquidityAmmPoolPosition;

    fn resolved(&mut self) -> anyhow::Result<Vec<&mut Self::Position>> {
        self.resolved_positions()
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

        let weight =
            full_range_amm_pool_position_weight(&position, amm_pool, resolved_token_prices)?;
        position.base.weight = weight;
        position.base.minimum_weight = weight;

        Ok(position)
    }
}

impl<E> BasePositionExt<E> for FullRangeLiquidityAmmPoolPosition {
    fn base_mut(&mut self) -> &mut BasePosition {
        &mut self.base
    }

    fn is_active_based_on_extra_data(&self, _: &E) -> bool {
        // no extra data condition on full range positions
        true
    }
}

impl<E> BasePositionsExt<E> for HashMap<Bytes, FullRangeLiquidityAmmPoolPosition> {
    type Position = FullRangeLiquidityAmmPoolPosition;

    fn resolved(&mut self) -> anyhow::Result<Vec<&mut Self::Position>> {
        Ok(self.values_mut().collect())
    }
}
