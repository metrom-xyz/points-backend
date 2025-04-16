use std::collections::HashMap;

use alloy::primitives::{Address, FixedBytes};
use metrom_commons::{
    db::{self, DbConnectError},
    types::amm_pool_id::AmmPoolId,
    utoipa::{UtoipaAddress, UtoipaAmmPoolId},
};
use serde::Serialize;
use tokio_postgres::types::Type;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "source")]
pub enum PointsSource {
    #[serde(rename_all = "camelCase")]
    Debt { collateral_address: UtoipaAddress },
    #[serde(rename_all = "camelCase")]
    StabilityPool { collateral_address: UtoipaAddress },
    #[serde(rename_all = "camelCase")]
    AmmPoolLiquidity { pool_id: UtoipaAmmPoolId },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PointsBreakdown {
    pub amount: f64,
    #[serde(flatten)]
    pub source: PointsSource,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Leaderboard {
    pub items: HashMap<UtoipaAddress, f64>,
    pub total_items: usize,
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
        brand: String,
        user: Address,
    ) -> anyhow::Result<Vec<PointsBreakdown>> {
        let rows = self.0
            .get()
            .await
            ?
            .query_typed(
                "SELECT
                    SUM(amount) AS points,
                    dt.collateral_address AS debt_collateral_address,
                    st.collateral_address AS stability_pool_collateral_address,
                    alt.pool_id AS amm_pool_id
                FROM campaigns c
                    JOIN distributions d ON c.chain_id = d.chain_id AND c.id = d.campaign_id
                    LEFT JOIN debt_targets dt ON c.chain_id = dt.chain_id AND c.id = dt.campaign_id
                    LEFT JOIN stability_pool_targets st ON c.chain_id = st.chain_id AND c.id = st.campaign_id
                    LEFT JOIN amm_pool_liquidity_targets alt ON c.chain_id = alt.chain_id AND c.id = alt.campaign_id
                WHERE c.brand = $1 AND d.account = $2
                GROUP BY
                    dt.collateral_address,
                    st.collateral_address,
                    alt.pool_id",
                &[(&brand, Type::VARCHAR), (&user.0, Type::BYTEA)],
            )
            .await
            ?;

        let mut breakdowns = vec![];
        for row in rows {
            let source = if let Some(address) =
                row.try_get::<_, Option<FixedBytes<20>>>("debt_collateral_address")?
            {
                PointsSource::Debt {
                    collateral_address: UtoipaAddress(Address(address)),
                }
            } else if let Some(address) =
                row.try_get::<_, Option<FixedBytes<20>>>("stability_pool_collateral_address")?
            {
                PointsSource::StabilityPool {
                    collateral_address: UtoipaAddress(Address(address)),
                }
            } else if let Some(pool_id) = row.try_get::<_, Option<AmmPoolId>>("amm_pool_id")? {
                PointsSource::AmmPoolLiquidity {
                    pool_id: UtoipaAmmPoolId(pool_id),
                }
            } else {
                anyhow::bail!("No source available ");
            };

            breakdowns.push(PointsBreakdown {
                amount: row.try_get("points")?,
                source,
            })
        }

        Ok(breakdowns)
    }

    pub async fn get_points_leaderboard(
        &self,
        brand: String,
        page_index: usize,
        page_size: usize,
        asc: bool,
    ) -> anyhow::Result<Leaderboard> {
        let offset = if page_index == 0 {
            0
        } else {
            (page_index - 1) * page_size
        };

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                &format!(
                    "SELECT 
                        d.account AS account,
                        SUM(d.amount) AS amount,
                        COUNT(*) OVER() AS total_items
                    FROM distributions d
                        JOIN campaigns c
                            ON d.chain_id = c.chain_id AND d.campaign_id = c.id
                    WHERE c.brand = $1
                    GROUP BY d.account
                    ORDER BY amount {}
                    OFFSET $2
                    LIMIT $3",
                    if asc { "ASC" } else { "DESC" }
                ),
                &[
                    (&brand, Type::VARCHAR),
                    (&(offset as i32), Type::INT4),
                    (&(page_size as i32), Type::INT4),
                ],
            )
            .await?;

        let total_items: i64 = if let Some(row) = rows.first() {
            row.try_get("total_items")?
        } else {
            0
        };

        let mut items = HashMap::<UtoipaAddress, f64>::new();
        for row in rows {
            items.insert(
                UtoipaAddress(Address(row.try_get("account")?)),
                row.try_get("amount")?,
            );
        }

        Ok(Leaderboard {
            items,
            total_items: total_items as usize,
        })
    }
}
