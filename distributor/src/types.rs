use alloy::primitives::{Address, Bytes, I256, U256};
use chrono::{DateTime, NaiveDateTime};
use serde::Deserialize;
use thiserror::Error;

use crate::utils::{humanize_u256, sqrt_price_at_tick, HumanizeAmountError};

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
    pub id: i32,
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

impl TryFrom<CampaignConfig> for Campaign {
    type Error = FromCampaignConfigError;

    fn try_from(value: CampaignConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            from: DateTime::from_timestamp(value.from, 0)
                .ok_or(FromCampaignConfigError::ConvertTimestamp(value.from))?
                .naive_utc(),
            to: DateTime::from_timestamp(value.to, 0)
                .ok_or(FromCampaignConfigError::ConvertTimestamp(value.to))?
                .naive_utc(),
            updated_at: None,
            multiplier: value.multiplier,
            interval_seconds: value.interval_seconds,
            target: value.target,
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

#[derive(Debug)]
pub struct AmmPool {
    pub token0_decimals: i32,
    pub token1_decimals: i32,
    pub tick: i32,
}

#[derive(Debug)]
pub struct AmmPoolPosition {
    pub id: Bytes,
    pub owner: Address,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: U256,
}

impl AmmPoolPosition {
    pub fn weight(&self, amm_pool: &AmmPool) -> Result<f64, HumanizeAmountError> {
        let lower_sqrt_price = sqrt_price_at_tick(self.lower_tick);
        let upper_sqrt_price = sqrt_price_at_tick(self.upper_tick);

        let (token0_tvl, token1_tvl) = if amm_pool.tick < self.lower_tick {
            // Position is below the current price → holds only token0
            let numerator = self.liquidity * (upper_sqrt_price - lower_sqrt_price);
            let denominator = lower_sqrt_price * upper_sqrt_price;

            (
                humanize_u256(numerator / denominator, amm_pool.token0_decimals as u8)?,
                0.0,
            )
        } else if amm_pool.tick >= self.upper_tick {
            // Position is above the current price → holds only token1

            (
                0.0,
                humanize_u256(
                    self.liquidity * (upper_sqrt_price - lower_sqrt_price),
                    amm_pool.token1_decimals as u8,
                )?,
            )
        } else {
            // Position spans the current tick → holds both token0 and token1
            let current_pool_sqrt_price = sqrt_price_at_tick(amm_pool.tick);

            let token0_numerator = self.liquidity * (upper_sqrt_price - current_pool_sqrt_price);
            let token0_denominator = current_pool_sqrt_price * upper_sqrt_price;

            (
                humanize_u256(
                    token0_numerator / token0_denominator,
                    amm_pool.token0_decimals as u8,
                )?,
                humanize_u256(
                    self.liquidity * (current_pool_sqrt_price - lower_sqrt_price),
                    amm_pool.token1_decimals as u8,
                )?,
            )
        };

        Ok(token0_tvl + token1_tvl)
    }
}

#[derive(Debug)]
pub enum AmmPoolUpdate {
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
pub enum Position {
    Debt(DebtPosition),
    AmmPool(AmmPoolPosition),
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
    pub amm: String,
}

#[derive(Deserialize)]
pub struct CampaignConfig {
    pub id: i32,
    pub from: i64,
    pub to: i64,
    pub multiplier: f64,
    pub interval_seconds: i32,
    #[serde(flatten)]
    pub target: CampaignTarget,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub update_schedule: String,
    pub reorg_offset: i32,
    pub subgraphs: SubgraphsConfig,
    pub campaigns: Vec<CampaignConfig>,
}
