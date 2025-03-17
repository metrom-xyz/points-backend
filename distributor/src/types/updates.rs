use alloy::primitives::{Address, Bytes, I256, U256};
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
pub enum ConcentratedLiquidityAmmPoolUpdatePayload {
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
pub struct ConcentratedLiquidityAmmPoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: ConcentratedLiquidityAmmPoolUpdatePayload,
}

#[derive(Debug)]
pub enum FullRangeLiquidityAmmPoolUpdatePayload {
    Liquidity {
        owner: Address,
        delta: I256,
    },
    Transfer {
        from: Bytes,
        to: Address,
        amount: U256,
    },
}

pub struct FullRangeLiquidityAmmPoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: FullRangeLiquidityAmmPoolUpdatePayload,
}

#[derive(Debug)]
pub struct AmmPoolSwap {
    pub timestamp: NaiveDateTime,
    pub from: Address,
    pub token_in: Address,
    pub amount_in: f64,
    pub token_out: Address,
    pub amount_out: f64,
}
