use std::time::Duration;

use alloy::primitives::Address;
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::subgraph::SubgraphClientError,
    subgraphs::liquity_v2::LiquityV2SubgraphClient as CommonsLiquityV2SubgraphClient,
    types::{
        positions::LiquityV2DebtPosition,
        updates::{LiquityV2MintedDebtUpdateEvent, LiquityV2StabilityPoolUpdateEvent, Update},
    },
};

pub struct LiquityV2SubgraphClient(CommonsLiquityV2SubgraphClient);

impl LiquityV2SubgraphClient {
    pub fn new(
        brand: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self(CommonsLiquityV2SubgraphClient::new(
            brand, url, timeout, max_rps, page_size,
        )?))
    }

    pub async fn fetch_minted_debt_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<Vec<LiquityV2DebtPosition>> {
        self.0
            .fetch_minted_debt_positions_at_block(block_number, collateral)
            .await
    }

    pub async fn fetch_minted_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2MintedDebtUpdateEvent>>> {
        self.0
            .fetch_minted_debt_updates_in_range(from, to, collateral)
            .await
    }

    pub async fn fetch_stability_pool_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<Vec<LiquityV2DebtPosition>> {
        self.0
            .fetch_stability_pool_positions_at_block(block_number, collateral)
            .await
    }

    pub async fn fetch_stability_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2StabilityPoolUpdateEvent>>> {
        self.0
            .fetch_stability_pool_updates_in_range(from, to, collateral)
            .await
    }
}

#[cfg(test)]
mockall::mock! {
    pub LiquityV2SubgraphClient {
        pub fn new(
            brand: String,
            url: String,
            timeout: Duration,
            max_rps: u32,
            page_size: usize,
        ) -> Result<Self, SubgraphClientError>;

        pub async fn fetch_minted_debt_positions_at_block(
            &self,
            block_number: i64,
            collateral: Address,
        ) -> anyhow::Result<Vec<LiquityV2DebtPosition>>;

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
        ) -> anyhow::Result<Vec<LiquityV2DebtPosition>>;

        pub async fn fetch_stability_pool_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<LiquityV2StabilityPoolUpdateEvent>>>;
    }
}
