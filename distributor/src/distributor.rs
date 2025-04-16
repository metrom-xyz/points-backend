use std::{
    collections::{hash_map::Entry, HashMap},
    fmt::Debug,
    time::Duration,
};

use alloy::primitives::{Address, Bytes};
use chrono::NaiveDateTime;

use crate::{
    constants::{DEFAULT_BLACKLISTED_ADDRESSES, MIN_POINTS_DISTRIBUTION},
    types::{
        campaign::Campaign,
        positions::{
            BasePosition, BasePositionExt, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPool,
            FullRangeLiquidityAmmPoolPosition,
        },
    },
    utils::scale_points,
};

pub struct Distributor<'a, E: Debug, P: BasePositionExt<E>> {
    pub campaign: &'a Campaign,
    pub positions_by_id: HashMap<Bytes, P>,
    pub points_by_owner: HashMap<Address, f64>,
    pub extra_data: E,
    pub reset_after_assignment: bool,
}

impl<E: Debug, P: BasePositionExt<E>> Distributor<'_, E, P> {
    pub fn distribute_points(&mut self, time: NaiveDateTime) {
        let timestamp = time.and_utc().timestamp();

        for position in self.positions_by_id.values_mut() {
            // It's veeery important to run is_active_based_on_extra_data on the P
            // type right now because later on the "position" label gets reassigned
            // to the BasePosition that P wraps. BasePosition's is_active_based_on_extra_data
            // function always returns true, so by making that mistake we would bypass
            // any extra-data based validation logic. That's why we do this right now.
            let position_active_based_on_extra_data =
                position.is_active_based_on_extra_data(&self.extra_data);

            let position = position.base_mut();
            if !position_active_based_on_extra_data
                || position.minimum_weight == 0.0
                || DEFAULT_BLACKLISTED_ADDRESSES.contains(&position.owner)
            {
                continue;
            }
            let accrual_interval =
                (timestamp - position.last_accrued_at.and_utc().timestamp()) as i32;

            let mut accrued_points = 0.0;

            for _ in 0..(accrual_interval / self.campaign.interval_seconds) {
                accrued_points += position.minimum_weight.max(0.0) * self.campaign.multiplier;
                position.last_accrued_at +=
                    Duration::from_secs(self.campaign.interval_seconds as u64);
                if self.reset_after_assignment {
                    position.weight = 0.0;
                    position.minimum_weight = 0.0;
                } else {
                    position.minimum_weight = position.weight;
                }
            }

            accrued_points = scale_points(accrued_points);

            if accrued_points < MIN_POINTS_DISTRIBUTION {
                continue;
            }

            *self.points_by_owner.entry(position.owner).or_default() += accrued_points;
        }
    }

    pub fn position_by_id_mut(&mut self, id: Bytes) -> Entry<Bytes, P> {
        self.positions_by_id.entry(id)
    }

    pub fn extra_data_mut(&mut self) -> &mut E {
        &mut self.extra_data
    }

    pub fn position_by_id_with_extra_data_mut(&mut self, id: Bytes) -> (Entry<Bytes, P>, &mut E) {
        (self.positions_by_id.entry(id), &mut self.extra_data)
    }

    pub fn finalize(mut self, time: NaiveDateTime) -> (E, Vec<P>, HashMap<Address, f64>) {
        self.distribute_points(time);

        (
            self.extra_data,
            self.positions_by_id.into_values().collect(),
            self.points_by_owner,
        )
    }
}

impl<'a> Distributor<'a, (), BasePosition> {
    pub fn from_base_positions(
        campaign: &'a Campaign,
        positions: Vec<BasePosition>,
        reset_after_assignment: bool,
    ) -> Self {
        Self {
            campaign,
            positions_by_id: positions
                .into_iter()
                .map(|position| (position.id.clone(), position))
                .collect(),
            points_by_owner: HashMap::new(),
            extra_data: (),
            reset_after_assignment,
        }
    }
}

pub type BasePositionsDistributor<'a> = Distributor<'a, (), BasePosition>;

impl<'a> Distributor<'a, ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolPosition> {
    pub fn from_concentrated_liquidity_amm_pool_positions(
        campaign: &'a Campaign,
        amm_pool: ConcentratedLiquidityAmmPool,
        positions: Vec<ConcentratedLiquidityAmmPoolPosition>,
    ) -> Self {
        Self {
            campaign,
            positions_by_id: positions
                .into_iter()
                .map(|position| (position.base.id.clone(), position))
                .collect(),
            points_by_owner: HashMap::new(),
            extra_data: amm_pool,
            reset_after_assignment: false,
        }
    }
}

impl<'a> Distributor<'a, FullRangeLiquidityAmmPool, FullRangeLiquidityAmmPoolPosition> {
    pub fn from_full_range_liquidity_amm_pool_positions(
        campaign: &'a Campaign,
        amm_pool: FullRangeLiquidityAmmPool,
        positions: Vec<FullRangeLiquidityAmmPoolPosition>,
    ) -> Self {
        Self {
            campaign,
            positions_by_id: positions
                .into_iter()
                .map(|position| (position.base.id.clone(), position))
                .collect(),
            points_by_owner: HashMap::new(),
            extra_data: amm_pool,
            reset_after_assignment: false,
        }
    }
}
