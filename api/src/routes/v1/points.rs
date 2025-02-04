use std::sync::Arc;

use alloy::primitives::Address;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::{db::Db, routes::v1::error::ApiError};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub points: f64,
}

/// Gets how many points a user has accrued.
///
/// Gets how many points a user has accrued.
#[utoipa::path(
    get,
    path = "/points/{user}",
    tag = "Points",
    params(
        ("user" = String, Path, description = "The address of the user for which to fetch the points amount."),
    ),
    responses(
        (status = 200, description = "The amount of points the user has accrued.", body = Response)
    )
)]
pub async fn get_points(db: Arc<Db>, user: Address) -> Result<impl Reply, Rejection> {
    Ok(warp::reply::json(&Response {
        points: db
            .get_points(user)
            .await
            .map_err(|err| warp::reject::custom(ApiError::GetPoints(err)))?,
    }))
}
