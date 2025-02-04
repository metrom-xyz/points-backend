use utoipa::OpenApi;

pub mod error;
pub mod points;

#[derive(OpenApi)]
#[openapi(
    paths(points::get_points),
    tags((name = "v1", description = "V1 APIs"))
)]
pub struct ApiDoc;
