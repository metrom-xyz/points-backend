use std::{collections::HashMap, fmt::Debug, time::Duration};

use alloy::primitives::{Address, Bytes};
use chrono::NaiveDateTime;

use crate::{
    constants::{DEFAULT_BLACKLISTED_ADDRESSES, MIN_POINTS_DISTRIBUTION},
    types::{
        campaign::{Campaign, DistributionSnapshot},
        positions::{
            BasePosition, BasePositionsExt, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityAmmPoolPositions, FullRangeLiquidityAmmPool,
            FullRangeLiquidityAmmPoolPosition,
        },
    },
    utils::scale_points,
};

pub struct Booster {
    pub positions: HashMap<Address, NaiveDateTime>,
    pub multiplier: f64,
}

pub struct FinalizedDistributions<E: Debug, P: BasePositionsExt<E>> {
    pub extra_data: E,
    pub positions: P,
    pub distributions: HashMap<Address, f64>,
    pub distribution_snapshots: Vec<DistributionSnapshot>,
}

pub struct Distributor<'a, E: Debug, P: BasePositionsExt<E>> {
    pub campaign: &'a Campaign,
    pub positions: P,
    pub booster: Option<&'a Booster>,
    pub points_by_owner: HashMap<Address, f64>,
    pub distribution_snapshots: Vec<DistributionSnapshot>,
    pub extra_data: E,
    pub reset_after_assignment: bool,
}

impl<E: Debug, P: BasePositionsExt<E>> Distributor<'_, E, P> {
    pub fn distribute_points(&mut self, time: NaiveDateTime) -> anyhow::Result<()> {
        let timestamp = time.and_utc().timestamp();

        for position in self.positions.resolved()? {
            if !position.is_active_based_on_extra_data(&self.extra_data)
                || position.minimum_weight() == 0.0
                || DEFAULT_BLACKLISTED_ADDRESSES.contains(&position.owner())
            {
                continue;
            }
            let accrual_interval =
                (timestamp - position.last_accrued_at().and_utc().timestamp()) as i32;

            let mut accrued_points = 0.0;

            for _ in 0..(accrual_interval / self.campaign.interval_seconds) {
                let mut accrued_in_interval =
                    position.minimum_weight().max(0.0) * self.campaign.multiplier;

                let new_accrual_time = position.last_accrued_at()
                    + Duration::from_secs(self.campaign.interval_seconds as u64);

                if let Some(booster) = self.booster {
                    if booster
                        .positions
                        .get(&position.owner())
                        .is_some_and(|activation_date| activation_date <= &new_accrual_time)
                    {
                        accrued_in_interval *= booster.multiplier;
                    }
                }

                self.distribution_snapshots.push(DistributionSnapshot {
                    timestamp: new_accrual_time,
                    account: position.owner(),
                    amount: accrued_in_interval,
                });

                accrued_points += accrued_in_interval;

                position.set_last_accrued_at(new_accrual_time);

                if self.reset_after_assignment {
                    position.fully_reset();
                } else {
                    position.reset_minimum_weight();
                }
            }

            accrued_points = scale_points(accrued_points);

            if accrued_points < MIN_POINTS_DISTRIBUTION {
                continue;
            }

            *self.points_by_owner.entry(position.owner()).or_default() += accrued_points;
        }

        Ok(())
    }

    pub fn positions_with_extra_data_mut(&mut self) -> (&mut P, &mut E) {
        (&mut self.positions, &mut self.extra_data)
    }

    pub fn finalize(mut self, time: NaiveDateTime) -> anyhow::Result<FinalizedDistributions<E, P>> {
        self.distribute_points(time)?;

        Ok((FinalizedDistributions {
            extra_data: self.extra_data,
            positions: self.positions,
            distributions: self.points_by_owner,
            distribution_snapshots: self.distribution_snapshots,
        }))
    }
}

impl<'a> Distributor<'a, (), HashMap<Bytes, BasePosition>> {
    pub fn from_base_positions(
        campaign: &'a Campaign,
        positions: Vec<BasePosition>,
        booster: Option<&'a Booster>,
        reset_after_assignment: bool,
    ) -> Self {
        Self {
            campaign,
            positions: positions
                .into_iter()
                .map(|position| (position.id.clone(), position))
                .collect(),
            booster,
            points_by_owner: HashMap::new(),
            distribution_snapshots: vec![],
            extra_data: (),
            reset_after_assignment,
        }
    }
}

pub type BasePositionsDistributor<'a> = Distributor<'a, (), HashMap<Bytes, BasePosition>>;

impl<'a> Distributor<'a, ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolPositions> {
    pub fn from_concentrated_liquidity_amm_pool_positions(
        campaign: &'a Campaign,
        amm_pool: ConcentratedLiquidityAmmPool,
        positions: ConcentratedLiquidityAmmPoolPositions,
    ) -> Self {
        Self {
            campaign,
            positions,
            booster: None,
            points_by_owner: HashMap::new(),
            distribution_snapshots: vec![],
            extra_data: amm_pool,
            reset_after_assignment: false,
        }
    }
}

impl<'a>
    Distributor<'a, FullRangeLiquidityAmmPool, HashMap<Bytes, FullRangeLiquidityAmmPoolPosition>>
{
    pub fn from_full_range_liquidity_amm_pool_positions(
        campaign: &'a Campaign,
        amm_pool: FullRangeLiquidityAmmPool,
        positions: Vec<FullRangeLiquidityAmmPoolPosition>,
    ) -> Self {
        Self {
            campaign,
            positions: positions
                .into_iter()
                .map(|position| (position.base.id.clone(), position))
                .collect(),
            booster: None,
            points_by_owner: HashMap::new(),
            distribution_snapshots: vec![],
            extra_data: amm_pool,
            reset_after_assignment: false,
        }
    }
}
