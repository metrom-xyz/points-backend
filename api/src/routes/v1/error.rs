use thiserror::Error;
use warp::reject::Reject;

use crate::db::ReadDbError;

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ApiError {
    #[error("Could not get points")]
    GetPoints(#[source] ReadDbError),
}

impl Reject for ApiError {}
