use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::{Address, BigIntConversionError, I256, U256};
use chrono::DateTime;
use metrom_commons::types::LightBlock;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    db::{Db, GetProcessableCampaignError, ReadDbError, WriteDbError},
    distributor::Distributor,
    subgraphs::{
        amm::{
            AmmSubgraphClient, FetchAmmPoolPositionsAtBlockError, FetchAmmPoolUpdatesInRangeError,
        },
        blocks::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError},
        liquity_v2::{LiquityV2SubgraphClient, LiquityV2SubgraphClientError},
    },
    types::{
        campaign::{Campaign, CampaignTarget},
        positions::{AmmPool, AmmPoolPosition, DebtPosition},
        updates::{AmmPoolUpdatePayload, DebtUpdatePayload},
    },
    utils::HumanizeAmountError,
};

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub db: Arc<Db>,
    pub chain_id: i32,
    pub reorg_offset: i32,
    pub brand: String,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    pub amm_subgraph_client: Arc<AmmSubgraphClient>,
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
            params.amm_subgraph_client.clone(),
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
    #[error("Could not convert next updated at timestamp {0} to date time")]
    ConvertUpdatedAt(i64),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] WriteDbError),
}

async fn update_campaign(
    db: Arc<Db>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    liquity_v2_subgraph_client: Arc<LiquityV2SubgraphClient>,
    amm_subgraph_client: Arc<AmmSubgraphClient>,
    to_timestamp: i64,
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

    let to_timestamp = to_timestamp.min(campaign.to.and_utc().timestamp());

    let last_updated_at_timestamp = campaign.updated_at.unwrap().and_utc().timestamp();
    let next_updated_at_timestamp =
        (last_updated_at_timestamp + campaign.interval_seconds as i64).min(to_timestamp);

    if next_updated_at_timestamp > to_timestamp {
        // not enough time has passed for a new interval window, store the
        // campaign in case it's been activated, and abort

        if activation_block.is_some() {
            db.save_processed_campaign(campaign, vec![], vec![], None, HashMap::new())
                .await
                .map_err(UpdateCampaignError::UpdateDatabase)?;
        }

        return Ok(());
    }

    let campaign_mut_ref = &mut campaign;
    let (amm_pool, updated_debt_positions, updated_amm_pool_positions, distributions) =
        match campaign_mut_ref.target {
            CampaignTarget::Debt(ref target) => process_debt_campaign(
                db.clone(),
                liquity_v2_subgraph_client.clone(),
                activation_block,
                last_updated_at_timestamp,
                next_updated_at_timestamp,
                campaign_mut_ref,
                target.collateral,
            )
            .await
            .map_err(UpdateCampaignError::ProcessDebtCampaign)?,
            CampaignTarget::StabilityPool(ref target) => process_debt_campaign(
                db.clone(),
                liquity_v2_subgraph_client.clone(),
                activation_block,
                last_updated_at_timestamp,
                next_updated_at_timestamp,
                campaign_mut_ref,
                target.collateral,
            )
            .await
            .map_err(UpdateCampaignError::ProcessDebtCampaign)?,
            CampaignTarget::AmmPoolLiquidity(ref target) => process_amm_pool_liquidity_campaign(
                db.clone(),
                amm_subgraph_client.clone(),
                activation_block,
                last_updated_at_timestamp,
                next_updated_at_timestamp,
                campaign_mut_ref,
                target.pool,
            )
            .await
            .map_err(UpdateCampaignError::ProcessAmmPoolLiquidityCampaign)?,
        };

    campaign.updated_at = Some(
        DateTime::from_timestamp(next_updated_at_timestamp, 0)
            .ok_or(UpdateCampaignError::ConvertUpdatedAt(
                next_updated_at_timestamp,
            ))?
            .naive_utc(),
    );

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
    activation_block: Option<LightBlock>,
    from: i64,
    to: i64,
    campaign: &mut Campaign,
    collateral: Address,
) -> Result<
    (
        Option<AmmPool>,
        Vec<DebtPosition>,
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
        db.get_campaign_debt_positions(campaign.chain_id, campaign.id)
            .await
            .map_err(ProcessDebtCampaignError::GetPositions)?
    };
    let mut distributor = Distributor::from_debt_positions(
        campaign.multiplier,
        campaign.interval_seconds as i64,
        positions,
    );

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

    let (updated_debt_positions, distributions) =
        distributor.finalize(DateTime::from_timestamp(to, 0).unwrap().naive_utc());

    Ok((None, updated_debt_positions, vec![], distributions))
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
    distributor: &mut Distributor<DebtPosition>,
) -> Result<(), FetchAndProcessDebtUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_debt_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessDebtUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp);

        match update.payload {
            DebtUpdatePayload::Change { owner, delta } => {
                match distributor.position_by_id(update.position_id.clone()) {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

                        position.debt += delta;
                        if position.debt < 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeDebtUpdate);
                        }

                        if position.debt < position.minimum_debt {
                            position.minimum_debt = position.debt;
                        }
                    }
                    Entry::Vacant(entry) => {
                        if delta <= 0.0 {
                            return Err(FetchAndProcessDebtUpdates::NegativeDebtPosition);
                        }

                        entry.insert(DebtPosition {
                            id: update.position_id,
                            owner,
                            last_accrued_at: update.timestamp,
                            debt: delta,
                            minimum_debt: delta,
                        });
                    }
                };
            }
            DebtUpdatePayload::TroveTransfer { to } => {
                if let Entry::Occupied(entry) = distributor.position_by_id(update.position_id) {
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
    distributor: &mut Distributor<DebtPosition>,
) -> Result<(), FetchAndProcessStabilityPoolUpdates> {
    let updates = liquity_v2_subgraph_client
        .fetch_stability_pool_updates_in_range(from, to, collateral)
        .await
        .map_err(FetchAndProcessStabilityPoolUpdates::FetchUpdatesInRange)?;

    for update in updates.into_iter() {
        match distributor.position_by_id(update.position_id.clone()) {
            Entry::Occupied(mut entry) => {
                let position = entry.get_mut();

                position.debt += update.delta;
                if position.debt < 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolUpdate);
                }

                if position.debt < position.minimum_debt {
                    position.minimum_debt = position.debt;
                }
            }
            Entry::Vacant(entry) => {
                if update.delta <= 0.0 {
                    return Err(FetchAndProcessStabilityPoolUpdates::NegativeStabilityPoolPosition);
                }

                entry.insert(DebtPosition {
                    id: update.position_id,
                    owner: update.owner,
                    last_accrued_at: update.timestamp,
                    debt: update.delta,
                    minimum_debt: update.delta,
                });
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum ProcessAmmPoolLiquidityCampaignError {
    #[error("Could not fetch initial AMM pool state and positions for campaign with id {0}")]
    FetchInitialPoolAndPositions(#[source] FetchAmmPoolPositionsAtBlockError),
    #[error("Could not fetch AMM pool state and positions for campaign with id {0}")]
    GetPoolAndPositions(#[source] ReadDbError),
    #[error("Could not get USD value for position with id {0}")]
    GetUsdValue(#[source] HumanizeAmountError),
    #[error("Could not fetch and process the campaign's debt updates")]
    FetchUpdatesInRange(#[source] FetchAmmPoolUpdatesInRangeError),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeRemoval(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    RemoveMoreThanAllowed,
}

// TODO: take into account only positions that are in range
async fn process_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amm_subgraph_client: Arc<AmmSubgraphClient>,
    activation_block: Option<LightBlock>,
    from: i64,
    to: i64,
    campaign: &mut Campaign,
    pool_address: Address,
) -> Result<
    (
        Option<AmmPool>,
        Vec<DebtPosition>,
        Vec<AmmPoolPosition>,
        HashMap<Address, f64>,
    ),
    ProcessAmmPoolLiquidityCampaignError,
> {
    let (mut amm_pool, positions) = if let Some(activation_block) = activation_block {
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

    let mut distributor = Distributor::from_amm_pool_positions(
        campaign.multiplier,
        campaign.interval_seconds as i64,
        positions,
    );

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
                match distributor.position_by_id(position_id.clone()) {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();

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

                        position.usd_value = position
                            .usd_value(&amm_pool)
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetUsdValue)?;
                        if position.usd_value < position.minimum_usd_value {
                            position.minimum_usd_value = position.usd_value;
                        }
                    }
                    Entry::Vacant(entry) => {
                        let resolved_delta: U256 = delta
                            .try_into()
                            .map_err(ProcessAmmPoolLiquidityCampaignError::NegativeRemoval)?;

                        entry.insert(
                            AmmPoolPosition::new_without_usd_value(
                                &amm_pool,
                                position_id,
                                owner,
                                update.timestamp,
                                lower_tick,
                                upper_tick,
                                resolved_delta,
                            )
                            .map_err(ProcessAmmPoolLiquidityCampaignError::GetUsdValue)?,
                        );
                    }
                };
            }
            AmmPoolUpdatePayload::Transfer { position_id, to } => {
                if let Entry::Occupied(entry) = distributor.position_by_id(position_id) {
                    entry.into_mut().owner = to;
                }
            }
            AmmPoolUpdatePayload::Tick(new_tick) => amm_pool.tick = new_tick,
        }
    }

    let (updated_amm_pool_positions, distributions) =
        distributor.finalize(DateTime::from_timestamp(to, 0).unwrap().naive_utc());

    Ok((
        Some(amm_pool),
        vec![],
        updated_amm_pool_positions,
        distributions,
    ))
}
