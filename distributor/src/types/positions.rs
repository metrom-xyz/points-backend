use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, Bytes, U256};
use chrono::NaiveDateTime;

use crate::utils::{concentrated_amm_pool_position_weight, full_range_amm_pool_position_weight};

pub trait BasePositionExt<E> {
    fn base_mut(&mut self) -> &mut BasePosition;

    fn is_active_based_on_extra_data(&self, extra_data: &E) -> bool;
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

impl BasePositionExt<ConcentratedLiquidityAmmPool> for ConcentratedLiquidityAmmPoolPosition {
    fn base_mut(&mut self) -> &mut BasePosition {
        &mut self.base
    }

    fn is_active_based_on_extra_data(&self, amm_pool: &ConcentratedLiquidityAmmPool) -> bool {
        self.lower_tick <= amm_pool.tick && self.upper_tick >= amm_pool.tick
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
