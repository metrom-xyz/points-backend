use alloy::primitives::Bytes;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{amms::AmmSubgraphClient, SerdeAddress, SerdeBytes, SerdeU256},
    utils::{humanize_u256, u256_to_naive_date_time},
};

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraphs::{curve_swaps_subgraph_schema as schema, SortableUpdate},
    types::updates::AmmPoolSwap,
};

use super::SwapsAmmSubgraphClient;

// swaps in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-swaps-subgraph", graphql_type = "Token")]
struct WrappedTokenData {
    id: SerdeAddress,
    decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-swaps-subgraph", graphql_type = "Swap")]
struct Swap {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    token_in: WrappedTokenData,
    amount_in: SerdeU256,
    token_out: WrappedTokenData,
    amount_out: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolSwapsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-swaps-subgraph",
    graphql_type = "Query",
    variables = "PoolSwapsInRangeVariables"
)]
struct PoolSwapsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, timestamp_gt: $from, timestamp_lte: $to }
    )]
    swaps: Vec<Swap>,
}

pub struct CurveSwapsSubgraphClient {
    client: SubgraphClient,
}

impl CurveSwapsSubgraphClient {
    pub fn new(url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }
}

impl AmmSubgraphClient for CurveSwapsSubgraphClient {
    fn dex(&self) -> String {
        "Curve".into()
    }

    fn client(&self) -> &SubgraphClient {
        &self.client
    }
}

#[async_trait::async_trait]
impl SwapsAmmSubgraphClient for CurveSwapsSubgraphClient {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<AmmPoolSwap>> {
        if to <= from {
            anyhow::bail!("Invalid range {to} <= {from}");
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 3;

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(from.try_into()?));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(to.try_into()?));

        let mut last_id = Bytes::new();

        let mut swaps = vec![];
        loop {
            let subgraph_swaps = self
                .client
                .query(PoolSwapsInRangeQuery::build(PoolSwapsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    last_id: Some(last_id.clone().into()),
                }))
                .await?
                .swaps;

            last_id = if subgraph_swaps.len() < SUBGRAPH_PAGE_SIZE {
                Bytes::new()
            } else {
                subgraph_swaps.last().unwrap().id.0.clone()
            };

            for subgraph_swap in subgraph_swaps.into_iter() {
                swaps.push(SortableUpdate {
                    update_id: subgraph_swap.id.0,
                    update: AmmPoolSwap {
                        timestamp: u256_to_naive_date_time(subgraph_swap.timestamp.0)?,
                        from: subgraph_swap.from.0,
                        token_in: subgraph_swap.token_in.id.0,
                        amount_in: humanize_u256(
                            subgraph_swap.amount_in.0,
                            subgraph_swap.token_in.decimals as u8,
                        )?,
                        token_out: subgraph_swap.token_out.id.0,
                        amount_out: humanize_u256(
                            subgraph_swap.amount_out.0,
                            subgraph_swap.token_out.decimals as u8,
                        )?,
                    },
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        swaps.sort_by_key(|update| update.update_id.clone());

        Ok(swaps.into_iter().map(|update| update.update).collect())
    }
}

#[cfg(test)]
mockall::mock! {
    pub CurveSwapSubgraphClient {}

    impl AmmSubgraphClient for CurveSwapSubgraphClient {
        fn dex(&self) -> String;

        fn client(&self) -> &SubgraphClient;
    }

    #[async_trait::async_trait]
    impl SwapsAmmSubgraphClient for CurveSwapSubgraphClient {
        async fn fetch_swaps_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime
        ) -> anyhow::Result<Vec<AmmPoolSwap>>;
    }
}
