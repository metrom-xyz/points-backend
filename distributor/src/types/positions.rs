use alloy::primitives::{Address, Bytes, U256};
use chrono::NaiveDateTime;

use crate::utils::{humanize_u256, sqrt_price_at_tick, HumanizeAmountError};

pub trait DistributablePosition {
    fn owner(&self) -> Address;

    fn last_accrued_at(&self) -> NaiveDateTime;

    fn update_last_accrued_at(&mut self, value: NaiveDateTime);

    fn minimum_weight(&self) -> f64;
}

#[derive(Debug)]
pub struct DebtPosition {
    pub id: Bytes,
    pub owner: Address,
    pub last_accrued_at: NaiveDateTime,
    pub debt: f64,
    pub minimum_debt: f64,
}

impl DistributablePosition for DebtPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.last_accrued_at
    }

    fn update_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.last_accrued_at = value;
        self.minimum_debt = self.debt;
    }

    fn minimum_weight(&self) -> f64 {
        self.minimum_debt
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
    pub id: Bytes,
    pub owner: Address,
    pub last_accrued_at: NaiveDateTime,
    pub usd_value: f64,
    pub minimum_usd_value: f64,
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
            id,
            owner,
            last_accrued_at,
            usd_value: 0.0,
            minimum_usd_value: 0.0,
            lower_tick,
            upper_tick,
            liquidity,
        };

        let usd_value = position.usd_value(amm_pool)?;
        position.usd_value = usd_value;
        position.minimum_usd_value = usd_value;

        Ok(position)
    }

    pub fn usd_value(&self, amm_pool: &AmmPool) -> Result<f64, HumanizeAmountError> {
        let lower_sqrt_price = sqrt_price_at_tick(self.lower_tick);
        let upper_sqrt_price = sqrt_price_at_tick(self.upper_tick);

        let (token0_tvl, token1_tvl) = if amm_pool.tick < self.lower_tick {
            // Position is below the current price → holds only token0
            let numerator = self.liquidity * (upper_sqrt_price - lower_sqrt_price);
            let denominator = lower_sqrt_price * upper_sqrt_price;

            (
                humanize_u256(numerator / denominator, amm_pool.token0_decimals as u8)?,
                0.0,
            )
        } else if amm_pool.tick >= self.upper_tick {
            // Position is above the current price → holds only token1

            (
                0.0,
                humanize_u256(
                    self.liquidity * (upper_sqrt_price - lower_sqrt_price),
                    amm_pool.token1_decimals as u8,
                )?,
            )
        } else {
            // Position spans the current tick → holds both token0 and token1
            let current_pool_sqrt_price = sqrt_price_at_tick(amm_pool.tick);

            let token0_numerator = self.liquidity * (upper_sqrt_price - current_pool_sqrt_price);
            let token0_denominator = current_pool_sqrt_price * upper_sqrt_price;

            (
                humanize_u256(
                    token0_numerator / token0_denominator,
                    amm_pool.token0_decimals as u8,
                )?,
                humanize_u256(
                    self.liquidity * (current_pool_sqrt_price - lower_sqrt_price),
                    amm_pool.token1_decimals as u8,
                )?,
            )
        };

        Ok(token0_tvl + token1_tvl)
    }
}

impl DistributablePosition for AmmPoolPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.last_accrued_at
    }

    fn update_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.last_accrued_at = value;
        self.minimum_usd_value = self.usd_value;
    }

    fn minimum_weight(&self) -> f64 {
        self.minimum_usd_value
    }
}
