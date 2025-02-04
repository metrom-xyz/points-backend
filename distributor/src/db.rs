use std::{collections::HashMap, fmt::Debug};

use alloy::primitives::{Address, FixedBytes};
use chrono::NaiveDateTime;
use metrom_commons::db::DbConnectError;
use thiserror::Error;
use tokio_postgres::types::Type;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    types::{Campaign, CampaignType, DebtPosition},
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
        struct Params {
            ids: Vec<i32>,
            types: Vec<CampaignType>,
            froms: Vec<NaiveDateTime>,
            tos: Vec<NaiveDateTime>,
            collateral_addresses: Vec<FixedBytes<20>>,
            multipliers: Vec<f64>,
            interval_seconds: Vec<i32>,
        }

        let mut params = Params {
            ids: vec![],
            types: vec![],
            froms: vec![],
            tos: vec![],
            collateral_addresses: vec![],
            multipliers: vec![],
            interval_seconds: vec![],
        };

        for campaign in campaigns.into_iter() {
            params.ids.push(campaign.id);
            params.types.push(campaign.r#type);
            params.froms.push(campaign.from);
            params.tos.push(campaign.to);
            params.collateral_addresses.push(campaign.collateral.0);
            params.multipliers.push(campaign.multiplier);
            params.interval_seconds.push(campaign.interval_seconds);
        }

        self.0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO campaigns(
                    id,
                    \"type\",
                    \"from\",
                    \"to\",
                    collateral_address,
                    multiplier,
                    interval_seconds
                )
                SELECT 
                    id,
                    \"type\",
                    \"from\",
                    \"to\",
                    collateral_address,
                    multiplier,
                    interval_seconds
                FROM UNNEST(
                    $1::INTEGER[],
                    $2::INTEGER[],
                    $3::TIMESTAMP[],
                    $4::TIMESTAMP[],
                    $5::BYTEA[],
                    $6::DOUBLE PRECISION[],
                    $7::INTEGER[]
                ) AS t(
                    id,
                    \"type\",
                    \"from\",
                    \"to\",
                    collateral_address,
                    multiplier,
                    interval_seconds
                )
                ON CONFLICT (id) DO NOTHING",
                &[
                    &params.ids,
                    &params.types,
                    &params.froms,
                    &params.tos,
                    &params.collateral_addresses,
                    &params.multipliers,
                    &params.interval_seconds,
                ],
            )
            .await
            .map_err(WriteDbError::Write)
    }

    pub async fn get_processable_campaigns(
        &self,
        update_time: &NaiveDateTime,
    ) -> Result<Vec<Campaign>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT 
                    c.id,
                    c.type,
                    c.from,
                    c.to,
                    c.collateral_address,
                    c.multiplier,
                    c.interval_seconds,
                    c.updated_at
                FROM campaigns c
                WHERE c.from <= $1
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)",
                &[(&update_time, Type::TIMESTAMP)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut campaigns = vec![];
        for row in rows.into_iter() {
            campaigns.push(Campaign {
                id: row.try_get("id").map_err(ReadDbError::Extract)?,
                r#type: row.try_get("type").map_err(ReadDbError::Extract)?,
                from: row.try_get("from").map_err(ReadDbError::Extract)?,
                to: row.try_get("to").map_err(ReadDbError::Extract)?,
                collateral: Address(
                    row.try_get("collateral_address")
                        .map_err(ReadDbError::Extract)?,
                ),
                multiplier: row.try_get("multiplier").map_err(ReadDbError::Extract)?,
                interval_seconds: row
                    .try_get("interval_seconds")
                    .map_err(ReadDbError::Extract)?,
                updated_at: row.try_get("updated_at").map_err(ReadDbError::Extract)?,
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

    pub async fn save_processed_campaign(
        &self,
        updated_campaign: Campaign,
        updated_positions: Vec<DebtPosition>,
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

        struct UpdatePositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<FixedBytes<20>>,
            debts: Vec<f64>,
        }

        for chunk in updated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = chunk.iter().fold(
                UpdatePositionsParams {
                    ids: vec![],
                    owners: vec![],
                    debts: vec![],
                },
                |mut acc, update| {
                    acc.ids.push(&update.id);
                    acc.owners.push(update.owner.0);
                    acc.debts.push(update.debt);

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
                        &params.ids,
                        &params.owners,
                        &params.debts,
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
