use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::{Address, BigIntConversionError, I256, U256};
use chrono::{NaiveDateTime, Utc};
use metrom_commons::types::LightBlock;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    amms_registry::{AmmsRegistry, AmmsRegistryError},
    db::{Db, GetProcessableCampaignError, ReadDbError, WriteDbError},
    distributor::{AmmPoolPositionsDistributor, BasePositionsDistributor, Distributor},
    subgraphs::{
        amm::{FetchAmmPoolPositionsAtBlockError, FetchAmmPoolUpdatesInRangeError},
        blocks::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError},
        liquity_v2::{LiquityV2SubgraphClient, LiquityV2SubgraphClientError},
    },
    types::{
        campaign::{Campaign, CampaignTarget},
        positions::{AmmPool, AmmPoolPosition, BasePosition},
        updates::{AmmPoolUpdatePayload, DebtUpdatePayload},
    },
    utils::{amm_pool_position_weight, HumanizeAmountError},
};

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub db: Arc<Db>,
    pub chain_id: i32,
    pub reorg_offset: i32,
    pub brand: String,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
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
        .get_processable_campaigns(
            params.chain_id,
            params.brand.clone(),
            &latest_valid_block.timestamp,
        )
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
            params.liquity_v2_subgraph_client.clone(),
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
    #[error("Could not process debt campaign")]
    ProcessDebtCampaign(#[source] ProcessDebtCampaignError),
    #[error("Could not process AMM pool liquidity campaign")]
    ProcessAmmPoolLiquidityCampaign(#[source] ProcessAmmPoolLiquidityCampaignError),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] WriteDbError),
}

async fn update_campaign(
    db: Arc<Db>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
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

    let (amm_pool, updated_debt_positions, updated_amm_pool_positions, distributions) =
        match campaign.target {
            CampaignTarget::Debt(ref target) => process_debt_campaign(
                db.clone(),
                liquity_v2_subgraph_client.clone(),
                &campaign,
                activation_block,
                from,
                to,
                target.collateral,
            )
            .await
            .map_err(UpdateCampaignError::ProcessDebtCampaign)?,
            CampaignTarget::StabilityPool(ref target) => process_debt_campaign(
                db.clone(),
                liquity_v2_subgraph_client.clone(),
                &campaign,
                activation_block,
                from,
                to,
                target.collateral,
            )
            .await
            .map_err(UpdateCampaignError::ProcessDebtCampaign)?,
            CampaignTarget::AmmPoolLiquidity(ref target) => process_amm_pool_liquidity_campaign(
                db.clone(),
                amms_registry.clone(),
                &campaign,
                activation_block,
                from,
                to,
                &target.brand,
                target.pool,
            )
            .await
            .map_err(UpdateCampaignError::ProcessAmmPoolLiquidityCampaign)?,
        };

    campaign.updated_at = Some(to);

    db.save_processed_campaign(
        campaign,
        updated_debt_positions,
        updated_amm_pool_positions,
        amm_pool,
        distributions,
    )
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
    campaign: &Campaign,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    collateral: Address,
) -> Result<
    (
        Option<AmmPool>,
        Vec<BasePosition>,
        Vec<AmmPoolPosition>,
        HashMap<Address, f64>,
    ),
    ProcessDebtCampaignError,
> {
    let positions = if let Some(activation_block) = activation_block {
        if let CampaignTarget::Debt(_) = campaign.target {
            liquity_v2_subgraph_client
                .fetch_debt_positions_at_block(activation_block.number, campaign.from, collateral)
                .await
                .map_err(ProcessDebtCampaignError::FetchInitialPositions)?
        } else {
            liquity_v2_subgraph_client
                .fetch_stability_pool_positions_at_block(
                    activation_block.number,
                    campaign.from,
                    collateral,
                )
                .await
                .map_err(ProcessDebtCampaignError::FetchInitialPositions)?
        }
    } else {
        db.get_campaign_base_positions(campaign.chain_id, campaign.id)
            .await
            .map_err(ProcessDebtCampaignError::GetPositions)?
    };

    let mut distributor = Distributor::from_debt_positions(campaign, positions);

    if let CampaignTarget::Debt(_) = campaign.target {
        fetch_and_process_debt_updates(
            liquity_v2_subgraph_client,
            from,
            to,
            collateral,
            &mut distributor,
        )
        .await
        .map_err(ProcessDebtCampaignError::FetchAndProcessDebtUpdates)?;
    } else {
        fetch_and_process_stability_pool_updates(
            liquity_v2_subgraph_client,
            from,
            to,
            collateral,
            &mut distributor,
        )
        .await
        .map_err(ProcessDebtCampaignError::FetchAndProcessStabilityPoolUpdates)?;
    }

    let (_, updated_debt_positions, distributions) = distributor.finalize(to);

    Ok((None, updated_debt_positions, vec![], distributions))
}

#[derive(Error, Debug)]
pub enum FetchAndProcessDebtUpdates {
    #[error("Could not fetch the on-chain debt updates in range")]
    FetchUpdatesInRange(#[source] LiquityV2SubgraphClientError),
    #[error("The provided delta causes the position's weight to become negative")]
    NegativeDebtUpdate,
    #[error("A position was seemingly created with a negative debt")]
    NegativeBasePosition,
}

async fn fetch_and_process_debt_updates<'a>(
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    collateral: Address,
    distributor: &mut BasePositionsDistributor<'a>,
) -> Result<(), FetchAndProcessDebtUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_debt_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessDebtUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.payload {
            DebtUpdatePayload::Change { owner, delta } => {
                match distributor.position_by_id_mut(update.position_id.clone()) {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let previous_weight = position.weight;

                        position.weight += delta;
                        if position.weight < 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeDebtUpdate);
                        }

                        if previous_weight == 0.0 && position.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.minimum_weight = position.weight;
                            position.accrued_for_seconds = 0;
                            position.last_accrued_at = Utc::now().naive_utc();
                        } else if position.weight < position.minimum_weight {
                            position.minimum_weight = position.weight;
                        }
                    }
                    Entry::Vacant(entry) => {
                        if delta <= 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeBasePosition);
                        }

                        entry.insert(BasePosition {
                            id: update.position_id,
                            owner,
                            accrued_for_seconds: 0,
                            last_accrued_at: update.timestamp,
                            weight: delta,
                            minimum_weight: delta,
                        });
                    }
                };
            }
            DebtUpdatePayload::TroveTransfer { to } => {
                if let Entry::Occupied(entry) = distributor.position_by_id_mut(update.position_id) {
                    entry.into_mut().owner = to;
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
    #[error("Could not apply delta in update: the weight would become negative")]
    NegativeStabilityPoolUpdate,
    #[error("A position was seemingly created with a negative debt")]
    NegativeStabilityPoolPosition,
}

async fn fetch_and_process_stability_pool_updates<'a>(
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    collateral: Address,
    distributor: &mut BasePositionsDistributor<'a>,
) -> Result<(), FetchAndProcessStabilityPoolUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_stability_pool_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessStabilityPoolUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        match distributor.position_by_id_mut(update.position_id.clone()) {
            Entry::Occupied(mut entry) => {
                let position = entry.get_mut();

                let previous_weight = position.weight;

                position.weight += update.delta;
                if position.weight < 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolUpdate);
                }

                if previous_weight == 0.0 && position.weight > 0.0 {
                    // the position is now ready to accrue points
                    // again, let's reset every counter
                    position.minimum_weight = position.weight;
                    position.accrued_for_seconds = 0;
                    position.last_accrued_at = Utc::now().naive_utc();
                } else if position.weight < position.minimum_weight {
                    position.minimum_weight = position.weight;
                }
            }
            Entry::Vacant(entry) => {
                if update.delta <= 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolPosition);
                }

                entry.insert(BasePosition {
                    id: update.position_id,
                    owner: update.owner,
                    accrued_for_seconds: 0,
                    last_accrued_at: update.timestamp,
                    weight: update.delta,
                    minimum_weight: update.delta,
                });
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum ProcessAmmPoolLiquidityCampaignError {
    #[error("Could not get AMM subgraph client from registry")]
    UnsupportedDex(#[source] AmmsRegistryError),
    #[error("Could not fetch initial AMM pool state and positions for campaign with id {0}")]
    FetchInitialPoolAndPositions(#[source] FetchAmmPoolPositionsAtBlockError),
    #[error("Could not fetch AMM pool state and positions for campaign with id {0}")]
    GetPoolAndPositions(#[source] ReadDbError),
    #[error("Could not get weight for position with id {0}")]
    GetWeight(#[source] HumanizeAmountError),
    #[error("Could not fetch and process the campaign's debt updates")]
    FetchUpdatesInRange(#[source] FetchAmmPoolUpdatesInRangeError),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeRemoval(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    RemoveMoreThanAllowed,
}

async fn process_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amms_registry: Arc<AmmsRegistry>,
    campaign: &Campaign,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    brand: &String,
    pool_address: Address,
) -> Result<
    (
        Option<AmmPool>,
        Vec<BasePosition>,
        Vec<AmmPoolPosition>,
        HashMap<Address, f64>,
    ),
    ProcessAmmPoolLiquidityCampaignError,
> {
    let amm_subgraph_client = amms_registry
        .try_get(brand)
        .map_err(ProcessAmmPoolLiquidityCampaignError::UnsupportedDex)?;

    let (amm_pool, positions) = if let Some(activation_block) = activation_block {
        amm_subgraph_client
            .fetch_amm_pool_and_positions_at_block(
                activation_block.number,
                campaign.from,
                pool_address,
            )
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::FetchInitialPoolAndPositions)?
    } else {
        db.get_campaign_amm_pool_and_positions(campaign.chain_id, campaign.id)
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::GetPoolAndPositions)?
    };

    let mut distributor =
        AmmPoolPositionsDistributor::from_amm_pool_positions(campaign, amm_pool, positions);

    let updates = amm_subgraph_client
        .fetch_amm_pool_updates_in_range(from, to, pool_address)
        .await
        .map_err(ProcessAmmPoolLiquidityCampaignError::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.payload {
            AmmPoolUpdatePayload::Liquidity {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                delta,
            } => {
                let (position, amm_pool) =
                    distributor.position_by_id_with_extra_data_mut(position_id.clone());

                match position {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        let previous_weight = position.base.weight;

                        let absolute_delta: U256 = delta.abs().try_into().map_err(|err| {
                            ProcessAmmPoolLiquidityCampaignError::InvalidDelta(delta, err)
                        })?;

                        if delta.is_negative() {
                            position.liquidity =
                                position.liquidity.checked_sub(absolute_delta).ok_or(
                                    ProcessAmmPoolLiquidityCampaignError::RemoveMoreThanAllowed,
                                )?;
                        } else {
                            position.liquidity += absolute_delta;
                        }

                        position.base.weight = amm_pool_position_weight(position, amm_pool)
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetWeight)?;

                        if previous_weight == 0.0 && position.base.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.base.minimum_weight = position.base.weight;
                            position.base.accrued_for_seconds = 0;
                            position.base.last_accrued_at = Utc::now().naive_utc();
                        } else if position.base.weight < position.base.minimum_weight {
                            position.base.weight = position.base.weight;
                        }
                    }
                    Entry::Vacant(entry) => {
                        let resolved_delta: U256 = delta
                            .try_into()
                            .map_err(ProcessAmmPoolLiquidityCampaignError::NegativeRemoval)?;

                        entry.insert(
                            AmmPoolPosition::new_without_usd_value(
                                amm_pool,
                                position_id,
                                owner,
                                update.timestamp,
                                lower_tick,
                                upper_tick,
                                resolved_delta,
                            )
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetWeight)?,
                        );
                    }
                };
            }
            AmmPoolUpdatePayload::Transfer { position_id, to } => {
                let (position, _) = distributor.position_by_id_with_extra_data_mut(position_id);
                if let Entry::Occupied(entry) = position {
                    entry.into_mut().base.owner = to;
                }
            }
            AmmPoolUpdatePayload::Tick(new_tick) => distributor.extra_data_mut().tick = new_tick,
        }
    }

    let (amm_pool, updated_amm_pool_positions, distributions) = distributor.finalize(to);

    Ok((
        Some(amm_pool),
        vec![],
        updated_amm_pool_positions,
        distributions,
    ))
}
