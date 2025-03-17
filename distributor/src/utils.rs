use std::num::ParseFloatError;

use alloy::primitives::{
    utils::{format_units, UnitsError},
    I256, U256,
};
use ruint::FromUintError;
use thiserror::Error;

use crate::{
    constants::{BIPS_SCALE, POINTS_SCALE},
    types::positions::{
        ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolPosition,
        FullRangeLiquidityAmmPool, FullRangeLiquidityAmmPoolPosition,
    },
};

pub fn sqrt_price_at_tick(tick: i32) -> U256 {
    let sqrt_price = 1.0001f64.powf(tick as f64 / 2.0);
    U256::from((sqrt_price * (1u128 << 96) as f64) as u128)
}

#[derive(Error, Debug)]
pub enum HumanizeAmountError {
    #[error("Could not humanize amount")]
    Format(#[source] UnitsError),
    #[error("Could not parse humanized amount")]
    Parse(#[source] ParseFloatError),
}

macro_rules! impl_humanize_amount {
    ($name:ident, $type:ty) => {
        pub fn $name(amount: $type, decimals: u8) -> Result<f64, HumanizeAmountError> {
            format_units(amount, decimals)
                .map_err(HumanizeAmountError::Format)?
                .parse::<f64>()
                .map_err(HumanizeAmountError::Parse)
        }
    };
}

impl_humanize_amount!(humanize_u256, U256);
impl_humanize_amount!(humanize_i256, I256);

// TODO: here we assume all the tokens in the pool to be priced at 1 USD, try to address this if necessary
pub fn concentrated_amm_pool_position_weight(
    position: &ConcentratedLiquidityAmmPoolPosition,
    amm_pool: &ConcentratedLiquidityAmmPool,
) -> Result<f64, HumanizeAmountError> {
    let lower_sqrt_price = sqrt_price_at_tick(position.lower_tick);
    let upper_sqrt_price = sqrt_price_at_tick(position.upper_tick);

    let (token0_tvl, token1_tvl) = if amm_pool.tick < position.lower_tick {
        // Position is below the current price → holds only token0
        let numerator = position.liquidity * (upper_sqrt_price - lower_sqrt_price);
        let denominator = (lower_sqrt_price * upper_sqrt_price) >> 96;

        (
            humanize_u256(numerator / denominator, amm_pool.token0_decimals as u8)?,
            0.0,
        )
    } else if amm_pool.tick >= position.upper_tick {
        // Position is above the current price → holds only token1

        (
            0.0,
            humanize_u256(
                (position.liquidity * (upper_sqrt_price - lower_sqrt_price)) >> 96,
                amm_pool.token1_decimals as u8,
            )?,
        )
    } else {
        // Position spans the current tick → holds both token0 and token1
        let current_pool_sqrt_price = sqrt_price_at_tick(amm_pool.tick);

        let token0_numerator = position.liquidity * (upper_sqrt_price - current_pool_sqrt_price);
        let token0_denominator = (current_pool_sqrt_price * upper_sqrt_price) >> 96;

        (
            humanize_u256(
                token0_numerator / token0_denominator,
                amm_pool.token0_decimals as u8,
            )?,
            humanize_u256(
                (position.liquidity * (current_pool_sqrt_price - lower_sqrt_price)) >> 96,
                amm_pool.token1_decimals as u8,
            )?,
        )
    };

    Ok(token0_tvl + token1_tvl)
}

// TODO: here we assume all the tokens in the pool to be priced at 1 USD, try to address this if necessary
pub fn full_range_amm_pool_position_weight(
    position: &FullRangeLiquidityAmmPoolPosition,
    amm_pool: &FullRangeLiquidityAmmPool,
) -> Result<f64, FromUintError<i32>> {
    let multiplier = position.liquidity * BIPS_SCALE / amm_pool.liquidity;
    let multiplier: i32 = multiplier.try_into()?;
    let multiplier = multiplier as f64;

    Ok(amm_pool
        .token_tvls
        .iter()
        .fold(0.0, |acc, tvl| acc + tvl * multiplier))
}

pub fn scale_points(amount: f64) -> f64 {
    (amount * POINTS_SCALE).round() / POINTS_SCALE
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    pub fn test_sqrt_price_at_tick() {
        assert_eq!(
            sqrt_price_at_tick(0),
            "79228162514264337593543950336".parse().unwrap()
        );
    }
}
