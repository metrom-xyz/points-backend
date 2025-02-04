use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::{Address, Bytes};
use metrom_commons::types::LightBlock;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    db::{Db, ReadDbError, WriteDbError},
    subgraphs::{
        blocks::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError},
        liquity_v2::{LiquityV2SubgraphClient, LiquityV2SubgraphClientError},
    },
    types::{Campaign, CampaignType, DebtPosition, DebtUpdatePayload},
};

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub db: Arc<Db>,
    pub reorg_offset: i32,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
}

pub struct PositionWithAccounting<P> {
    pub inner: P,
    pub minimum_weight_in_period: f64,
    pub eligible: bool,
}

#[derive(Error, Debug)]
pub enum UpdateCampaignsError {
    #[error("Could not fetch latest block number with reorg offset, skipping update cycle")]
    LatestValidBlock(#[source] FetchLatestBlockError),
    #[error("Could not get processable campaigns from the database")]
    GetProcessable(#[source] ReadDbError),
}

#[tracing::instrument(skip_all)]
pub async fn update_campaigns(
    params: Arc<UpdateCampaignsParams>,
) -> Result<(), UpdateCampaignsError> {
    let latest_valid_block = params
        .blocks_subgraph_client
        .fetch_latest_block(params.reorg_offset)
        .await
        .map_err(UpdateCampaignsError::LatestValidBlock)?;

    let processable_campaigns = params
        .db
        .get_processable_campaigns(&latest_valid_block.timestamp)
        .await
        .map_err(UpdateCampaignsError::GetProcessable)?;

    if !processable_campaigns.is_empty() {
        tracing::info!(
            "{} campaign(s) are in an processable state",
            processable_campaigns.len()
        );
    } else {
        tracing::info!("No processable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for campaign in processable_campaigns.into_iter() {
        join_set.spawn(update_campaign(
            params.db.clone(),
            params.blocks_subgraph_client.clone(),
            params.liquity_v2_subgraph_client.clone(),
            latest_valid_block.timestamp.and_utc().timestamp(),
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

    Ok(())
}

#[derive(Error, Debug)]
pub enum UpdateCampaignError {
    #[error("Could not activate campaign with id {0}")]
    ActivateCampaign(FetchBlockAtError),
    #[error("Could not process debt campaign")]
    ProcessDebtCampaign(#[source] ProcessDebtCampaignError),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] WriteDbError),
}

async fn update_campaign(
    db: Arc<Db>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    to_timestamp: i64,
    mut campaign: Campaign,
) -> Result<(), UpdateCampaignError> {
    let activation_block = if let None = campaign.updated_at {
        Some(
            activate_campaign(blocks_subgraph_client.clone(), &mut campaign)
                .await
                .map_err(UpdateCampaignError::ActivateCampaign)?,
        )
    } else {
        None
    };

    let to_timestamp = to_timestamp.min(campaign.to.and_utc().timestamp());

    let last_updated_at_timestamp = campaign.updated_at.unwrap().and_utc().timestamp();
    let next_updated_at_timestamp =
        (last_updated_at_timestamp + campaign.interval_seconds as i64).min(to_timestamp);

    if next_updated_at_timestamp > to_timestamp {
        // not enough time has passed for a new interval window, store the
        // campaign in case it's been activated, and abort

        if activation_block.is_some() {
            db.save_processed_campaign(campaign, vec![], HashMap::new())
                .await
                .map_err(UpdateCampaignError::UpdateDatabase)?;
        }

        return Ok(());
    }

    let (updated_positions, distributions) = match campaign.r#type {
        CampaignType::Debt | CampaignType::StabilityPoolDeposit => {
            // both are debt-type campaigns
            process_debt_campaign(
                db.clone(),
                liquity_v2_subgraph_client.clone(),
                activation_block,
                last_updated_at_timestamp,
                next_updated_at_timestamp,
                &mut campaign,
            )
            .await
            .map_err(UpdateCampaignError::ProcessDebtCampaign)?
        }
    };

    db.save_processed_campaign(campaign, updated_positions, distributions)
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

#[derive(Error, Debug)]
pub enum ProcessDebtCampaignError {
    #[error("Could not fetch initial positions for campaign with id {0}")]
    FetchInitialPositions(LiquityV2SubgraphClientError),
    #[error("Could not fetch positions for campaign with id {0}")]
    GetPositions(ReadDbError),
    #[error("Could not fetch and process the campaign's debt updates")]
    FetchAndProcessDebtUpdates(#[source] FetchAndProcessDebtUpdates),
    #[error("Could not fetch and process the campaign's stability pool updates")]
    FetchAndProcessStabilityPoolUpdates(#[source] FetchAndProcessStabilityPoolUpdates),
}

async fn process_debt_campaign(
    db: Arc<Db>,
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    activation_block: Option<LightBlock>,
    from: i64,
    to: i64,
    campaign: &mut Campaign,
) -> Result<(Vec<DebtPosition>, HashMap<Address, f64>), ProcessDebtCampaignError> {
    let positions = if let Some(activation_block) = activation_block {
        if let CampaignType::Debt = campaign.r#type {
            liquity_v2_subgraph_client
                .fetch_debt_positions_at_block(activation_block.number, campaign.collateral)
                .await
                .map_err(ProcessDebtCampaignError::FetchInitialPositions)?
        } else {
            liquity_v2_subgraph_client
                .fetch_stability_pool_positions_at_block(
                    activation_block.number,
                    campaign.collateral,
                )
                .await
                .map_err(ProcessDebtCampaignError::FetchInitialPositions)?
        }
    } else {
        db.get_campaign_debt_positions(campaign.id)
            .await
            .map_err(ProcessDebtCampaignError::GetPositions)?
    };
    let mut positions: HashMap<Bytes, PositionWithAccounting<DebtPosition>> = positions
        .into_iter()
        .map(|p| {
            let debt = p.debt;

            (
                p.id.clone(),
                PositionWithAccounting {
                    inner: p,
                    minimum_weight_in_period: debt,
                    eligible: true,
                },
            )
        })
        .collect();

    if let CampaignType::Debt = campaign.r#type {
        fetch_and_process_debt_updates(
            liquity_v2_subgraph_client,
            from,
            to,
            campaign.collateral,
            &mut positions,
        )
        .await
        .map_err(ProcessDebtCampaignError::FetchAndProcessDebtUpdates)?;
    } else {
        fetch_and_process_stability_pool_updates(
            liquity_v2_subgraph_client,
            from,
            to,
            campaign.collateral,
            &mut positions,
        )
        .await
        .map_err(ProcessDebtCampaignError::FetchAndProcessStabilityPoolUpdates)?;
    }

    let mut updated_positions = vec![];
    let mut distributions = HashMap::new();

    for position in positions.into_values() {
        if position.eligible && !DEFAULT_BLACKLISTED_ADDRESSES.contains(&position.inner.owner) {
            let points = distributions.entry(position.inner.owner).or_default();
            *points += position.minimum_weight_in_period * campaign.multiplier;
        }

        updated_positions.push(position.inner);
    }

    Ok((updated_positions, distributions))
}

#[derive(Error, Debug)]
pub enum FetchAndProcessDebtUpdates {
    #[error("Could not fetch the on-chain debt updates in range")]
    FetchUpdatesInRange(#[source] LiquityV2SubgraphClientError),
    #[error("A debt update resulted in a negative debt")]
    NegativeDebtUpdate,
    #[error("A position was seemingly created with a negative debt")]
    NegativeDebtPosition,
}

async fn fetch_and_process_debt_updates(
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    from: i64,
    to: i64,
    collateral: Address,
    positions: &mut HashMap<Bytes, PositionWithAccounting<DebtPosition>>,
) -> Result<(), FetchAndProcessDebtUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_debt_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessDebtUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        match update.payload {
            DebtUpdatePayload::Change { owner, delta } => {
                match positions.entry(update.position_id.clone()) {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let new_debt = position.inner.debt + delta;
                        if new_debt < 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeDebtUpdate);
                        }

                        position.inner.debt = new_debt;

                        if new_debt < position.minimum_weight_in_period {
                            position.minimum_weight_in_period = new_debt;
                        }
                    }
                    Entry::Vacant(entry) => {
                        if delta <= 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeDebtPosition);
                        }

                        entry.insert(PositionWithAccounting {
                            inner: DebtPosition {
                                id: update.position_id,
                                owner,
                                debt: delta,
                            },
                            minimum_weight_in_period: delta,
                            eligible: false,
                        });
                    }
                };
            }
            DebtUpdatePayload::TroveTransfer { to } => {
                if let Entry::Occupied(entry) = positions.entry(update.position_id) {
                    let position = entry.into_mut();
                    position.inner.owner = to;
                    position.eligible = false;
                }
            }
        }
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum FetchAndProcessStabilityPoolUpdates {
    #[error("Could not fetch the on-chain debt updates in range")]
    FetchUpdatesInRange(#[source] LiquityV2SubgraphClientError),
    #[error("A debt update resulted in a negative debt")]
    NegativeStabilityPoolUpdate,
    #[error("A position was seemingly created with a negative debt")]
    NegativeStabilityPoolPosition,
}

async fn fetch_and_process_stability_pool_updates(
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    from: i64,
    to: i64,
    collateral: Address,
    positions: &mut HashMap<Bytes, PositionWithAccounting<DebtPosition>>,
) -> Result<(), FetchAndProcessStabilityPoolUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_stability_pool_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessStabilityPoolUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        match positions.entry(update.position_id.clone()) {
            Entry::Occupied(mut entry) => {
                let position = entry.get_mut();

                let new_deposited = position.inner.debt + update.delta;
                if new_deposited < 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolUpdate);
                }

                position.inner.debt = new_deposited;

                if new_deposited < position.minimum_weight_in_period {
                    position.minimum_weight_in_period = new_deposited;
                }
            }
            Entry::Vacant(entry) => {
                if update.delta <= 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolPosition);
                }

                entry.insert(PositionWithAccounting {
                    inner: DebtPosition {
                        id: update.position_id,
                        owner: update.owner,
                        debt: update.delta,
                    },
                    minimum_weight_in_period: update.delta,
                    eligible: false,
                });
            }
        };
    }

    Ok(())
}
