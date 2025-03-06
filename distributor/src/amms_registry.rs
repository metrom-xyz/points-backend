use std::collections::HashMap;

use metrom_commons::types::amm::Amm;
use thiserror::Error;

use crate::subgraphs::amms::AmmSubgraphClient;

#[derive(Error, Debug)]
pub enum AmmsRegistryError {
    #[error("The dex {0} is not supported")]
    UnsupportedDex(String),
    #[error("The AMM {0} is not supported")]
    UnsupportedAmm(Amm),
}

#[derive(Default)]
pub struct AmmsRegistry {
    inner: HashMap<String, HashMap<Amm, Box<dyn AmmSubgraphClient>>>,
}

impl AmmsRegistry {
    pub fn add(
        &mut self,
        dex: String,
        amm: Amm,
        client: Box<dyn AmmSubgraphClient>,
    ) -> Result<(), AmmsRegistryError> {
        match amm {
            Amm::Croc => {}
            Amm::ConcentratedLiquidityV3 | Amm::StableSwap => {
                return Err(AmmsRegistryError::UnsupportedAmm(amm))
            }
        };

        self.inner
            .entry(dex.clone())
            .or_default()
            .insert(amm, client);

        Ok(())
    }

    pub fn try_get(
        &self,
        dex: &String,
        amm: Amm,
    ) -> Result<&dyn AmmSubgraphClient, AmmsRegistryError> {
        self.inner
            .get(dex)
            .ok_or(AmmsRegistryError::UnsupportedDex(dex.clone()))?
            .get(&amm)
            .ok_or(AmmsRegistryError::UnsupportedAmm(amm))
            .map(|b| b.as_ref())
    }
}
