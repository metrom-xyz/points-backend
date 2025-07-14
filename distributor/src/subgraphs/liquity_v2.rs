use std::time::Duration;

use alloy::primitives::Address;
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::subgraph::SubgraphClientError,
    subgraphs::liquity_v2::LiquityV2SubgraphClient as CommonsLiquityV2SubgraphClient,
    types::{
        positions::BaseWeightedPositions,
        updates::{LiquityV2MintedDebtUpdateEvent, LiquityV2StabilityPoolUpdateEvent, Update},
    },
};
use tracing::Instrument;

use crate::types::config::LiquidityLandConfig;

pub struct LiquityV2SubgraphClient {
    inner: CommonsLiquityV2SubgraphClient,
    liquidity_land_config: Option<LiquidityLandConfig>,
}

impl LiquityV2SubgraphClient {
    pub fn new(
        brand: String,
        url: String,
        liquidity_land_config: Option<LiquidityLandConfig>,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            inner: CommonsLiquityV2SubgraphClient::new(brand, url, timeout, max_rps, page_size)?,
            liquidity_land_config,
        })
    }

    pub fn liquidity_land_config(&self) -> Option<LiquidityLandConfig> {
        self.liquidity_land_config.clone()
    }

    pub async fn fetch_minted_debt_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        self.inner
            .fetch_minted_debt_positions_at_block(block_number, collateral)
            .in_current_span()
            .await
    }

    pub async fn fetch_minted_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2MintedDebtUpdateEvent>>> {
        self.inner
            .fetch_minted_debt_updates_in_range(from, to, collateral)
            .in_current_span()
            .await
    }

    pub async fn fetch_stability_pool_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        self.inner
            .fetch_stability_pool_positions_at_block(block_number, collateral)
            .in_current_span()
            .await
    }

    pub async fn fetch_stability_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2StabilityPoolUpdateEvent>>> {
        self.inner
            .fetch_stability_pool_updates_in_range(from, to, collateral)
            .in_current_span()
            .await
    }
}

#[cfg(test)]
mockall::mock! {
    pub LiquityV2SubgraphClient {
        pub fn new(
            brand: String,
            url: String,
            liquidity_land_config: Option<LiquidityLandConfig>,
            timeout: Duration,
            max_rps: u32,
            page_size: usize,
        ) -> Result<Self, SubgraphClientError>;

        pub fn liquidity_land_config(&self) -> Option<LiquidityLandConfig>;

        pub async fn fetch_minted_debt_positions_at_block(
            &self,
            block_number: i64,
            collateral: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;

        pub async fn fetch_minted_debt_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<LiquityV2MintedDebtUpdateEvent>>>;

        pub async fn fetch_stability_pool_positions_at_block(
            &self,
            block_number: i64,
            collateral: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;

        pub async fn fetch_stability_pool_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<LiquityV2StabilityPoolUpdateEvent>>>;
    }
}
