use std::sync::Arc;

use alloy::primitives::Address;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::{
    db::{Db, PointsBreakdown},
    routes::v1::error::ApiError,
};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub breakdown: Vec<PointsBreakdown>,
    pub total: f64,
}

/// Gets a points breakdown.
///
/// Gets a points breakdown for a user on a chain and a brand.
#[utoipa::path(
    get,
    path = "/{chainId}/{brand}/points/{user}",
    tag = "Points",
    params(
        ("chainId" = i32, Path, description = "The targeted chain id."),
        ("brand" = String, Path, description = "The targeted Liquity v2 brand."),
        ("user" = String, Path, description = "The address of the user for which to fetch the points amount."),
    ),
    responses(
        (status = 200, description = "The amount of points the user has accrued.", body = Response)
    )
)]
pub async fn get_points(
    db: Arc<Db>,
    chain_id: i32,
    brand: String,
    user: Address,
) -> Result<impl Reply, Rejection> {
    let breakdown = db
        .get_points_breakdown(chain_id, brand, user)
        .await
        .map_err(|err| warp::reject::custom(ApiError::GetPoints(err)))?;

    let total = breakdown
        .iter()
        .fold(0.0, |total, item| total + item.amount);

    Ok(warp::reply::json(&Response { breakdown, total }))
}
