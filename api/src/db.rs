use alloy::primitives::{Address, FixedBytes};
use metrom_commons::db::{self, DbConnectError};
use serde::Serialize;
use thiserror::Error;
use tokio_postgres::types::Type;
use utoipa::ToSchema;

use crate::types::UtoipaAddress;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "source")]
pub enum PointsSource {
    #[serde(rename_all = "camelCase")]
    Debt { collateral_address: UtoipaAddress },
    #[serde(rename_all = "camelCase")]
    StabilityPool { collateral_address: UtoipaAddress },
    #[serde(rename_all = "camelCase")]
    AmmPoolLiquidity { pool_address: UtoipaAddress },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PointsBreakdown {
    pub amount: f64,
    #[serde(flatten)]
    pub source: PointsSource,
}

#[derive(Error, Debug)]
pub enum ReadDbError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not deserialize the entities fetched from the database")]
    Deserialize(#[source] tokio_postgres::Error),
}

#[derive(Error, Debug)]
pub enum GetPointsBreakdownError {
    #[error("Could not extract the source of the points assignment")]
    NoSource,
    #[error(transparent)]
    Other(#[from] ReadDbError),
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }

    pub async fn get_points_breakdown(
        &self,
        chain_id: i32,
        brand: String,
        user: Address,
    ) -> Result<Vec<PointsBreakdown>, GetPointsBreakdownError> {
        let rows = self.0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    SUM(amount) AS points,
                    dt.collateral_address AS debt_collateral_address,
                    st.collateral_address AS stability_pool_collateral_address,
                    at.pool_address AS amm_pool_address
                FROM campaigns c
                    JOIN distributions d ON c.chain_id = d.chain_id AND c.id = d.campaign_id
                    LEFT JOIN debt_targets dt ON c.chain_id = dt.chain_id AND c.id = dt.campaign_id
                    LEFT JOIN stability_pool_targets st ON c.chain_id = st.chain_id AND c.id = st.campaign_id
                    LEFT JOIN amm_pool_targets at ON c.chain_id = at.chain_id AND c.id = at.campaign_id
                WHERE c.chain_id = $1
                    AND c.brand = $2
                    AND d.account = $3
                GROUP BY
                    dt.collateral_address,
                    st.collateral_address,
                    at.pool_address",
                &[(&chain_id, Type::INT4), (&brand, Type::VARCHAR), (&user.0, Type::BYTEA)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut breakdowns = vec![];
        for row in rows {
            let source = if let Some(address) = row
                .try_get::<_, Option<FixedBytes<20>>>("debt_collateral_address")
                .map_err(ReadDbError::Deserialize)?
            {
                PointsSource::Debt {
                    collateral_address: UtoipaAddress(Address(address)),
                }
            } else if let Some(address) = row
                .try_get::<_, Option<FixedBytes<20>>>("stability_pool_collateral_address")
                .map_err(ReadDbError::Deserialize)?
            {
                PointsSource::StabilityPool {
                    collateral_address: UtoipaAddress(Address(address)),
                }
            } else if let Some(address) = row
                .try_get::<_, Option<FixedBytes<20>>>("amm_pool_address")
                .map_err(ReadDbError::Deserialize)?
            {
                PointsSource::AmmPoolLiquidity {
                    pool_address: UtoipaAddress(Address(address)),
                }
            } else {
                return Err(GetPointsBreakdownError::NoSource);
            };

            breakdowns.push(PointsBreakdown {
                amount: row.try_get("points").map_err(ReadDbError::Deserialize)?,
                source,
            })
        }

        Ok(breakdowns)
    }
}
