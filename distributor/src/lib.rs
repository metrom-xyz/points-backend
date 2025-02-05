mod constants;
mod db;
mod subgraphs;
mod tasks;
mod types;
mod utils;

use std::sync::Arc;

use futures::FutureExt;
use metrom_commons::cron_scheduler::CronScheduler;
use subgraphs::{amm::AmmSubgraphClient, liquity_v2::LiquityV2SubgraphClient};

use crate::{
    db::Db, subgraphs::blocks::BlocksSubgraphClient, tasks::UpdateCampaignsParams, types::Config,
};

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let mut storable_campaigns = vec![];
    for campaign in config.campaigns {
        storable_campaigns.push(
            campaign
                .try_into()
                .expect("Could not convert config campaign to storable campaign"),
        )
    }
    let stored = db
        .store_campaigns(storable_campaigns)
        .await
        .expect("Could not store campaigns to the database");

    tracing::info!("Stored {0} new campaigns", stored);

    let blocks_subgraph_client = BlocksSubgraphClient::new(config.subgraphs.blocks)
        .map(Arc::new)
        .expect("Could not build blocks subgraph client");

    let liquity_v2_subgraph_client = LiquityV2SubgraphClient::new(config.subgraphs.liquity_v2)
        .map(Arc::new)
        .expect("Could not build Liquity v2 subgraph client");

    let amm_subgraph_client = AmmSubgraphClient::new(config.subgraphs.amm)
        .map(Arc::new)
        .expect("Could not build AMM subgraph client");

    let res = CronScheduler::start(
        config.update_schedule,
        UpdateCampaignsParams {
            db: db.clone(),
            reorg_offset: config.reorg_offset,
            blocks_subgraph_client,
            liquity_v2_subgraph_client,
            amm_subgraph_client,
        },
        |_, params| {
            async move {
                if let Err(err) = tasks::update_campaigns(params).await {
                    tracing::error!(
                        "An error occurred while executing a campaigns update task: {err:?}"
                    )
                }
            }
            .boxed()
        },
    )
    .expect("Could not setup cron-scheduled campaigns update task")
    .await;

    tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
}
