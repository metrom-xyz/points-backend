use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, U256};
use anyhow::Context;
use metrom_commons::utils::humanize_u256;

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

pub fn concentrated_amm_pool_position_weight(
    position: &ConcentratedLiquidityAmmPoolPosition,
    amm_pool: &ConcentratedLiquidityAmmPool,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
) -> anyhow::Result<f64> {
    let token0_usd_price = *resolved_token_prices
        .get(&amm_pool.token0.address)
        .with_context(|| {
            format!(
                "Could not get USD token price for token 0 {}",
                amm_pool.token0.address
            )
        })?;
    let token1_usd_price = *resolved_token_prices
        .get(&amm_pool.token1.address)
        .with_context(|| {
            format!(
                "Could not get USD token price for token 1 {}",
                amm_pool.token1.address
            )
        })?;

    let lower_sqrt_price = sqrt_price_at_tick(position.lower_tick);
    let upper_sqrt_price = sqrt_price_at_tick(position.upper_tick);

    let (token0_tvl, token1_tvl) = if amm_pool.tick < position.lower_tick {
        // Position is above the current price → holds only token0
        let numerator = position.liquidity * (upper_sqrt_price - lower_sqrt_price);
        let denominator = (lower_sqrt_price * upper_sqrt_price) >> 96;

        (
            humanize_u256(numerator / denominator, amm_pool.token0.decimals as u8)?,
            0.0,
        )
    } else if amm_pool.tick >= position.upper_tick {
        // Position is below the current price → holds only token1

        (
            0.0,
            humanize_u256(
                (position.liquidity * (upper_sqrt_price - lower_sqrt_price)) >> 96,
                amm_pool.token1.decimals as u8,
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
                amm_pool.token0.decimals as u8,
            )?,
            humanize_u256(
                (position.liquidity * (current_pool_sqrt_price - lower_sqrt_price)) >> 96,
                amm_pool.token1.decimals as u8,
            )?,
        )
    };

    Ok((token0_tvl * token0_usd_price) + (token1_tvl * token1_usd_price))
}

pub fn full_range_amm_pool_position_weight(
    position: &FullRangeLiquidityAmmPoolPosition,
    amm_pool: &FullRangeLiquidityAmmPool,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
) -> anyhow::Result<f64> {
    let multiplier = position.liquidity * BIPS_SCALE / amm_pool.liquidity;
    let multiplier: i32 = multiplier.try_into()?;
    let multiplier = (multiplier as f64) / 10_000.0;

    let mut weight = 0.0;
    for token in amm_pool.tokens.iter() {
        let usd_price = resolved_token_prices.get(&token.address).with_context(|| {
            format!(
                "Could not get resolved token price for token {}",
                token.address
            )
        })?;
        weight += token.tvl * multiplier * usd_price;
    }

    Ok(weight)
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
