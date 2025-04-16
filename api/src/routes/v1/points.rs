use std::sync::Arc;

use alloy::primitives::Address;
use metrom_commons::{api_error, unwrap_or_api_error};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::db::{Db, Leaderboard, PointsBreakdown};

const MAX_PAGE_SIZE: usize = 20;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub breakdown: Vec<PointsBreakdown>,
    pub total: f64,
}

/// Gets a points breakdown.
///
/// Gets a points breakdown for a user.
#[utoipa::path(
    get,
    path = "/points/{user}",
    tag = "Points",
    params(
        ("user" = String, Path, description = "The address of the user for which to fetch the points amount."),
    ),
    responses(
        (status = 200, description = "The amount of points the user has accrued along with a sources breakdown.", body = Response)
    )
)]
pub async fn get_points(
    db: Arc<Db>,
    brand: String,
    user: Address,
) -> Result<impl Reply, Rejection> {
    let breakdown = unwrap_or_api_error!(
        db.get_points_breakdown(brand.clone(), user).await,
        "Could not get points breakdown for brand {brand} and user {user}"
    );

    let total = breakdown
        .iter()
        .fold(0.0, |total, item| total + item.amount);

    Ok(warp::reply::json(&Response { breakdown, total }))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetLeaderboardQuery {
    /// The page index.
    pub page: usize,
    /// The page size.
    pub page_size: usize,
    /// Enables sorting in ascending order.
    pub asc: Option<bool>,
}

/// Paginated leaderboard.
///
/// Gets a paginated points leaderboard.
#[utoipa::path(
    get,
    path = "/points/leaderboard",
    tag = "Points",
    params(GetLeaderboardQuery),
    responses(
        (status = 200, description = "The leaderboard.", body = Leaderboard)
    )
)]
pub async fn get_leaderboard(
    db: Arc<Db>,
    brand: String,
    query: GetLeaderboardQuery,
) -> Result<impl Reply, Rejection> {
    if query.page_size > MAX_PAGE_SIZE {
        api_error!(
            "{} exceeds the maximum allowed page size ({})",
            query.page_size,
            MAX_PAGE_SIZE
        );
    }

    let response = unwrap_or_api_error!(
        db.get_points_leaderboard(
            brand.clone(),
            query.page,
            query.page_size,
            query.asc.unwrap_or_default()
        )
        .await,
        "Could not get points leaderboard for brand {} at page {} with size {} in {} order",
        brand,
        query.page,
        query.page_size,
        if query.asc.is_some_and(|asc| asc) {
            "asc"
        } else {
            "desc"
        }
    );

    Ok(warp::reply::json(&response))
}
