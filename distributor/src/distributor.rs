use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, Bytes};
use chrono::NaiveDateTime;

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    types::{
        campaign::Campaign,
        positions::{AmmPool, AmmPoolPosition, BasePosition, BasePositionExt},
    },
};

pub struct Distributor<'a, E, P: BasePositionExt<E>> {
    pub campaign: &'a Campaign,
    pub positions_by_id: HashMap<Bytes, P>,
    pub points_by_owner: HashMap<Address, f64>,
    pub extra_data: E,
}

impl<'a, E, P: BasePositionExt<E>> Distributor<'a, E, P> {
    pub fn distribute_points(&mut self, time: NaiveDateTime) {
        let time = time.and_utc().timestamp();

        for position in self.positions_by_id.values_mut() {
            let position = position.base_mut();
            if position.minimum_weight == 0.0
                || DEFAULT_BLACKLISTED_ADDRESSES.contains(&position.owner)
                || !position.is_active_based_on_extra_data(&self.extra_data)
            {
                continue;
            }

            let accrued_for_seconds_since_last_time =
                (time - position.last_accrued_at.and_utc().timestamp()) as i32;
            if accrued_for_seconds_since_last_time == 0 {
                continue;
            }

            position.accrued_for_seconds += accrued_for_seconds_since_last_time;

            let mut applicable_factor = 0.0;
            for (interval_seconds, factor) in self.campaign.multipliers.iter() {
                if position.accrued_for_seconds < *interval_seconds {
                    break;
                }
                applicable_factor = *factor;
            }

            // Handle repeated applications of the last multiplier
            if let Some(interval_seconds) = self.campaign.multipliers.keys().last() {
                if position.accrued_for_seconds > *interval_seconds {
                    applicable_factor *= 1.0
                        + ((position.accrued_for_seconds - *interval_seconds) / *interval_seconds)
                            as f64;
                }
            }

            let accrued_points = position.minimum_weight * applicable_factor;
            if accrued_points == 0.0 {
                continue;
            }

            position.minimum_weight = position.weight;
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
    pub fn from_debt_positions(campaign: &'a Campaign, positions: Vec<BasePosition>) -> Self {
        Self {
            campaign,
            positions_by_id: positions
                .into_iter()
                .map(|position| (position.id.clone(), position))
                .collect(),
            points_by_owner: HashMap::new(),
            extra_data: (),
        }
    }
}

pub type BasePositionsDistributor<'a> = Distributor<'a, (), BasePosition>;

impl<'a> Distributor<'a, AmmPool, AmmPoolPosition> {
    pub fn from_amm_pool_positions(
        campaign: &'a Campaign,
        amm_pool: AmmPool,
        positions: Vec<AmmPoolPosition>,
    ) -> Self {
        Self {
            campaign,
            positions_by_id: positions
                .into_iter()
                .map(|position| (position.base.id.clone(), position))
                .collect(),
            points_by_owner: HashMap::new(),
            extra_data: amm_pool,
        }
    }
}

pub type AmmPoolPositionsDistributor<'a> = Distributor<'a, AmmPool, AmmPoolPosition>;
