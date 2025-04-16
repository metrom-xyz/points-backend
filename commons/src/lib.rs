use std::{fmt::Display, str::FromStr};

use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AmmLiquidityType {
    FullRange,
    Concentrated,
    Mixed,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SupportedAmm {
    Croc,
    Curve,
    Nuri,
}

impl SupportedAmm {
    pub fn liquidity_type(&self) -> AmmLiquidityType {
        match self {
            Self::Croc => AmmLiquidityType::Concentrated,
            Self::Curve => AmmLiquidityType::FullRange,
            Self::Nuri => AmmLiquidityType::Mixed,
        }
    }
}

impl FromStr for SupportedAmm {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "croc" => Ok(Self::Croc),
            "curve" => Ok(Self::Curve),
            "nuri" => Ok(Self::Nuri),
            _ => anyhow::bail!("String {value} cannot be converted to a valid AMM"),
        }
    }
}

impl Display for SupportedAmm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SupportedAmm::Croc => write!(f, "croc"),
            SupportedAmm::Curve => write!(f, "curve"),
            SupportedAmm::Nuri => write!(f, "nuri"),
        }
    }
}

impl<'a> FromSql<'a> for SupportedAmm {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<String as FromSql>::from_sql(ty, raw)?.parse()?)
    }

    postgres_types::accepts!(VARCHAR);
}

impl ToSql for SupportedAmm {
    fn to_sql(
        &self,
        ty: &postgres_types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        self.to_string().to_sql(ty, out)
    }

    postgres_types::accepts!(VARCHAR);

    postgres_types::to_sql_checked!();
}
