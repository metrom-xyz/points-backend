use std::collections::BTreeMap;

use alloy::primitives::Address;
use chrono::NaiveDateTime;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DebtTarget {
    pub collateral: Address,
}

#[derive(Debug, Deserialize)]
pub struct StabilityPoolTarget {
    pub collateral: Address,
}

#[derive(Debug, Deserialize)]
pub struct AmmPoolTarget {
    pub brand: String,
    pub pool: Address,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum CampaignTarget {
    Debt(DebtTarget),
    StabilityPool(StabilityPoolTarget),
    AmmPoolLiquidity(AmmPoolTarget),
}

#[derive(Debug)]
pub struct Campaign {
    pub chain_id: i32,
    pub id: i32,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub target: CampaignTarget,
    pub multipliers: BTreeMap<i32, f64>,
}
