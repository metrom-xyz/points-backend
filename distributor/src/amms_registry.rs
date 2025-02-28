use std::collections::HashMap;

use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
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
    pub fn add(&mut self, brand: String, amm_subgraph_client: AmmSubgraphClient) {
        self.inner.insert(brand.clone(), amm_subgraph_client);
    }

    pub fn try_get(&self, brand: &String) -> Result<&AmmSubgraphClient, AmmsRegistryError> {
        self.inner
            .get(brand)
            .ok_or(AmmsRegistryError::InvalidBrand(brand.clone()))
    }
}
