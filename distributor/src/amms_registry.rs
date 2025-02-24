use std::collections::HashMap;

use metrom_commons::clients::subgraph::SubgraphClientError;
use thiserror::Error;

use crate::subgraphs::amm::AmmSubgraphClient;

#[derive(Error, Debug)]
pub enum AmmsRegistryError {
    #[error("The brand {0} given for the client is invalid")]
    InvalidBrand(String),
}

#[derive(Default)]
pub struct AmmsRegistry {
    inner: HashMap<String, AmmSubgraphClient>,
}

impl AmmsRegistry {
    pub fn add(&mut self, brand: String, url: String) -> Result<(), SubgraphClientError> {
        self.inner
            .insert(brand.clone(), AmmSubgraphClient::new(url)?);

        Ok(())
    }

    pub fn try_get(&self, brand: &String) -> Result<&AmmSubgraphClient, AmmsRegistryError> {
        self.inner
            .get(brand)
            .ok_or(AmmsRegistryError::InvalidBrand(brand.clone()))
    }
}
