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
    #[serde(rename_all = "camelCase")]
    LiquidityLand,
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
pub struct LeaderboardItem {
    pub account: UtoipaAddress,
    pub weight: f64,
    pub position: i64,
    pub distributed: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Leaderboard {
    pub items: Vec<LeaderboardItem>,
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

    pub async fn get_user_distribution_breakdown(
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
                    llt.endpoint AS liquidity_land_endpoint
                FROM campaigns c
                    JOIN distributions d ON c.chain_id = d.chain_id AND c.id = d.campaign_id
                    LEFT JOIN debt_targets dt ON c.chain_id = dt.chain_id AND c.id = dt.campaign_id
                    LEFT JOIN stability_pool_targets st ON c.chain_id = st.chain_id AND c.id = st.campaign_id
                    LEFT JOIN amm_pool_liquidity_targets alt ON c.chain_id = alt.chain_id AND c.id = alt.campaign_id
                    LEFT JOIN liquidity_land_targets llt ON c.chain_id = llt.chain_id AND c.id = llt.campaign_id
                WHERE c.brand = $1 AND d.account = $2
                GROUP BY
                    dt.collateral_address,
                    st.collateral_address,
                    alt.pool_id,
                    llt.endpoint",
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
            } else if row
                .try_get::<_, Option<String>>("liquidity_land_endpoint")?
                .is_some()
            {
                PointsSource::LiquidityLand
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

    pub async fn get_campaign_distributions(
        &self,
        brand: String,
        ids: &[i32],
    ) -> anyhow::Result<HashMap<UtoipaAddress, f64>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT d.account, SUM(d.amount) AS points
                FROM campaigns c
                    JOIN distributions d ON c.chain_id = d.chain_id AND c.id = d.campaign_id
                WHERE c.brand = $1 AND c.id IN (SELECT UNNEST($2::INTEGER[]))
                GROUP BY d.account",
                &[(&brand, Type::VARCHAR), (&ids, Type::INT4_ARRAY)],
            )
            .await?;

        let mut distributions: HashMap<UtoipaAddress, f64> = HashMap::new();
        for row in rows {
            distributions.insert(
                Address(row.try_get("account")?).into(),
                row.try_get("points")?,
            );
        }

        Ok(distributions)
    }

    pub async fn get_points_leaderboard(
        &self,
        brand: String,
        page_index: usize,
        page_size: usize,
        account: Option<Address>,
    ) -> anyhow::Result<Leaderboard> {
        let from_rank = if page_index == 0 {
            0i32
        } else {
            ((page_index - 1) * page_size) as i32
        };
        let to_rank = from_rank + (page_size as i32);

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "WITH valid_distributions AS (
                        SELECT d.account, d.amount
                        FROM distributions d
                        JOIN campaigns c ON c.chain_id = d.chain_id AND c.id = d.campaign_id
                        WHERE c.brand = $1
                    ),
                    total_points AS (SELECT SUM(amount) AS total_amount FROM valid_distributions),
                    aggregated_distributions AS (
                        SELECT account, SUM(amount) AS total_amount
                        FROM valid_distributions
                        GROUP BY account
                    ),
                    ranked_distributions AS (
                        SELECT
                            ad.account,
                            ad.total_amount AS amount,
                            (ad.total_amount / tp.total_amount) AS weight,
                            ROW_NUMBER() OVER (ORDER BY ad.total_amount DESC) AS rank
                        FROM aggregated_distributions ad, total_points tp
                    )
                    SELECT
                        (SELECT COUNT(*) FROM ranked_distributions) AS total_items,
                        account,
                        amount,
                        weight,
                        rank
                    FROM ranked_distributions rd
                    WHERE (rd.rank > $2 AND rd.rank <= $3)
                        OR (rd.account = $4 AND $4 IS NOT NULL)
                    ORDER BY rd.rank",
                &[
                    (&brand, Type::VARCHAR),
                    (&from_rank, Type::INT4),
                    (&to_rank, Type::INT4),
                    (&account.map(|account| account.0), Type::BYTEA),
                ],
            )
            .await?;

        if rows.is_empty() {
            return Ok(Leaderboard {
                items: vec![],
                total_items: 0,
            });
        }

        let total_items: i64 = rows.first().unwrap().try_get("total_items")?;

        let mut items = vec![];
        for row in rows.into_iter() {
            items.push(LeaderboardItem {
                account: Address(row.try_get("account")?).into(),
                weight: row.try_get("weight")?,
                position: row.try_get("rank")?,
                distributed: row.try_get("amount")?,
            });
        }

        Ok(Leaderboard {
            total_items: total_items as usize,
            items,
        })
    }
}
