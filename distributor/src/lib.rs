mod constants;
mod db;
mod distributor;
mod subgraphs;
mod tasks;
mod types;
mod utils;

use std::{process, sync::Arc};

use futures::{stream::FuturesUnordered, FutureExt, StreamExt};
use metrom_commons::cron_scheduler::CronScheduler;
use subgraphs::{amm::AmmSubgraphClient, liquity_v2::LiquityV2SubgraphClient};

use crate::{
    db::Db, subgraphs::blocks::BlocksSubgraphClient, tasks::UpdateCampaignsParams,
    types::config::Config,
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

        for (brand, brand_config) in chain_config.brands {
            let liquity_v2_subgraph_client =
                LiquityV2SubgraphClient::new(brand_config.subgraphs.liquity_v2)
                    .map(Arc::new)
                    .expect("Could not build Liquity v2 subgraph client");

            let amm_subgraph_client = AmmSubgraphClient::new(brand_config.subgraphs.amm)
                .map(Arc::new)
                .expect("Could not build AMM subgraph client");

            let mut storable_campaigns = vec![];
            for campaign in brand_config.campaigns {
                storable_campaigns.push(
                    (chain_id, brand.clone(), campaign)
                        .try_into()
                        .expect("Could not convert config campaign to storable campaign"),
                )
            }
            let stored = db
                .store_campaigns(storable_campaigns)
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
                        amm_subgraph_client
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
