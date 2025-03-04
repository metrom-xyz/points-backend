use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;

use super::campaign::CampaignTarget;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct LiquityV2SubgraphsConfig {
    pub liquity_v2: String,
}

#[derive(Deserialize)]
pub struct CampaignConfig {
    pub id: i32,
    pub from: i64,
    pub to: i64,
    pub target: CampaignTarget,
    pub interval_seconds: i32,
    pub multiplier: f64,
}

#[derive(Deserialize)]
pub struct BrandConfig {
    pub subgraphs: LiquityV2SubgraphsConfig,
    pub campaigns: Vec<CampaignConfig>,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub blocks_subgraph_url: String,
    pub dex_subgraph_urls: HashMap<String, String>,
    pub brands: HashMap<String, BrandConfig>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub update_schedule: String,
    pub reorg_offset: i32,
    pub chains: HashMap<i32, ChainConfig>,
}
