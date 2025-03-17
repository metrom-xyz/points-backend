mod amms_registry;
mod constants;
mod db;
mod distributor;
mod subgraphs;
mod tasks;
mod types;
mod utils;

use std::{collections::HashMap, process, sync::Arc};

use amms_registry::AmmsRegistry;
use futures::{stream::FuturesUnordered, FutureExt, StreamExt};
use metrom_commons::{cron_scheduler::CronScheduler, types::amm::Amm};
use subgraphs::amms::{croc::CrocSubgraphClient, curve::CurveSubgraphClient};

use crate::{
    subgraphs::blocks::BlocksSubgraphClient, tasks::UpdateCampaignsParams, types::config::Config,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{db::Db, subgraphs::liquity_v2::LiquityV2SubgraphClient};

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let mut tasks = FuturesUnordered::new();
    for (chain_id, chain_config) in config.chains {
        let blocks_subgraph_client = BlocksSubgraphClient::new(chain_config.subgraph_urls.blocks)
            .map(Arc::new)
            .expect("Could not build blocks subgraph client");

        let mut liquity_v2s_registry = HashMap::new();
        for (brand, url) in chain_config.subgraph_urls.liquity_v2s {
            liquity_v2s_registry.insert(
                brand,
                LiquityV2SubgraphClient::new(url)
                    .expect("Could not build Liquity v2 subgraph client"),
            );
        }
        let liquity_v2s_registry = Arc::new(liquity_v2s_registry);

        let mut amms_registry = AmmsRegistry::default();
        for (brand, by_amm) in chain_config.subgraph_urls.dexes.into_iter() {
            for (amm, url) in by_amm {
                match amm {
                    Amm::Croc => {
                        amms_registry.add_concentrated(
                            brand.clone(),
                            amm,
                            Box::new(
                                CrocSubgraphClient::new(url)
                                    .expect("Could not build Croc subgraph client for dex"),
                            ),
                        );
                    }
                    Amm::Curve => {
                        amms_registry.add_full_range(
                            brand.clone(),
                            amm,
                            Box::new(
                                CurveSubgraphClient::new(url.clone())
                                    .expect("Could not build Curve subgraph client for dex"),
                            ),
                        );
                        amms_registry.add_swaps(
                            brand.clone(),
                            amm,
                            Box::new(
                                CurveSubgraphClient::new(url)
                                    .expect("Could not build Curve subgraph client for dex"),
                            ),
                        );
                    }
                    Amm::ConcentratedLiquidityV3 | Amm::StableSwap => panic!("Unsupported AMM"),
                };
            }
        }
        let amms_registry = Arc::new(amms_registry);

        let stored = db
            .store_campaigns(chain_id, chain_config.campaigns)
            .await
            .expect("Could not store campaigns to the database");
        tracing::info!("Stored {stored} new campaigns for chain {chain_id}");

        tasks.push(
            CronScheduler::start(
                config.update_schedule.clone(),
                UpdateCampaignsParams {
                    db: db.clone(),
                    chain_id,
                    reorg_offset: config.reorg_offset,
                    blocks_subgraph_client: blocks_subgraph_client.clone(),
                    liquity_v2s_registry,
                    amms_registry: amms_registry.clone(),
                },
                |_, params| {
                    async move {
                        if let Err(err) = tasks::update_campaigns_in_chain_for_brand(params).await {
                            tracing::error!(
                                "An error occurred while executing a campaigns update task: {err:?}"
                            )
                        }
                    }
                    .boxed()
                },
            )
            .expect("Could not setup cron-scheduled campaigns update task"),
        )
    }

    if let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
        process::exit(1);
    }
}
