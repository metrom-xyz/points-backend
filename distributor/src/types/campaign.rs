use alloy::primitives::Address;
use chrono::{DateTime, NaiveDateTime};
use serde::Deserialize;
use thiserror::Error;

use super::config::CampaignConfig;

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
    pub brand: String,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub multiplier: f64,
    pub interval_seconds: i32,
    pub target: CampaignTarget,
}

#[derive(Error, Debug)]
pub enum FromCampaignConfigError {
    #[error("Cannot convert UNIX timestamp {0} to naive date tune")]
    ConvertTimestamp(i64),
}

impl TryFrom<(i32, String, CampaignConfig)> for Campaign {
    type Error = FromCampaignConfigError;

    fn try_from(
        (chain_id, brand, campaign_config): (i32, String, CampaignConfig),
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            chain_id,
            id: campaign_config.id,
            brand,
            from: DateTime::from_timestamp(campaign_config.from, 0)
                .ok_or(FromCampaignConfigError::ConvertTimestamp(
                    campaign_config.from,
                ))?
                .naive_utc(),
            to: DateTime::from_timestamp(campaign_config.to, 0)
                .ok_or(FromCampaignConfigError::ConvertTimestamp(
                    campaign_config.to,
                ))?
                .naive_utc(),
            updated_at: None,
            multiplier: campaign_config.multiplier,
            interval_seconds: campaign_config.interval_seconds,
            target: campaign_config.target,
        })
    }
}
