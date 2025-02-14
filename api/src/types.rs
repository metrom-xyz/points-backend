use std::net::IpAddr;

use alloy::primitives::Address;
use serde::{Deserialize, Serialize};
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
pub struct Config {
    pub db: DbConfig,
    pub host: IpAddr,
    pub port: u16,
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
