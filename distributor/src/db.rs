use std::{collections::HashMap, fmt::Debug};

use alloy::primitives::{Address, FixedBytes, U256};
use chrono::NaiveDateTime;
use metrom_commons::db::DbConnectError;
use thiserror::Error;
use tokio_postgres::types::Type;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    types::{
        AmmPool, AmmPoolPosition, AmmPoolTarget, Campaign, CampaignTarget, DebtPosition,
        DebtTarget, Position, StabilityPoolTarget,
    },
};

#[derive(Error, Debug)]
pub enum ReadDbError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch data from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not extract data from the query result")]
    Extract(#[source] tokio_postgres::Error),
}

#[derive(Error, Debug)]
pub enum WriteDbError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not write to the database")]
    Write(#[source] tokio_postgres::Error),
    #[error("Could not initialize transaction")]
    Transaction(#[source] tokio_postgres::Error),
    #[error("Could not commit transaction")]
    Commit(#[source] tokio_postgres::Error),
}

#[derive(Error, Debug)]
pub enum GetProcessableCampaignError {
    #[error(transparent)]
    Db(#[from] ReadDbError),
    #[error("Missing target for campaign with id {0}")]
    NoTarget(i32),
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }

    pub async fn store_campaigns(&self, campaigns: Vec<Campaign>) -> Result<u64, WriteDbError> {
        struct StoreCampaignsParams {
            ids: Vec<i32>,
            froms: Vec<NaiveDateTime>,
            tos: Vec<NaiveDateTime>,
            multipliers: Vec<f64>,
            interval_seconds: Vec<i32>,
        }

        struct StoreTargetsParams {
            campaign_ids: Vec<i32>,
            addresses: Vec<FixedBytes<20>>,
        }

        struct StoreParams {
            campaigns: StoreCampaignsParams,
            debt_targets: StoreTargetsParams,
            stability_pool_targets: StoreTargetsParams,
            amm_pool_targets: StoreTargetsParams,
        }

        let mut params = StoreParams {
            campaigns: StoreCampaignsParams {
                ids: vec![],
                froms: vec![],
                tos: vec![],
                multipliers: vec![],
                interval_seconds: vec![],
            },
            debt_targets: StoreTargetsParams {
                campaign_ids: vec![],
                addresses: vec![],
            },
            stability_pool_targets: StoreTargetsParams {
                campaign_ids: vec![],
                addresses: vec![],
            },
            amm_pool_targets: StoreTargetsParams {
                campaign_ids: vec![],
                addresses: vec![],
            },
        };

        for campaign in campaigns.into_iter() {
            params.campaigns.ids.push(campaign.id);
            params.campaigns.froms.push(campaign.from);
            params.campaigns.tos.push(campaign.to);
            params.campaigns.multipliers.push(campaign.multiplier);
            params
                .campaigns
                .interval_seconds
                .push(campaign.interval_seconds);

            match campaign.target {
                CampaignTarget::Debt(target) => {
                    params.debt_targets.campaign_ids.push(campaign.id);
                    params.debt_targets.addresses.push(target.collateral.0);
                }
                CampaignTarget::StabilityPool(target) => {
                    params.stability_pool_targets.campaign_ids.push(campaign.id);
                    params
                        .stability_pool_targets
                        .addresses
                        .push(target.collateral.0);
                }
                CampaignTarget::AmmPoolLiquidity(target) => {
                    params.amm_pool_targets.campaign_ids.push(campaign.id);
                    params.amm_pool_targets.addresses.push(target.pool.0);
                }
            }
        }

        let stored = self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO campaigns(id, \"from\", \"to\", multiplier, interval_seconds)
                SELECT id, \"from\", \"to\", multiplier, interval_seconds
                FROM UNNEST($1::INTEGER[], $2::TIMESTAMP[], $3::TIMESTAMP[], $4::DOUBLE PRECISION[], $5::INTEGER[])
                AS t(id, \"from\", \"to\", multiplier, interval_seconds)
                ON CONFLICT (id) DO NOTHING",
                &[
                    &params.campaigns.ids,
                    &params.campaigns.froms,
                    &params.campaigns.tos,
                    &params.campaigns.multipliers,
                    &params.campaigns.interval_seconds,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO debt_targets(campaign_id, collateral_address)
                SELECT id, collateral_address
                FROM UNNEST($1::INTEGER[], $2::BYTEA[])
                AS t(id, collateral_address)
                ON CONFLICT (campaign_id) DO NOTHING",
                &[
                    &params.debt_targets.campaign_ids,
                    &params.debt_targets.addresses,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO stability_pool_targets(campaign_id, collateral_address)
                SELECT id, collateral_address
                FROM UNNEST($1::INTEGER[], $2::BYTEA[])
                AS t(id, collateral_address)
                ON CONFLICT (campaign_id) DO NOTHING",
                &[
                    &params.stability_pool_targets.campaign_ids,
                    &params.stability_pool_targets.addresses,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO amm_pool_targets(campaign_id, pool_address)
                SELECT id, pool_address
                FROM UNNEST($1::INTEGER[], $2::BYTEA[])
                AS t(id, pool_address)
                ON CONFLICT (campaign_id) DO NOTHING",
                &[
                    &params.amm_pool_targets.campaign_ids,
                    &params.amm_pool_targets.addresses,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        Ok(stored)
    }

    pub async fn get_processable_campaigns(
        &self,
        update_time: &NaiveDateTime,
    ) -> Result<Vec<Campaign>, GetProcessableCampaignError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT 
                    c.id,
                    c.from,
                    c.to,
                    c.multiplier,
                    c.interval_seconds,
                    c.updated_at,
                    dt.collateral_address AS debt_collateral_address,
                    st.collateral_address AS stability_pool_collateral_address,
                    at.pool_address AS amm_pool_address
                FROM campaigns c
                    LEFT JOIN debt_targets dt ON c.id = dt.campaign_id
                    LEFT JOIN stability_pool_targets st ON c.id = st.campaign_id
                    LEFT JOIN amm_pool_targets at ON c.id = at.campaign_id
                WHERE c.from <= $1
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)",
                &[(&update_time, Type::TIMESTAMP)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut campaigns = vec![];
        for row in rows.into_iter() {
            let id = row.try_get("id").map_err(ReadDbError::Extract)?;

            let target = if let Some(address) = row
                .try_get::<_, Option<FixedBytes<20>>>("debt_collateral_address")
                .map_err(ReadDbError::Extract)?
            {
                CampaignTarget::Debt(DebtTarget {
                    collateral: Address(address),
                })
            } else if let Some(address) = row
                .try_get::<_, Option<FixedBytes<20>>>("stability_pool_collateral_address")
                .map_err(ReadDbError::Extract)?
            {
                CampaignTarget::StabilityPool(StabilityPoolTarget {
                    collateral: Address(address),
                })
            } else if let Some(address) = row
                .try_get::<_, Option<FixedBytes<20>>>("amm_pool_address")
                .map_err(ReadDbError::Extract)?
            {
                CampaignTarget::AmmPoolLiquidity(AmmPoolTarget {
                    pool: Address(address),
                })
            } else {
                return Err(GetProcessableCampaignError::NoTarget(id));
            };

            campaigns.push(Campaign {
                id,
                from: row.try_get("from").map_err(ReadDbError::Extract)?,
                to: row.try_get("to").map_err(ReadDbError::Extract)?,
                multiplier: row.try_get("multiplier").map_err(ReadDbError::Extract)?,
                interval_seconds: row
                    .try_get("interval_seconds")
                    .map_err(ReadDbError::Extract)?,
                updated_at: row.try_get("updated_at").map_err(ReadDbError::Extract)?,
                target,
            });
        }

        Ok(campaigns)
    }

    pub async fn get_campaign_debt_positions(
        &self,
        campaign_id: i32,
    ) -> Result<Vec<DebtPosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT id, owner, debt FROM debt_positions WHERE campaign_id = $1",
                &[(&campaign_id, Type::INT4)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(DebtPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                debt: row.try_get("debt").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_amm_pool_and_positions(
        &self,
        campaign_id: i32,
    ) -> Result<(AmmPool, Vec<AmmPoolPosition>), ReadDbError> {
        let row = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_one(
                "SELECT token0_decimals, token1_decimals, tick FROM amm_pools WHERE campaign_id = $1",
                &[&campaign_id],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let amm_pool = AmmPool {
            token0_decimals: row
                .try_get("token0_decimals")
                .map_err(ReadDbError::Extract)?,
            token1_decimals: row
                .try_get("token0_decimals")
                .map_err(ReadDbError::Extract)?,
            tick: row.try_get("tick").map_err(ReadDbError::Extract)?,
        };

        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT 
                        id,
                        owner,
                        lower_tick,
                        upper_tick,
                        liquidity
                    FROM amm_pool_positions
                        WHERE campaign_id = $1",
                &[(&campaign_id, Type::INT4)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(AmmPoolPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                lower_tick: row.try_get("lower_tick").map_err(ReadDbError::Extract)?,
                upper_tick: row.try_get("upper_tick").map_err(ReadDbError::Extract)?,
                liquidity: row.try_get("liquidity").map_err(ReadDbError::Extract)?,
            })
        }

        Ok((amm_pool, positions))
    }

    pub async fn save_processed_campaign(
        &self,
        updated_campaign: Campaign,
        updated_positions: Vec<Position>,
        updated_amm_pool: Option<AmmPool>,
        distributions: HashMap<Address, f64>,
    ) -> Result<(), WriteDbError> {
        let mut client = self.0.get().await.map_err(WriteDbError::Connect)?;
        let transaction = client
            .transaction()
            .await
            .map_err(WriteDbError::Transaction)?;

        let distributions: Vec<(Address, f64)> = distributions.into_iter().collect();
        for chunk in distributions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            struct Params {
                accounts: Vec<FixedBytes<20>>,
                amounts: Vec<f64>,
            }

            let params = chunk.iter().fold(
                Params {
                    accounts: vec![],
                    amounts: vec![],
                },
                |mut acc, (address, amount)| {
                    acc.accounts.push(address.0);
                    acc.amounts.push(*amount);
                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO distributions(campaign_id, account, amount)
                    SELECT $1, account, amount
                    FROM UNNEST($2::BYTEA[], $3::DOUBLE PRECISION[])
                    AS t(account, amount)
                    ON CONFLICT (campaign_id, account)
                    DO UPDATE
                    SET amount = distributions.amount + EXCLUDED.amount",
                    &[&updated_campaign.id, &params.accounts, &params.amounts],
                )
                .await
                .map_err(WriteDbError::Write)?;
        }

        struct UpdateDebtPositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<FixedBytes<20>>,
            debts: Vec<f64>,
        }

        struct UpdateAmmPoolPositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<FixedBytes<20>>,
            lower_ticks: Vec<i32>,
            upper_ticks: Vec<i32>,
            liquidities: Vec<U256>,
        }

        struct UpdatePositionsParams<'a> {
            debt: UpdateDebtPositionsParams<'a>,
            amm_pool: UpdateAmmPoolPositionsParams<'a>,
        }

        for chunk in updated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = chunk.iter().fold(
                UpdatePositionsParams {
                    debt: UpdateDebtPositionsParams {
                        ids: vec![],
                        owners: vec![],
                        debts: vec![],
                    },
                    amm_pool: UpdateAmmPoolPositionsParams {
                        ids: vec![],
                        owners: vec![],
                        lower_ticks: vec![],
                        upper_ticks: vec![],
                        liquidities: vec![],
                    },
                },
                |mut acc, update| {
                    match update {
                        Position::Debt(position) => {
                            acc.debt.ids.push(&position.id);
                            acc.debt.owners.push(position.owner.0);
                            acc.debt.debts.push(position.debt);
                        }
                        Position::AmmPool(position) => {
                            acc.amm_pool.ids.push(&position.id);
                            acc.amm_pool.owners.push(position.owner.0);
                            acc.amm_pool.lower_ticks.push(position.lower_tick);
                            acc.amm_pool.upper_ticks.push(position.upper_tick);
                            acc.amm_pool.liquidities.push(position.liquidity);
                        }
                    };

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO debt_positions(campaign_id, id, owner, debt)
                    SELECT $1, id, owner, debt
                    FROM UNNEST ($2::BYTEA[], $3::BYTEA[], $4::DOUBLE PRECISION[])
                    AS t(id, owner, debt)
                    ON CONFLICT (campaign_id, id)
                    DO UPDATE SET owner = EXCLUDED.owner, debt = EXCLUDED.debt",
                    &[
                        &updated_campaign.id,
                        &params.debt.ids,
                        &params.debt.owners,
                        &params.debt.debts,
                    ],
                )
                .await
                .map_err(WriteDbError::Write)?;

            transaction
                .execute(
                    "INSERT INTO amm_pool_positions(campaign_id, id, owner, lower_tick, upper_tick, liquidity)
                    SELECT $1, id, owner, lower_tick, upper_tick, liquidity
                    FROM UNNEST ($2::BYTEA[], $3::BYTEA[], $4::INTEGER[], $5::INTEGER[], $6::NUMERIC[])
                    AS t(id, owner, lower_tick, upper_tick, liquidity)
                    ON CONFLICT (campaign_id, id)
                    DO UPDATE SET owner = EXCLUDED.owner, liquidity = EXCLUDED.liquidity",
                    &[
                        &updated_campaign.id,
                        &params.amm_pool.ids,
                        &params.amm_pool.owners,
                        &params.amm_pool.lower_ticks,
                        &params.amm_pool.upper_ticks,
                        &params.amm_pool.liquidities,
                    ],
                )
                .await
                .map_err(WriteDbError::Write)?;
        }

        if let Some(amm_pool) = updated_amm_pool {
            transaction
                .execute(
                    "INSERT INTO amm_pools(campaign_id, token0_decimals, token1_decimals, tick)
                    VALUES ($1, $2, $3, $4)
                    ON CONFLICT (campaign_id) DO UPDATE SET tick = EXCLUDED.tick",
                    &[
                        &updated_campaign.id,
                        &amm_pool.token0_decimals,
                        &amm_pool.token1_decimals,
                        &amm_pool.tick,
                    ],
                )
                .await
                .map_err(WriteDbError::Write)?;
        }

        transaction
            .execute(
                "UPDATE campaigns SET updated_at = $1 WHERE id = $2",
                &[&updated_campaign.updated_at, &updated_campaign.id],
            )
            .await
            .map_err(WriteDbError::Write)?;

        transaction.commit().await.map_err(WriteDbError::Commit)?;

        Ok(())
    }
}
