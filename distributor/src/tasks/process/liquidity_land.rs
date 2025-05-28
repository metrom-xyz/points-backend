use std::sync::Arc;

use alloy::primitives::Bytes;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::subgraphs::SerdeAddress;
use serde::Deserialize;

use crate::{
    distributor::Distributor,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{BasePosition, ConcentratedLiquidityAmmPoolPositions},
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct LiquidityLandActivity {
    wallet_address: SerdeAddress,
    total_value_usd: f64,
}

#[allow(clippy::too_many_arguments)]
pub async fn process_liquidity_land_campaign(
    db: Arc<Db>,
    campaign: &Campaign,
    from: NaiveDateTime,
    to: NaiveDateTime,
    endpoint: String,
) -> anyhow::Result<ProcessedCampaign> {
    let positions = db
        .get_campaign_base_positions(campaign.chain_id, campaign.id)
        .await?;

    let mut distributor = Distributor::from_base_positions(campaign, positions, true);

    let liquidity_land_positions: Vec<LiquidityLandActivity> = reqwest::get(endpoint.clone())
        .await
        .with_context(|| {
            format!(
                "Could not fetch Liquidity Land positions from {}",
                endpoint.clone()
            )
        })?
        .json()
        .await
        .with_context(|| {
            format!(
                "Could not deserialize Liquidity Land response gotten from {}",
                endpoint,
            )
        })?;

    distributor.distribute_points(from)?;

    let (positions, _) = distributor.positions_with_extra_data_mut();

    for liquidity_land_position in liquidity_land_positions.into_iter() {
        let owner_bytes: Bytes = liquidity_land_position.wallet_address.0 .0.into();

        match positions.get_mut(&owner_bytes) {
            Some(position) => {
                let delta = liquidity_land_position.total_value_usd - position.weight;

                let previous_weight = position.weight;

                position.weight += delta;
                position.weight = position.weight.max(0.0);

                if previous_weight == 0.0 && position.weight > 0.0 {
                    // the position is now ready to accrue points
                    // again, let's reset every counter
                    position.minimum_weight = position.weight;
                    position.last_accrued_at = to;
                } else if position.weight < position.minimum_weight {
                    position.minimum_weight = position.weight;
                }
            }
            None => {
                positions.insert(
                    owner_bytes.clone(),
                    BasePosition {
                        id: owner_bytes,
                        owner: liquidity_land_position.wallet_address.0,
                        last_accrued_at: to,
                        weight: liquidity_land_position.total_value_usd,
                        minimum_weight: liquidity_land_position.total_value_usd,
                    },
                );
            }
        };
    }

    let (_, updated_positions, distributions) = distributor.finalize(to)?;

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: None,
        full_range_liquidity_amm_pool: None,
        base_positions: updated_positions.into_values().collect(),
        concentrated_liquidity_amm_pool_positions: ConcentratedLiquidityAmmPoolPositions::default(),
        full_range_liquidity_amm_pool_positions: vec![],
        point_distributions: distributions,
    })
}
