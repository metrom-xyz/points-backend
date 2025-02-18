use alloy::primitives::{Address, Bytes, I256};
use chrono::NaiveDateTime;

#[derive(Debug)]
pub enum DebtUpdatePayload {
    Change { owner: Address, delta: f64 },
    TroveTransfer { to: Address },
}

#[derive(Debug)]
pub struct DebtUpdate {
    pub position_id: Bytes,
    pub timestamp: NaiveDateTime,
    pub payload: DebtUpdatePayload,
}

#[derive(Debug)]
pub struct StabilityPoolUpdate {
    pub position_id: Bytes,
    pub timestamp: NaiveDateTime,
    pub owner: Address,
    pub delta: f64,
}

#[derive(Debug)]
pub enum AmmPoolUpdatePayload {
    Liquidity {
        position_id: Bytes,
        owner: Address,
        lower_tick: i32,
        upper_tick: i32,
        delta: I256,
    },
    Transfer {
        position_id: Bytes,
        to: Address,
    },
    Tick(i32),
}

#[derive(Debug)]
pub struct AmmPoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: AmmPoolUpdatePayload,
}
