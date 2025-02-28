use std::{
    collections::{hash_map::Entry, BTreeMap, HashMap},
    fmt::Debug,
};

use alloy::primitives::{Address, FixedBytes, U256};
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::db::DbConnectError;
use thiserror::Error;
use tokio_postgres::types::Type;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    types::{
        campaign::{AmmPoolTarget, Campaign, CampaignTarget, CollateralTarget, PoolId},
        config::CampaignConfig,
        positions::{AmmPool, AmmPoolPosition, BasePosition},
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

#[cfg_attr(test, mockall::automock)]
impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }

    pub async fn store_campaigns(
        &self,
        chain_id: i32,
        brand: String,
        campaigns: Vec<CampaignConfig>,
    ) -> Result<u64, WriteDbError> {
        struct StoreCampaignsParams {
            chain_ids: Vec<i32>,
            brands: Vec<String>,
            ids: Vec<i32>,
            froms: Vec<NaiveDateTime>,
            tos: Vec<NaiveDateTime>,
        }

        struct StoreBaseTargetsParams {
            chain_ids: Vec<i32>,
            campaign_ids: Vec<i32>,
            addresses: Vec<FixedBytes<20>>,
        }

        struct StoreAmmPoolTargetsParams {
            chain_ids: Vec<i32>,
            campaign_ids: Vec<i32>,
            pool_ids: Vec<PoolId>,
        }

        struct StoreMultipliersParams {
            chain_ids: Vec<i32>,
            campaign_ids: Vec<i32>,
            interval_seconds: Vec<i32>,
            factors: Vec<f64>,
        }

        struct StoreParams {
            campaigns: StoreCampaignsParams,
            debt_targets: StoreBaseTargetsParams,
            stability_pool_targets: StoreBaseTargetsParams,
            amm_pool_targets: StoreAmmPoolTargetsParams,
            multipliers: StoreMultipliersParams,
        }

        let mut params = StoreParams {
            campaigns: StoreCampaignsParams {
                chain_ids: vec![],
                brands: vec![],
                ids: vec![],
                froms: vec![],
                tos: vec![],
            },
            debt_targets: StoreBaseTargetsParams {
                chain_ids: vec![],
                campaign_ids: vec![],
                addresses: vec![],
            },
            stability_pool_targets: StoreBaseTargetsParams {
                chain_ids: vec![],
                campaign_ids: vec![],
                addresses: vec![],
            },
            amm_pool_targets: StoreAmmPoolTargetsParams {
                chain_ids: vec![],
                campaign_ids: vec![],
                pool_ids: vec![],
            },
            multipliers: StoreMultipliersParams {
                chain_ids: vec![],
                campaign_ids: vec![],
                interval_seconds: vec![],
                factors: vec![],
            },
        };

        for campaign in campaigns.into_iter() {
            params.campaigns.chain_ids.push(chain_id);
            params.campaigns.brands.push(brand.clone());
            params.campaigns.ids.push(campaign.id);
            params.campaigns.froms.push(
                DateTime::from_timestamp(campaign.from, 0)
                    .unwrap()
                    .naive_utc(),
            );
            params.campaigns.tos.push(
                DateTime::from_timestamp(campaign.to, 0)
                    .unwrap()
                    .naive_utc(),
            );

            match campaign.target {
                CampaignTarget::Debt(target) => {
                    params.debt_targets.chain_ids.push(chain_id);
                    params.debt_targets.campaign_ids.push(campaign.id);
                    params.debt_targets.addresses.push(target.collateral.0);
                }
                CampaignTarget::StabilityPool(target) => {
                    params.stability_pool_targets.chain_ids.push(chain_id);
                    params.stability_pool_targets.campaign_ids.push(campaign.id);
                    params
                        .stability_pool_targets
                        .addresses
                        .push(target.collateral.0);
                }
                CampaignTarget::AmmPoolLiquidity(target) => {
                    params.amm_pool_targets.chain_ids.push(chain_id);
                    params.amm_pool_targets.campaign_ids.push(campaign.id);
                    params.amm_pool_targets.pool_ids.push(target.pool_id);
                }
            }

            for (interval_seconds, factor) in campaign.multipliers {
                params.multipliers.chain_ids.push(chain_id);
                params.multipliers.campaign_ids.push(campaign.id);
                params.multipliers.interval_seconds.push(interval_seconds);
                params.multipliers.factors.push(factor);
            }
        }

        let stored = self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO campaigns(chain_id, id, brand, \"from\", \"to\")
                SELECT chain_id, id, brand, \"from\", \"to\"
                FROM UNNEST($1::INTEGER[], $2::INTEGER[], $3::VARCHAR[], $4::TIMESTAMP[], $5::TIMESTAMP[])
                AS t(chain_id, id, brand, \"from\", \"to\")
                ON CONFLICT (chain_id, id) DO NOTHING",
                &[
                    &params.campaigns.chain_ids,
                    &params.campaigns.ids,
                    &params.campaigns.brands,
                    &params.campaigns.froms,
                    &params.campaigns.tos,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO debt_targets(chain_id, campaign_id, collateral_address)
                SELECT chain_id, id, collateral_address
                FROM UNNEST($1::INTEGER[], $2::INTEGER[], $3::BYTEA[])
                AS t(chain_id, id, collateral_address)
                ON CONFLICT (chain_id, campaign_id) DO NOTHING",
                &[
                    &params.debt_targets.chain_ids,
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
                "INSERT INTO stability_pool_targets(chain_id, campaign_id, collateral_address)
                SELECT chain_id, id, collateral_address
                FROM UNNEST($1::INTEGER[], $2::INTEGER[], $3::BYTEA[])
                AS t(chain_id, id, collateral_address)
                ON CONFLICT (chain_id, campaign_id) DO NOTHING",
                &[
                    &params.stability_pool_targets.chain_ids,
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
                "INSERT INTO amm_pool_targets(chain_id, campaign_id, pool_id)
                SELECT chain_id, id, pool_id
                FROM UNNEST($1::INTEGER[], $2::INTEGER[], $3::BYTEA[])
                AS t(chain_id, id, pool_id)
                ON CONFLICT (chain_id, campaign_id) DO NOTHING",
                &[
                    &params.amm_pool_targets.chain_ids,
                    &params.amm_pool_targets.campaign_ids,
                    &params.amm_pool_targets.pool_ids,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO multipliers(chain_id, campaign_id, interval_seconds, factor)
                SELECT chain_id, id, interval_seconds, factor
                FROM UNNEST($1::INTEGER[], $2::INTEGER[], $3::INTEGER[], $4::DOUBLE PRECISION[])
                AS t(chain_id, id, interval_seconds, factor)
                ON CONFLICT (chain_id, campaign_id, interval_seconds, factor) DO NOTHING",
                &[
                    &params.multipliers.chain_ids,
                    &params.multipliers.campaign_ids,
                    &params.multipliers.interval_seconds,
                    &params.multipliers.factors,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        Ok(stored)
    }

    pub async fn get_processable_campaigns(
        &self,
        chain_id: i32,
        brand: String,
        update_time: &NaiveDateTime,
    ) -> Result<Vec<Campaign>, GetProcessableCampaignError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT 
                    c.chain_id,
                    c.id,
                    c.from,
                    c.to,
                    c.updated_at,
                    dt.collateral_address AS debt_collateral_address,
                    st.collateral_address AS stability_pool_collateral_address,
                    at.pool_id AS amm_pool_id,
                    at.brand AS amm_brand,
                    m.interval_seconds as multiplier_interval_seconds,
                    m.factor as multiplier_factor
                FROM campaigns c
                    JOIN multiplier m ON c.id = m.campaign_id
                        AND c.chain_id = m.chain_id
                    LEFT JOIN debt_targets dt ON c.id = dt.campaign_id
                        AND c.chain_id = dt.chain_id
                    LEFT JOIN stability_pool_targets st ON c.id = st.campaign_id
                        AND c.chain_id = st.chain_id
                    LEFT JOIN amm_pool_targets at ON c.id = at.campaign_id
                        AND c.chain_id = at.chain_id
                WHERE c.chain_id = $1
                    AND c.brand = $2
                    AND c.from <= $3
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)",
                &[
                    (&chain_id, Type::INT4),
                    (&brand, Type::VARCHAR),
                    (&update_time, Type::TIMESTAMP),
                ],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id").map_err(ReadDbError::Extract)?;

            match campaigns.entry(id) {
                Entry::Occupied(mut entry) => {
                    let campaign: &mut Campaign = entry.get_mut();
                    campaign.multipliers.insert(
                        row.try_get("multiplier_interval_seconds")
                            .map_err(ReadDbError::Extract)?,
                        row.try_get("multiplier_factor")
                            .map_err(ReadDbError::Extract)?,
                    );
                }
                Entry::Vacant(entry) => {
                    let target = if let Some(address) = row
                        .try_get::<_, Option<FixedBytes<20>>>("debt_collateral_address")
                        .map_err(ReadDbError::Extract)?
                    {
                        CampaignTarget::Debt(CollateralTarget {
                            collateral: Address(address),
                        })
                    } else if let Some(address) = row
                        .try_get::<_, Option<FixedBytes<20>>>("stability_pool_collateral_address")
                        .map_err(ReadDbError::Extract)?
                    {
                        CampaignTarget::StabilityPool(CollateralTarget {
                            collateral: Address(address),
                        })
                    } else if let Some(pool_id) = row
                        .try_get::<_, Option<PoolId>>("amm_pool_id")
                        .map_err(ReadDbError::Extract)?
                    {
                        CampaignTarget::AmmPoolLiquidity(AmmPoolTarget {
                            brand: row.try_get("amm_brand").map_err(ReadDbError::Extract)?,
                            pool_id,
                        })
                    } else {
                        return Err(GetProcessableCampaignError::NoTarget(id));
                    };

                    let mut multipliers = BTreeMap::new();
                    multipliers.insert(
                        row.try_get("multiplier_interval_seconds")
                            .map_err(ReadDbError::Extract)?,
                        row.try_get("multiplier_factor")
                            .map_err(ReadDbError::Extract)?,
                    );

                    entry.insert(Campaign {
                        chain_id: row.try_get("chain_id").map_err(ReadDbError::Extract)?,
                        id,
                        from: row.try_get("from").map_err(ReadDbError::Extract)?,
                        to: row.try_get("to").map_err(ReadDbError::Extract)?,
                        updated_at: row.try_get("updated_at").map_err(ReadDbError::Extract)?,
                        target,
                        multipliers,
                    });
                }
            }
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn get_campaign_base_positions(
        &self,
        chain_id: i32,
        campaign_id: i32,
    ) -> Result<Vec<BasePosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    accrued_for_seconds,
                    last_accrued_at,
                    previously_accrued,
                    weight,
                    minimum_weight
                FROM debt_positions
                WHERE chain_id = $1
                    AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::INT4)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(BasePosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                accrued_for_seconds: row
                    .try_get("accrued_for_seconds")
                    .map_err(ReadDbError::Extract)?,
                last_accrued_at: row
                    .try_get("last_accrued_at")
                    .map_err(ReadDbError::Extract)?,
                previously_accrued: row
                    .try_get("previously_accrued")
                    .map_err(ReadDbError::Extract)?,
                weight: row.try_get("weight").map_err(ReadDbError::Extract)?,
                minimum_weight: row
                    .try_get("minimum_weight")
                    .map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_amm_pool_and_positions(
        &self,
        chain_id: i32,
        campaign_id: i32,
    ) -> Result<(AmmPool, Vec<AmmPoolPosition>), ReadDbError> {
        let row = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_one(
                "SELECT token0_decimals, token1_decimals, tick FROM amm_pools WHERE chain_id = $1 AND campaign_id = $2",
                &[&chain_id, &campaign_id],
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
                        accrued_for_seconds,
                        last_accrued_at,
                        previously_accrued,
                        usd_value,
                        minimum_usd_value,
                        lower_tick,
                        upper_tick,
                        liquidity
                    FROM amm_pool_positions
                    WHERE chain_id = $1
                        AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::INT4)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(AmmPoolPosition {
                base: BasePosition {
                    id: id.into(),
                    owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                    accrued_for_seconds: row
                        .try_get("accrued_for_seconds")
                        .map_err(ReadDbError::Extract)?,
                    last_accrued_at: row
                        .try_get("last_accrued_at")
                        .map_err(ReadDbError::Extract)?,
                    previously_accrued: row
                        .try_get("previously_accrued")
                        .map_err(ReadDbError::Extract)?,
                    weight: row.try_get("weight").map_err(ReadDbError::Extract)?,
                    minimum_weight: row
                        .try_get("minimum_weight")
                        .map_err(ReadDbError::Extract)?,
                },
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
        updated_base_positions: Vec<BasePosition>,
        updated_amm_pool_positions: Vec<AmmPoolPosition>,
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
                    "INSERT INTO distributions(chain_id, campaign_id, account, amount)
                    SELECT $1, $2, account, amount
                    FROM UNNEST($3::BYTEA[], $4::DOUBLE PRECISION[])
                    AS t(account, amount)
                    ON CONFLICT (chain_id, campaign_id, account)
                    DO UPDATE
                    SET amount = distributions.amount + EXCLUDED.amount",
                    &[
                        &updated_campaign.chain_id,
                        &updated_campaign.id,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .await
                .map_err(WriteDbError::Write)?;
        }

        struct UpdateBasePositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<FixedBytes<20>>,
            accrued_for_seconds: Vec<i32>,
            last_accrued_ats: Vec<NaiveDateTime>,
            weights: Vec<f64>,
            minimum_weights: Vec<f64>,
        }

        for chunk in updated_base_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = chunk.iter().fold(
                UpdateBasePositionsParams {
                    ids: vec![],
                    owners: vec![],
                    accrued_for_seconds: vec![],
                    last_accrued_ats: vec![],
                    weights: vec![],
                    minimum_weights: vec![],
                },
                |mut acc, position| {
                    acc.ids.push(&position.id);
                    acc.owners.push(position.owner.0);
                    acc.accrued_for_seconds.push(position.accrued_for_seconds);
                    acc.last_accrued_ats.push(position.last_accrued_at);
                    acc.weights.push(position.weight);
                    acc.minimum_weights.push(position.minimum_weight);

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO base_positions(
                        chain_id,
                        campaign_id,
                        id,
                        owner,
                        accrued_for_seconds,
                        last_accrued_at,
                        weight,
                        minimum_weight
                    )
                    SELECT
                        $1,
                        $2,
                        id,
                        owner,
                        accrued_for_seconds,
                        last_accrued_at,
                        weight,
                        minimum_weight
                    FROM UNNEST (
                        $3::BYTEA[],
                        $4::BYTEA[],
                        $5::INTEGER[],
                        $6::TIMESTAMP[],
                        $7::DOUBLE PRECISION[],
                        $8::DOUBLE PRECISION[]
                    )
                    AS t(
                        id,
                        owner,
                        accrued_for_seconds,
                        last_accrued_at,
                        weight,
                        minimum_weight
                    )
                    ON CONFLICT (chain_id, campaign_id, id)
                    DO UPDATE SET
                        owner = EXCLUDED.owner,
                        accrued_for_seconds = EXCLUDED.accrued_for_seconds,
                        last_accrued_at = EXCLUDED.last_accrued_at,
                        weight = EXCLUDED.weight,
                        minimum_weight = EXCLUDED.minimum_weight",
                    &[
                        &updated_campaign.chain_id,
                        &updated_campaign.id,
                        &params.ids,
                        &params.owners,
                        &params.accrued_for_seconds,
                        &params.last_accrued_ats,
                        &params.weights,
                        &params.minimum_weights,
                    ],
                )
                .await
                .map_err(WriteDbError::Write)?;
        }

        struct UpdateAmmPoolPositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<FixedBytes<20>>,
            accrued_for_seconds: Vec<i32>,
            last_accrued_ats: Vec<NaiveDateTime>,
            weights: Vec<f64>,
            minimum_weights: Vec<f64>,
            lower_ticks: Vec<i32>,
            upper_ticks: Vec<i32>,
            liquidities: Vec<U256>,
        }

        for chunk in updated_amm_pool_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = chunk.iter().fold(
                UpdateAmmPoolPositionsParams {
                    ids: vec![],
                    owners: vec![],
                    accrued_for_seconds: vec![],
                    last_accrued_ats: vec![],
                    weights: vec![],
                    minimum_weights: vec![],
                    lower_ticks: vec![],
                    upper_ticks: vec![],
                    liquidities: vec![],
                },
                |mut acc, position| {
                    acc.ids.push(&position.base.id);
                    acc.owners.push(position.base.owner.0);
                    acc.accrued_for_seconds
                        .push(position.base.accrued_for_seconds);
                    acc.last_accrued_ats.push(position.base.last_accrued_at);
                    acc.weights.push(position.base.weight);
                    acc.minimum_weights.push(position.base.minimum_weight);
                    acc.lower_ticks.push(position.lower_tick);
                    acc.upper_ticks.push(position.upper_tick);
                    acc.liquidities.push(position.liquidity);

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO amm_pool_positions(
                        chain_id,
                        campaign_id,
                        id,
                        owner,
                        accrued_for_seconds,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        lower_tick,
                        upper_tick,
                        liquidity,
                    )
                    SELECT
                        $1,
                        $2,
                        id,
                        owner,
                        accrued_for_seconds,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        lower_tick,
                        upper_tick,
                        liquidity
                    FROM UNNEST (
                        $3::BYTEA[],
                        $4::BYTEA[],
                        $5::INTEGER[],
                        $6::TIMESTAMP[],
                        $7::DOUBLE PRECISION[],
                        $8::DOUBLE PRECISION[],
                        $9::INTEGER[],
                        $10::INTEGER[],
                        $11::NUMERIC[]
                    )
                    AS t(
                        id,
                        owner,
                        accrued_for_seconds,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        lower_tick,
                        upper_tick,
                        liquidity
                    )
                    ON CONFLICT (chain_id, campaign_id, id)
                    DO UPDATE SET
                        owner = EXCLUDED.owner,
                        liquidity = EXCLUDED.liquidity,
                        accrued_for_seconds = EXCLUDED.accrued_for_seconds,
                        last_accrued_at = EXCLUDED.last_accrued_at,
                        weight = EXCLUDED.weight,
                        minimum_weight = EXCLUDED.minimum_weight",
                    &[
                        &updated_campaign.chain_id,
                        &updated_campaign.id,
                        &params.ids,
                        &params.owners,
                        &params.accrued_for_seconds,
                        &params.last_accrued_ats,
                        &params.weights,
                        &params.minimum_weights,
                        &params.lower_ticks,
                        &params.upper_ticks,
                        &params.liquidities,
                    ],
                )
                .await
                .map_err(WriteDbError::Write)?;
        }

        if let Some(amm_pool) = updated_amm_pool {
            transaction
                .execute(
                    "INSERT INTO amm_pools(chain_id, campaign_id, token0_decimals, token1_decimals, tick)
                    VALUES ($1, $2, $3, $4, $5)
                    ON CONFLICT (chain_id, campaign_id) DO UPDATE SET tick = EXCLUDED.tick",
                    &[
                        &updated_campaign.chain_id,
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
                "UPDATE campaigns SET updated_at = $1 WHERE chain_id = $2 AND id = $3",
                &[
                    &updated_campaign.updated_at,
                    &updated_campaign.chain_id,
                    &updated_campaign.id,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        transaction.commit().await.map_err(WriteDbError::Commit)?;

        Ok(())
    }
}
