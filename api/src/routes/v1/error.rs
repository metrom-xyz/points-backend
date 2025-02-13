use thiserror::Error;
use warp::reject::Reject;

use crate::db::GetPointsBreakdownError;

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ApiError {
    #[error("Could not get points")]
    GetPoints(#[source] GetPointsBreakdownError),
}

impl Reject for ApiError {}
