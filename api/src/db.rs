use alloy::primitives::Address;
use metrom_commons::db::{self, DbConnectError};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ReadDbError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not deserialize the entities fetched from the database")]
    Deserialize(#[source] tokio_postgres::Error),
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

    pub async fn get_points(&self, user: Address) -> Result<f64, ReadDbError> {
        self.0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_one(
                "SELECT SUM(amount) AS points FROM distributions WHERE account = $1",
                &[&user.0],
            )
            .await
            .map_err(ReadDbError::Fetch)?
            .try_get("points")
            .map_err(ReadDbError::Deserialize)
    }
}
