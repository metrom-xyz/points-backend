use std::{collections::BTreeMap, fmt::Display};

use alloy::{
    hex::ToHexExt,
    primitives::{Address, B256},
};
use chrono::NaiveDateTime;
use serde::Deserialize;
use thiserror::Error;
use tokio_postgres::types::{FromSql, ToSql};

#[derive(Debug, Deserialize)]
pub struct DebtTarget {
    pub collateral: Address,
}

#[derive(Debug, Deserialize)]
pub struct StabilityPoolTarget {
    pub collateral: Address,
}

#[derive(Debug, Deserialize, Copy, Clone)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type", content = "value")]
pub enum PoolId {
    Address(Address),
    B256(B256),
}

impl PoolId {
    pub fn encode_hex_with_prefix(&self) -> String {
        match self {
            Self::Address(value) => value.encode_hex_with_prefix(),
            Self::B256(value) => value.encode_hex_with_prefix(),
        }
    }
}

impl Display for PoolId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Address(value) => write!(f, "{value}"),
            Self::B256(value) => write!(f, "{value}"),
        }
    }
}

#[derive(Error, Debug)]
pub enum PoolIdFromSql {
    #[error("Invalid bytes length {0} for pool id, expected 20 or 32")]
    InvalidBytesLength(usize),
}

impl<'a> FromSql<'a> for PoolId {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let bytes = <Vec<u8> as FromSql>::from_sql(ty, raw)?;
        match bytes.len() {
            20 => Ok(Self::Address(Address(bytes[..20].try_into().unwrap()))),
            32 => Ok(Self::Address(Address(bytes[..32].try_into().unwrap()))),
            length => Err(PoolIdFromSql::InvalidBytesLength(length).into()),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);
}

impl ToSql for PoolId {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        match self {
            Self::Address(value) => value.to_sql(ty, out),
            Self::B256(value) => value.to_sql(ty, out),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);

    tokio_postgres::types::to_sql_checked!();
}

#[derive(Debug, Deserialize)]
pub struct AmmPoolTarget {
    pub brand: String,
    pub pool_id: PoolId,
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
