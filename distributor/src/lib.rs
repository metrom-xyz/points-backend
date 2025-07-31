mod constants;
mod db;
mod distributor;
mod protocols_subgraph_registry;
mod subgraphs;
mod tasks;
mod types;
mod utils;

use std::{process, sync::Arc};

use constants::RESOLVER_TIMEOUT;
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use metrom_commons::{
    clients::defillama::{DEFILLAMA_COINS_API_URL, DefiLlamaClient},
    cron_scheduler::CronScheduler,
};
use metrom_resolver_client::ResolverClient;
use protocols_subgraph_registry::ProtocolsSubgraphRegistry;
use tracing::{Instrument, error_span};

use crate::{
    tasks::UpdateCampaignsParams,
    types::config::{Config, DexProtocolType},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let resolver_client = ResolverClient::new(config.resolver_url, RESOLVER_TIMEOUT)
        .map(Arc::new)
        .unwrap_or_else(|err| panic!("Could not instantiate resolver client: {err:?}"));

    let defillama_client = DefiLlamaClient::new(DEFILLAMA_COINS_API_URL.into())
        .map(Arc::new)
        .unwrap_or_else(|err| panic!("Could not instantiate DefiLlama client: {err:?}"));

    let mut tasks = FuturesUnordered::new();
    for (chain_id, chain_config) in config.chains {
        let mut protocols_subgraph_registry = ProtocolsSubgraphRegistry::default();

        for (brand, config) in chain_config.protocols.liquity_v2s {
            protocols_subgraph_registry
                .add_liquity_v2(
                    brand.clone(),
                    config.subgraph_url,
                    config.liquidity_land,
                )
                .unwrap_or_else(|err| {
                    panic!(
                        "Could not add Liquity v2 protocol {brand} to protocols subgraph registry: {err:?}"
                    )
                });
        }

        for (brand, by_amm) in chain_config.protocols.dexes.into_iter() {
            for (amm, config) in by_amm {
                match config.r#type {
                    DexProtocolType::Liquidity => {
                        protocols_subgraph_registry
                            .add_amm_liquidity(brand.clone(), amm, config.subgraph_url)
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not add AMM protocol {brand} with AMM {amm} to AMM liquidity subgraph registry: {err:?}"
                                )
                            });
                    }
                    DexProtocolType::Swaps { token_address } => {
                        protocols_subgraph_registry
                            .add_amm_swap(chain_id, amm, config.subgraph_url, token_address)
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not add AMM protocol {brand} with AMM {amm} to AMM swaps subgraph registry: {err:?}"
                                )
                            });
                    }
                }
            }
        }

        for (brand, subgraph_url) in chain_config.protocols.gmx_v1s.into_iter() {
            protocols_subgraph_registry
                .add_gmx_v1(brand.clone(), subgraph_url)
                .unwrap_or_else(|err| {
                    panic!(
                        "Could not add GMX v1 protocol {brand} with to subgraph registry: {err:?}"
                    )
                });
        }

        let stored = db
            .store_campaigns(chain_config.r#type, chain_id, chain_config.campaigns)
            .await
            .expect("Could not store campaigns to the database");
        tracing::info!("Stored {stored} new campaigns for chain {chain_id}");

        tasks.push(
            CronScheduler::start(
                config.update_schedule.clone(),
                UpdateCampaignsParams {
                    db: db.clone(),
                    chain_type: chain_config.r#type,
                    chain_id,
                    defillama_ids: chain_config.defillama_ids,
                    defillama_client: defillama_client.clone(),
                    resolver: resolver_client.clone(),
                    protocols_subgraph_registry: Arc::new(protocols_subgraph_registry),
                },
                |_, params| {
                    async move {
                        if let Err(err) = tasks::update_campaigns_in_chain_for_brand(params)
                            .in_current_span()
                            .await
                        {
                            tracing::error!(
                                "An error occurred while executing a campaigns update task: {err:?}"
                            )
                        }
                    }
                    .in_current_span()
                    .boxed()
                },
            )
            .expect("Could not setup cron-scheduled campaigns update task")
            .instrument(error_span!("update-campaigns", chain = chain_id)),
        )
    }

    if let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
        process::exit(1);
    }
}
