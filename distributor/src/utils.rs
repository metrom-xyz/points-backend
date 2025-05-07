use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use anyhow::Context;
use metrom_commons::utils::{humanize_u256, uniswap_v3_concentrated_liquidity_token_tvls};

use crate::{
    constants::{BIPS_SCALE, POINTS_SCALE},
    types::positions::{
        ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolPosition,
        FullRangeLiquidityAmmPool, FullRangeLiquidityAmmPoolPosition,
    },
};

pub fn concentrated_amm_pool_position_weight(
    position: &ConcentratedLiquidityAmmPoolPosition,
    amm_pool: &ConcentratedLiquidityAmmPool,
    invert_tokens: bool,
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

    let (token0_tvl, token1_tvl) = uniswap_v3_concentrated_liquidity_token_tvls(
        position.lower_tick,
        position.upper_tick,
        position.liquidity,
        amm_pool.tick,
    )?;

    let token0_tvl = humanize_u256(
        token0_tvl,
        if invert_tokens {
            amm_pool.token1.decimals
        } else {
            amm_pool.token0.decimals
        } as u8,
    )?;
    let token1_tvl = humanize_u256(
        token1_tvl,
        if invert_tokens {
            amm_pool.token0.decimals
        } else {
            amm_pool.token1.decimals
        } as u8,
    )?;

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
