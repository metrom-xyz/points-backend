use utoipa::OpenApi;

pub mod points;

#[derive(OpenApi)]
#[openapi(
    paths(
        points::get_user_points,
        points::get_campaign_distributions,
        points::get_leaderboard
    ),
    tags((name = "v1", description = "V1 APIs"))
)]
pub struct ApiDoc;
