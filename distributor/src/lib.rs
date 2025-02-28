mod amms_registry;
mod constants;
mod db;
mod distributor;
mod subgraphs;
mod tasks;
mod types;
mod utils;

use std::{process, sync::Arc};

use amms_registry::AmmsRegistry;
use futures::{stream::FuturesUnordered, FutureExt, StreamExt};
use metrom_commons::cron_scheduler::CronScheduler;

use crate::{
    subgraphs::blocks::BlocksSubgraphClient, tasks::UpdateCampaignsParams, types::config::Config,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    db::Db,
    subgraphs::{amm::AmmSubgraphClient, liquity_v2::LiquityV2SubgraphClient},
};

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let mut tasks = FuturesUnordered::new();
    for (chain_id, chain_config) in config.chains {
        let blocks_subgraph_client = BlocksSubgraphClient::new(chain_config.blocks_subgraph_url)
            .map(Arc::new)
            .expect("Could not build blocks subgraph client");

        let mut amms_registry = AmmsRegistry::default();
        for (brand, url) in chain_config.dex_subgraph_urls.into_iter() {
            amms_registry.add(
                brand,
                AmmSubgraphClient::new(url).expect("Could not initialize AMM subgraph"),
            );
        }
        let amms_registry = Arc::new(amms_registry);

        for (brand, brand_config) in chain_config.brands {
            let liquity_v2_subgraph_client =
                LiquityV2SubgraphClient::new(brand_config.subgraphs.liquity_v2)
                    .map(Arc::new)
                    .expect("Could not build Liquity v2 subgraph client");

            let stored = db
                .store_campaigns(chain_id, brand.clone(), brand_config.campaigns)
                .await
                .expect("Could not store campaigns to the database");
            tracing::info!("Stored {stored} new campaigns for chain {chain_id} and brand {brand}");

            tasks.push(
                CronScheduler::start(
                    config.update_schedule.clone(),
                    UpdateCampaignsParams {
                        db: db.clone(),
                        chain_id,
                        reorg_offset: config.reorg_offset,
                        brand,
                        blocks_subgraph_client: blocks_subgraph_client.clone(),
                        liquity_v2_subgraph_client,
                        amms_registry: amms_registry.clone()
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
                .expect("Could not setup cron-scheduled campaigns update task")
            )
        }
    }

    if let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
        process::exit(1);
    }
}
