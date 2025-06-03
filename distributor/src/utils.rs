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
    weight_target_token: Option<Address>,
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
        amm_pool.price,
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

    let token0_usd_tvl = token0_tvl * token0_usd_price;
    let token1_usd_tvl = token1_tvl * token1_usd_price;

    if let Some(weight_target_token) = weight_target_token {
        if weight_target_token == amm_pool.token0.address {
            Ok(token0_usd_tvl)
        } else if weight_target_token == amm_pool.token1.address {
            Ok(token1_usd_tvl)
        } else {
            anyhow::bail!(
                "A weight target token was specified ({}) but it's not in the targeted pool, which contains {} and {}",
                weight_target_token,
                amm_pool.token0.address,
                amm_pool.token1.address
            );
        }
    } else {
        Ok(token0_usd_tvl + token1_usd_tvl)
    }
}

pub fn full_range_amm_pool_position_weight(
    position: &FullRangeLiquidityAmmPoolPosition,
    amm_pool: &FullRangeLiquidityAmmPool,
    weight_target_token: Option<Address>,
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
        if weight_target_token.is_none_or(|address| address == token.address) {
            weight += token.tvl * multiplier * usd_price;
        }
    }

    Ok(weight)
}

pub fn scale_points(amount: f64) -> f64 {
    (amount * POINTS_SCALE).round() / POINTS_SCALE
}

#[cfg(test)]
mod test {
    use alloy::primitives::{address, Bytes, U256};
    use chrono::Utc;

    use crate::types::positions::{BasePosition, TokenAddressWithDecimals};

    use super::*;

    #[test]
    pub fn test_concentrated_liquidity_weigh() {
        let token0_address = address!("0x0000baa0b1678229863c0a941c1056b83a1955f5");
        let token1_address = Address::random();

        let mut resolved_token_prices = HashMap::new();
        resolved_token_prices.insert(token0_address, 1.0);
        resolved_token_prices.insert(token1_address, 10_000.0);

        let weight = concentrated_amm_pool_position_weight(
            &ConcentratedLiquidityAmmPoolPosition {
                base: BasePosition {
                    id: Bytes::new(),
                    owner: Address::random(),
                    last_accrued_at: Utc::now().naive_utc(),
                    minimum_weight: 0.0,
                    weight: 0.0,
                },
                lower_tick: -276450,
                upper_tick: -276200,
                liquidity: U256::from_str_radix("1964799596295725", 10).unwrap(),
                alm_strategy_id: None,
            },
            &ConcentratedLiquidityAmmPool {
                token0: TokenAddressWithDecimals {
                    address: token0_address,
                    decimals: 18,
                },
                token1: TokenAddressWithDecimals {
                    address: token1_address,
                    decimals: 6,
                },
                tick: -276210,
                price: 1.0,
            },
            false,
            Some(token0_address),
            Arc::new(resolved_token_prices),
        )
        .unwrap();

        println!("weight: {}", weight)
    }
}
