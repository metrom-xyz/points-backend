use std::collections::HashMap;

use alloy::primitives::Address;
use commons::SupportedAmm;
use serde::Deserialize;

use super::campaign::CampaignTarget;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct SubgraphUrlsConfig {
    pub liquity_v2s: HashMap<String, String>,
    pub dexes: HashMap<String, HashMap<SupportedAmm, String>>,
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
    pub subgraph_urls: SubgraphUrlsConfig,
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
