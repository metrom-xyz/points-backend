use chrono::NaiveDateTime;
use metrom_commons::{
    clients::subgraph::SubgraphClientError,
    subgraphs::gmx_v1::GmxV1SubgraphClient as CommonsGmxV1SubgraphClient,
    types::{
        positions::BaseWeightedPositions,
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
};
use tracing::Instrument;

use crate::constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

pub struct GmxV1SubgraphClient {
    inner: CommonsGmxV1SubgraphClient,
}

impl GmxV1SubgraphClient {
    pub fn new(brand: String, url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            inner: CommonsGmxV1SubgraphClient::new(
                brand,
                url,
                SUBGRAPH_TIMEOUT,
                SUBGRAPH_MAX_RPS,
                SUBGRAPH_PAGE_SIZE,
            )?,
        })
    }

    pub async fn fetch_positions_at_block(
        &self,
        block_number: i64,
    ) -> anyhow::Result<BaseWeightedPositions> {
        self.inner
            .fetch_positions_at_block(block_number)
            .in_current_span()
            .await
    }

    pub async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        self.inner
            .fetch_updates_in_range(from, to)
            .in_current_span()
            .await
    }
}

#[cfg(test)]
mockall::mock! {
    pub GmxV1SubgraphClient {
        pub fn new(
            brand: String,
            url: String,
        ) -> Result<Self, SubgraphClientError>;

        pub async fn fetch_positions_at_block(
            &self,
            block_number: i64,
        ) -> anyhow::Result<BaseWeightedPositions>;

        pub async fn fetch_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>>;
    }
}
