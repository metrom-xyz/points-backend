use alloy::primitives::Address;
use chrono::NaiveDateTime;

#[derive(Debug)]
pub struct AmmPoolSwap {
    pub timestamp: NaiveDateTime,
    pub from: Address,
    pub token_in: Address,
    pub amount_in: f64,
    pub token_out: Address,
    pub amount_out: f64,
}
