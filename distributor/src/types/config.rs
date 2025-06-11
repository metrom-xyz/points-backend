use std::collections::HashMap;

use alloy::primitives::Address;
use commons::SupportedAmm;
use metrom_commons::types::amm_pool_id::AmmPoolId;
use serde::Deserialize;

use super::campaign::CampaignTarget;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct LiquidityLandConfig {
    pub endpoint: String,
    pub multiplier: f64,
}

#[derive(Deserialize)]
pub struct LiquityV2ProtocolConfig {
    pub subgraph_url: String,
    pub liquidity_land: Option<LiquidityLandConfig>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]

pub enum DexProtocolType {
    Liquidity,
    Swaps { pool_id: AmmPoolId },
}

#[derive(Deserialize)]
pub struct DexProtocolConfig {
    pub subgraph_url: String,
    #[serde(flatten)]
    pub r#type: DexProtocolType,
}

#[derive(Deserialize)]
pub struct ProtocolsConfig {
    pub liquity_v2s: HashMap<String, LiquityV2ProtocolConfig>,
    pub dexes: HashMap<String, HashMap<SupportedAmm, DexProtocolConfig>>,
}

#[derive(Deserialize)]
pub struct CampaignConfig {
    pub id: i32,
    pub brand: String,
    pub from: i64,
    pub to: i64,
    pub target: CampaignTarget,
    pub interval_seconds: i32,
    pub multiplier: f64,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub protocols: ProtocolsConfig,
    pub defillama_ids: HashMap<String, Address>,
    pub campaigns: Vec<CampaignConfig>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub update_schedule: String,
    pub resolver_url: String,
    pub chains: HashMap<i32, ChainConfig>,
}
