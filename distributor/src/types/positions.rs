use alloy::primitives::{Address, Bytes, U256};
use chrono::NaiveDateTime;
use ruint::FromUintError;

use crate::utils::{
    concentrated_amm_pool_position_weight, full_range_amm_pool_position_weight, HumanizeAmountError,
};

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
pub struct ConcentratedLiquidityAmmPool {
    pub token0_decimals: i32,
    pub token1_decimals: i32,
    pub tick: i32,
}

#[derive(Debug)]
pub struct FullRangeLiquidityAmmPool {
    pub liquidity: U256,
    pub token_tvls: Vec<f64>,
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
        id: Bytes,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        lower_tick: i32,
        upper_tick: i32,
        liquidity: U256,
    ) -> Result<Self, HumanizeAmountError> {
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

        let weight = concentrated_amm_pool_position_weight(&position, amm_pool)?;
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
        owner: Address,
        last_accrued_at: NaiveDateTime,
        liquidity: U256,
    ) -> Result<Self, FromUintError<i32>> {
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

        let weight = full_range_amm_pool_position_weight(&position, amm_pool)?;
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
