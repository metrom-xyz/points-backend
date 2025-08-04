use alloy::hex::ToHexExt;
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        SerdeAddress, SerdeU256,
        amms::{
            AmmSubgraphClient, FullRangeLiquidityProcessingAmmSubgraphClient,
            curve::CurveSubgraphClient as CommonsCurveSubgraphClient,
        },
        curve_amm_subgraph_schema as schema,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::BaseWeightedPositions,
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::humanize_u256,
};
use tracing::Instrument;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    types::positions::{FullRangeLiquidityAmmPool, TokenAddressWithTvl},
};

use super::FullRangeLiquidityAmmSubgraphClientExt;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tokens: Vec<Token>,
    tvls: Vec<SerdeU256>,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuerry {
    #[arguments(id: $pool)]
    pool: Option<PoolInformation>,
}

pub struct CurveSubgraphClient(CommonsCurveSubgraphClient);

impl CurveSubgraphClient {
    pub fn new(url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self(CommonsCurveSubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
            SUBGRAPH_PAGE_SIZE,
        )?))
    }
}

impl AmmSubgraphClient for CurveSubgraphClient {
    fn dex(&self) -> String {
        "Curve".into()
    }

    fn client(&self) -> &SubgraphClient {
        self.0.client()
    }
}


#[cfg(test)]
mockall::mock! {
    pub CurveSubgraphClient {}

    impl AmmSubgraphClient for CurveSubgraphClient {
        fn dex(&self) -> String;

        fn client(&self) -> &SubgraphClient;
    }

    #[async_trait::async_trait]
    impl FullRangeLiquidityProcessingAmmSubgraphClient for CurveSubgraphClient {
        async fn fetch_initial_campaign_positions(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_pool_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl FullRangeLiquidityAmmSubgraphClientExt for CurveSubgraphClient {
        async fn fetch_amm_pool_at_block(
            &self,
            pool_id: AmmPoolId,
            block_number: i64,
        ) -> anyhow::Result<FullRangeLiquidityAmmPool>;
    }
}
