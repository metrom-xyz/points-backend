use std::net::IpAddr;

use alloy::primitives::{Address, B256};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio_postgres::types::{FromSql, ToSql};
use utoipa::{
    openapi::{schema::SchemaType, Object, RefOr, Schema, Type},
    PartialSchema, ToSchema,
};

pub const ADDRESS_PATTERN: &str = "^0x[a-fA-F0-9]{40}$";

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BrandConfig {
    pub name: String,
    pub slug: String,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub host: IpAddr,
    pub port: u16,
    pub brand: BrandConfig,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct UtoipaAddress(pub Address);

impl From<Address> for UtoipaAddress {
    fn from(value: Address) -> Self {
        Self(value)
    }
}

impl PartialSchema for UtoipaAddress {
    fn schema() -> RefOr<Schema> {
        Object::builder()
            .schema_type(SchemaType::Type(Type::String))
            .pattern(Some(ADDRESS_PATTERN))
            .description(Some("An Ethereum address"))
            .examples(["0x0000000000000000000000000000000000000000"])
            .into()
    }
}

impl ToSchema for UtoipaAddress {
    fn name() -> std::borrow::Cow<'static, str> {
        "Ethereum address".into()
    }
}

// TODO: this is also present in the distributor package,
// consider having a commons package
#[derive(Debug, Serialize, Deserialize, Copy, Clone, Eq, PartialEq, Hash)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type", content = "value")]
pub enum PoolId {
    Address(Address),
    B256(B256),
}

#[derive(Error, Debug)]
pub enum PoolIdFromSql {
    #[error("Invalid bytes length {0} for pool id, expected 20 or 32")]
    InvalidBytesLength(usize),
}

impl<'a> FromSql<'a> for PoolId {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let bytes = <Vec<u8> as FromSql>::from_sql(ty, raw)?;
        match bytes.len() {
            20 => Ok(Self::Address(Address(bytes[..20].try_into().unwrap()))),
            32 => Ok(Self::B256(bytes[..32].try_into().unwrap())),
            length => Err(PoolIdFromSql::InvalidBytesLength(length).into()),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);
}

impl ToSql for PoolId {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        match self {
            Self::Address(value) => value.to_sql(ty, out),
            Self::B256(value) => value.to_sql(ty, out),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);

    tokio_postgres::types::to_sql_checked!();
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct UtoipaPoolId(pub PoolId);

impl From<PoolId> for UtoipaPoolId {
    fn from(value: PoolId) -> Self {
        Self(value)
    }
}

impl PartialSchema for UtoipaPoolId {
    fn schema() -> RefOr<Schema> {
        Object::builder()
            .schema_type(SchemaType::Type(Type::String))
            .pattern(Some(ADDRESS_PATTERN))
            .description(Some("A pool address"))
            .examples(["0x0000000000000000000000000000000000000000"])
            .into()
    }
}

impl ToSchema for UtoipaPoolId {
    fn name() -> std::borrow::Cow<'static, str> {
        "Pool id".into()
    }
}
