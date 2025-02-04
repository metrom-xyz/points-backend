pub mod blocks;
pub mod liquity_v2;

use std::num::ParseFloatError;

use alloy::primitives::{
    utils::{format_units, UnitsError},
    I256, U256,
};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum HumanizeAmountError {
    #[error("Could not humanize amount")]
    Format(#[source] UnitsError),

    #[error("Could not parse humanized amount")]
    Parse(#[source] ParseFloatError),
}

macro_rules! impl_humanize_amount {
    ($name:ident, $type:ty) => {
        fn $name(amount: $type) -> Result<f64, HumanizeAmountError> {
            format_units(amount, 18)
                .map_err(HumanizeAmountError::Format)?
                .parse::<f64>()
                .map_err(HumanizeAmountError::Parse)
        }
    };
}

impl_humanize_amount!(humanize_u256, U256);
impl_humanize_amount!(humanize_i256, I256);
