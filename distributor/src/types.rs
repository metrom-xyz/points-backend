use alloy::primitives::{Address, Bytes};
use chrono::{DateTime, NaiveDateTime};
use num_enum::TryFromPrimitive;
use serde::Deserialize;
use thiserror::Error;
use tokio_postgres::types::{FromSql, ToSql};

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, TryFromPrimitive, Deserialize)]
#[repr(i32)]
#[serde(rename_all = "camelCase")]
pub enum CampaignType {
    Debt = 1,
    StabilityPoolDeposit = 2,
}

impl<'a> FromSql<'a> for CampaignType {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<i32 as FromSql>::from_sql(ty, raw)?.try_into()?)
    }

    tokio_postgres::types::accepts!(INT4);
}

impl ToSql for CampaignType {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        (*self as i32).to_sql(ty, out)
    }

    tokio_postgres::types::accepts!(INT4);

    tokio_postgres::types::to_sql_checked!();
}

#[derive(Debug)]
pub struct Campaign {
    pub id: i32,
    pub r#type: CampaignType,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub collateral: Address,
    pub multiplier: f64,
    pub interval_seconds: i32,
}

#[derive(Error, Debug)]
pub enum FromCampaignConfigError {
    #[error("Cannot convert UNIX timestamp {0} to naive date tune")]
    ConvertTimestamp(i64),
}

impl TryFrom<CampaignConfig> for Campaign {
    type Error = FromCampaignConfigError;

    fn try_from(value: CampaignConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            r#type: value.r#type,
            from: DateTime::from_timestamp(value.from, 0)
                .ok_or(FromCampaignConfigError::ConvertTimestamp(value.from))?
                .naive_utc(),
            to: DateTime::from_timestamp(value.to, 0)
                .ok_or(FromCampaignConfigError::ConvertTimestamp(value.to))?
                .naive_utc(),
            updated_at: None,
            collateral: value.collateral,
            multiplier: value.multiplier,
            interval_seconds: value.interval_seconds,
        })
    }
}

#[derive(Debug)]
pub struct DebtPosition {
    pub id: Bytes,
    pub owner: Address,
    pub debt: f64,
}

#[derive(Debug)]
pub enum DebtUpdatePayload {
    Change { owner: Address, delta: f64 },
    TroveTransfer { to: Address },
}

#[derive(Debug)]
pub struct DebtUpdate {
    pub position_id: Bytes,
    pub payload: DebtUpdatePayload,
}

#[derive(Debug)]
pub struct StabilityPoolUpdate {
    pub position_id: Bytes,
    pub owner: Address,
    pub delta: f64,
}

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub liquity_v2: String,
}

#[derive(Deserialize)]
pub struct CampaignConfig {
    pub id: i32,
    pub r#type: CampaignType,
    pub from: i64,
    pub to: i64,
    pub collateral: Address,
    pub multiplier: f64,
    pub interval_seconds: i32,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub update_schedule: String,
    pub reorg_offset: i32,
    pub subgraphs: SubgraphsConfig,
    pub campaigns: Vec<CampaignConfig>,
}
