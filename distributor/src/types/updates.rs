use alloy::primitives::Address;
use chrono::NaiveDateTime;

#[derive(Debug)]
pub struct AmmPoolSwap {
    pub timestamp: NaiveDateTime,
    pub from: Address,
    pub token_delta: f64,
}
