use std::{collections::HashMap, sync::Arc};

use chrono::NaiveDateTime;
use commons::SupportedAmm;
use metrom_commons::types::{address::Address, amm_pool_id::AmmPoolId, BlockNumberAndTimestamp};
use tracing::Instrument;

use crate::{
    subgraphs::amms::{MixedLiquidityAmmPool, MixedLiquidityAmmSubgraphClientExt},
    tasks::process::amm_pool_liquidity::{
        concentrated_liquidity::process_initialized_concentrated_amm_pool_liquidity_campaign,
        full_range_liquidity::process_initialized_full_range_amm_pool_liquidity_campaign,
    },
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition, Positions,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[allow(clippy::too_many_arguments)]
pub async fn process_mixed_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    amm_subgraph_client: &dyn MixedLiquidityAmmSubgraphClientExt,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<BlockNumberAndTimestamp>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    amm: SupportedAmm,
    pool_id: AmmPoolId,
    invert_tokens: bool,
    weight_target_token: Option<Address>,
) -> anyhow::Result<ProcessedCampaign> {
    enum AmmPoolAndPositions {
        Concentrated(
            (
                ConcentratedAmmPoolPositionWeightData,
                Positions<ConcentratedLiquidityAmmPoolPosition>,
            ),
        ),
        FullRange(
            (
                FullRangeAmmPoolPositionWeightData,
                Positions<FullRangeLiquidityAmmPoolPosition>,
            ),
        ),
    }

    let amm_pool_and_positions = if let Some(activation_block) = activation_block {
        let amm_pool = amm_subgraph_client
            .fetch_amm_pool_at_block(pool_id, activation_block.number)
            .in_current_span()
            .await?;

        match amm_pool {
            MixedLiquidityAmmPool::Concentrated(amm_pool) => {
                let data = ConcentratedAmmPoolPositionWeightData {
                    amm,
                    amm_pool,
                    invert_tokens,
                    weight_target_token,
                    resolved_token_prices: resolved_token_prices.clone(),
                };

                let raw_positions = amm_subgraph_client
                    .as_concentrated()
                    .fetch_initial_campaign_positions(activation_block.number, pool_id)
                    .in_current_span()
                    .await?;

                let mut positions = Positions::<ConcentratedLiquidityAmmPoolPosition>::default();

                for (_, raw_position) in raw_positions.standalone {
                    positions.insert_base_position(
                        ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                            raw_position.id.clone(),
                            raw_position.owner,
                            campaign.from,
                            raw_position.lower_tick,
                            raw_position.upper_tick,
                            raw_position.liquidity,
                            raw_position.tokenized_vault_id,
                            &data,
                        )?,
                    );
                }

                for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
                    for (_, raw_position) in tokenized_vault.underlying_positions {
                        positions.insert_base_position(
                            ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                                raw_position.id.clone(),
                                raw_position.owner,
                                campaign.from,
                                raw_position.lower_tick,
                                raw_position.upper_tick,
                                raw_position.liquidity,
                                raw_position.tokenized_vault_id,
                                &data,
                            )?,
                        );
                    }

                    for (_, position) in tokenized_vault.positions {
                        positions.insert_tokenized_vault_position(
                            position.owner,
                            campaign.from,
                            None,
                            None,
                            position.shares,
                            position.vault_id,
                        )?;
                    }
                }

                positions.update_weights(campaign.from, &data)?;

                AmmPoolAndPositions::Concentrated((data, positions))
            }
            MixedLiquidityAmmPool::FullRange(amm_pool) => {
                let raw_positions = amm_subgraph_client
                    .as_full_range()
                    .fetch_initial_campaign_positions(activation_block.number, pool_id)
                    .in_current_span()
                    .await?;

                let data = FullRangeAmmPoolPositionWeightData {
                    amm_pool,
                    weight_target_token,
                    resolved_token_prices: resolved_token_prices.clone(),
                };

                let mut positions = Positions::<FullRangeLiquidityAmmPoolPosition>::default();
                for (_, raw_position) in raw_positions.standalone {
                    positions.insert_base_position(
                        FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                            raw_position.owner,
                            campaign.from,
                            raw_position.weight,
                            raw_position.tokenized_vault_id,
                            &data,
                        )?,
                    );
                }

                for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
                    for (_, raw_position) in tokenized_vault.underlying_positions {
                        positions.insert_base_position(
                            FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                raw_position.owner,
                                campaign.from,
                                raw_position.weight,
                                raw_position.tokenized_vault_id,
                                &data,
                            )?,
                        );
                    }

                    for (_, position) in tokenized_vault.positions {
                        positions.insert_tokenized_vault_position(
                            position.owner,
                            campaign.from,
                            None,
                            None,
                            position.shares,
                            position.vault_id,
                        )?;
                    }
                }

                positions.update_weights(campaign.from, &data)?;

                AmmPoolAndPositions::FullRange((data, positions))
            }
        }
    } else if let Some((amm_pool, positions)) = db
        .get_campaign_concentrated_liquidity_amm_pool_and_positions(campaign.chain_type, campaign.chain_id, campaign.id)
        .in_current_span()
        .await?
    {
        let data = ConcentratedAmmPoolPositionWeightData {
            amm,
            amm_pool,
            invert_tokens,
            weight_target_token,
            resolved_token_prices: resolved_token_prices.clone(),
        };

        AmmPoolAndPositions::Concentrated((data, positions))
    } else if let Some((amm_pool, positions)) = db
        .get_campaign_full_range_liquidity_amm_pool_and_positions(campaign.chain_type, campaign.chain_id, campaign.id)
        .in_current_span()
        .await?
    {
        let data = FullRangeAmmPoolPositionWeightData {
            amm_pool,
            weight_target_token,
            resolved_token_prices: resolved_token_prices.clone(),
        };

        AmmPoolAndPositions::FullRange((data, positions))
    } else {
        anyhow::bail!(
            "No concentrated nor full range AMM pool and positions for campaign {} in chain with id {}",
            campaign.id,
            campaign.chain_id
        );
    };

    match amm_pool_and_positions {
        AmmPoolAndPositions::Concentrated((data, positions)) => {
            process_initialized_concentrated_amm_pool_liquidity_campaign(
                amm_subgraph_client.as_concentrated(),
                campaign,
                from,
                to,
                pool_id,
                data,
                positions,
            )
            .in_current_span()
            .await
        }
        AmmPoolAndPositions::FullRange((data, positions)) => {
            process_initialized_full_range_amm_pool_liquidity_campaign(
                amm_subgraph_client.as_full_range(),
                campaign,
                from,
                to,
                pool_id,
                data,
                positions,
            )
            .in_current_span()
            .await
        }
    }
}
