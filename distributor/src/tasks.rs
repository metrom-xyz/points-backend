mod process;

use std::{collections::HashMap, sync::Arc};

use chrono::NaiveDateTime;
use metrom_commons::types::LightBlock;
use process::{
    amm_pool_liquidity::{
        process_amm_pool_liquidity_campaign, ProcessAmmPoolLiquidityCampaignError,
    },
    amm_pool_net_swap_volume::{
        process_amm_pool_net_swap_volume_campaign, ProcessAmmPoolNetSwapVolumeCampaignError,
    },
    base::{process_base_campaign, ProcessBaseCampaignError},
};
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    amms_registry::AmmsRegistry,
    db::{GetProcessableCampaignError, WriteDbError},
    subgraphs::blocks::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError},
    types::campaign::{Campaign, CampaignTarget},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{db::Db, subgraphs::liquity_v2::LiquityV2SubgraphClient};

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub db: Arc<Db>,
    pub chain_id: i32,
    pub reorg_offset: i32,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub liquity_v2s_registry: Arc<HashMap<String, LiquityV2SubgraphClient>>,
    pub amms_registry: Arc<AmmsRegistry>,
}

#[derive(Error, Debug)]
pub enum UpdateCampaignsError {
    #[error("Could not fetch latest block number with reorg offset, skipping update cycle")]
    LatestValidBlock(#[source] FetchLatestBlockError),
    #[error("Could not get processable campaigns from the database")]
    GetProcessable(#[source] GetProcessableCampaignError),
}

#[tracing::instrument(skip_all)]
pub async fn update_campaigns_in_chain_for_brand(
    params: Arc<UpdateCampaignsParams>,
) -> Result<(), UpdateCampaignsError> {
    let latest_valid_block = params
        .blocks_subgraph_client
        .fetch_latest_block(params.reorg_offset)
        .await
        .map_err(UpdateCampaignsError::LatestValidBlock)?;

    let processable_campaigns = params
        .db
        .get_processable_campaigns(params.chain_id, &latest_valid_block.timestamp)
        .await
        .map_err(UpdateCampaignsError::GetProcessable)?;

    let processable_campaigns_amount = processable_campaigns.len();
    if processable_campaigns_amount > 0 {
        tracing::info!("{processable_campaigns_amount} campaign(s) are in a processable state");
    } else {
        tracing::info!("No processable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for campaign in processable_campaigns.into_iter() {
        join_set.spawn(update_campaign(
            params.db.clone(),
            params.blocks_subgraph_client.clone(),
            params.liquity_v2s_registry.clone(),
            params.amms_registry.clone(),
            latest_valid_block.timestamp,
            campaign,
        ));
    }

    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!("An error occurred while joining a campaign update task: {err:?}");
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!("An error occurred in a campaign update task: {err:?}");
                }
            }
        };
    }

    tracing::info!("{processable_campaigns_amount} campaign(s) have been processed",);

    Ok(())
}

#[derive(Error, Debug)]
pub enum UpdateCampaignError {
    #[error("Could not activate campaign with id {0}")]
    ActivateCampaign(FetchBlockAtError),
    #[error("Could not process base campaign")]
    ProcessBaseCampaign(#[source] ProcessBaseCampaignError),
    #[error("Could not process AMM pool liquidity campaign")]
    ProcessAmmPoolLiquidityCampaign(#[source] ProcessAmmPoolLiquidityCampaignError),
    #[error("Could not process AMM pool liquidity campaign")]
    ProcessAmmPoolNetSwapVolumeCampaign(#[source] ProcessAmmPoolNetSwapVolumeCampaignError),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] WriteDbError),
}

async fn update_campaign(
    db: Arc<Db>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    liquity_v2s_registry: Arc<HashMap<String, LiquityV2SubgraphClient>>,
    amms_registry: Arc<AmmsRegistry>,
    to: NaiveDateTime,
    mut campaign: Campaign,
) -> Result<(), UpdateCampaignError> {
    let activation_block = if campaign.updated_at.is_none() {
        Some(
            activate_campaign(blocks_subgraph_client.clone(), &mut campaign)
                .await
                .map_err(UpdateCampaignError::ActivateCampaign)?,
        )
    } else {
        None
    };

    let from = campaign.updated_at.unwrap();
    let to = to.min(campaign.to);

    let processed_campaign = match campaign.target {
        CampaignTarget::Debt(ref target) | CampaignTarget::StabilityPool(ref target) => {
            process_base_campaign(
                db.clone(),
                liquity_v2s_registry.clone(),
                &campaign,
                activation_block,
                from,
                to,
                target,
            )
            .await
            .map_err(UpdateCampaignError::ProcessBaseCampaign)?
        }
        CampaignTarget::AmmPoolLiquidity(ref target) => process_amm_pool_liquidity_campaign(
            db.clone(),
            amms_registry.clone(),
            &campaign,
            activation_block,
            from,
            to,
            target.amm,
            &target.dex,
            target.pool_id,
        )
        .await
        .map_err(UpdateCampaignError::ProcessAmmPoolLiquidityCampaign)?,
        CampaignTarget::AmmPoolNetSwapVolume(ref target) => {
            process_amm_pool_net_swap_volume_campaign(
                db.clone(),
                amms_registry.clone(),
                &campaign,
                from,
                to,
                target.amm,
                &target.dex,
                target.pool_id,
                target.token_address,
            )
            .await
            .map_err(UpdateCampaignError::ProcessAmmPoolNetSwapVolumeCampaign)?
        }
    };

    campaign.updated_at = Some(to);

    db.save_processed_campaign(campaign, processed_campaign)
        .await
        .map_err(UpdateCampaignError::UpdateDatabase)
}

async fn activate_campaign(
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    campaign: &mut Campaign,
) -> Result<LightBlock, FetchBlockAtError> {
    let activation_block = blocks_subgraph_client.fetch_block_at(campaign.from).await?;
    campaign.updated_at = Some(campaign.from);
    Ok(activation_block)
}
