use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

#[derive(Debug)]
pub struct AmmPoolSwap {
    pub timestamp: NaiveDateTime,
    pub from: Address,
    pub token_delta: f64,
}
