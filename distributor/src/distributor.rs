use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, Bytes};
use chrono::{DateTime, NaiveDateTime};

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    types::positions::{AmmPoolPosition, DebtPosition, DistributablePosition},
};

pub struct Distributor<P: DistributablePosition> {
    pub multiplier: f64,
    pub interval_seconds: i64,
    pub positions_by_id: HashMap<Bytes, P>,
    pub points_by_owner: HashMap<Address, f64>,
}

impl<P: DistributablePosition> Distributor<P> {
    pub fn distribute_points(&mut self, time: NaiveDateTime) {
        let time = time.and_utc().timestamp();

        for position in self.positions_by_id.values_mut() {
            if DEFAULT_BLACKLISTED_ADDRESSES.contains(&position.owner()) {
                continue;
            }

            let last_accrued_points_at = position.last_accrued_at().and_utc().timestamp();

            let intervals_since_last_accrual =
                (time - last_accrued_points_at) / self.interval_seconds;
            if intervals_since_last_accrual == 0 {
                continue;
            }

            let accrued_points =
                position.minimum_weight() * (intervals_since_last_accrual as f64) * self.multiplier;
            if accrued_points == 0.0 {
                continue;
            }

            *self.points_by_owner.entry(position.owner()).or_default() += accrued_points;

            position.update_last_accrued_at(
                DateTime::from_timestamp(
                    last_accrued_points_at + (intervals_since_last_accrual * self.interval_seconds),
                    0,
                )
                .unwrap()
                .naive_utc(),
            );
        }
    }

    pub fn position_by_id(&mut self, id: Bytes) -> Entry<Bytes, P> {
        self.positions_by_id.entry(id)
    }

    pub fn finalize(mut self, time: NaiveDateTime) -> (Vec<P>, HashMap<Address, f64>) {
        self.distribute_points(time);

        (
            self.positions_by_id.into_values().collect(),
            self.points_by_owner,
        )
    }
}

impl Distributor<DebtPosition> {
    pub fn from_debt_positions(
        multiplier: f64,
        interval_seconds: i64,
        positions: Vec<DebtPosition>,
    ) -> Self {
        Self {
            multiplier,
            interval_seconds,
            positions_by_id: positions
                .into_iter()
                .map(|position| (position.id.clone(), position))
                .collect(),
            points_by_owner: HashMap::new(),
        }
    }
}

impl Distributor<AmmPoolPosition> {
    pub fn from_amm_pool_positions(
        multiplier: f64,
        interval_seconds: i64,
        positions: Vec<AmmPoolPosition>,
    ) -> Self {
        Self {
            multiplier,
            interval_seconds,
            positions_by_id: positions
                .into_iter()
                .map(|position| (position.id.clone(), position))
                .collect(),
            points_by_owner: HashMap::new(),
        }
    }
}
