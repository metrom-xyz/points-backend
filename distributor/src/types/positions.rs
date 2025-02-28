use alloy::primitives::{Address, Bytes, U256};
use chrono::NaiveDateTime;

use crate::utils::{amm_pool_position_weight, HumanizeAmountError};

pub trait BasePositionExt<E> {
    fn base_mut(&mut self) -> &mut BasePosition;

    fn is_active_based_on_extra_data(&self, extra_data: &E) -> bool;
}

#[derive(Debug)]
pub struct BasePosition {
    pub id: Bytes,
    pub owner: Address,
    pub accrued_for_seconds: i32,
    pub last_accrued_at: NaiveDateTime,
    pub previously_accrued: f64,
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
pub struct AmmPool {
    pub token0_decimals: i32,
    pub token1_decimals: i32,
    pub tick: i32,
}

#[derive(Debug)]
pub struct AmmPoolPosition {
    pub base: BasePosition,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: U256,
}

impl AmmPoolPosition {
    pub fn new_without_usd_value(
        amm_pool: &AmmPool,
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
                accrued_for_seconds: 0,
                previously_accrued: 0.0,
                weight: 0.0,
                minimum_weight: 0.0,
            },
            lower_tick,
            upper_tick,
            liquidity,
        };

        let weight = amm_pool_position_weight(&position, amm_pool)?;
        position.base.weight = weight;
        position.base.minimum_weight = weight;

        Ok(position)
    }
}

impl BasePositionExt<AmmPool> for AmmPoolPosition {
    fn base_mut(&mut self) -> &mut BasePosition {
        &mut self.base
    }

    fn is_active_based_on_extra_data(&self, amm_pool: &AmmPool) -> bool {
        self.lower_tick <= amm_pool.tick && self.upper_tick >= amm_pool.tick
    }
}
