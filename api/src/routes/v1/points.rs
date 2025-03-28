use std::sync::Arc;

use alloy::primitives::Address;
use metrom_commons::unwrap_or_api_error;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::db::{Db, PointsBreakdown};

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
        (status = 200, description = "The amount of points the user has accrued alonng with a sources breakdown.", body = Response)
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
