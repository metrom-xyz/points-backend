use std::num::ParseFloatError;

use alloy::primitives::{
    utils::{format_units, UnitsError},
    I256, U256,
};
use thiserror::Error;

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
