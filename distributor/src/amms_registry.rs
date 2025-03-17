use std::collections::HashMap;

use metrom_commons::types::amm::Amm;
use thiserror::Error;

use crate::subgraphs::amms::{
    ConcentratedLiquidityAmmSubgraphClient, FullRangeLiquidityAmmSubgraphClient,
    SwapsAmmSubgraphClient,
};

#[derive(Error, Debug)]
pub enum AmmsRegistryError {
    #[error("The dex {0} is not supported")]
    UnsupportedDex(String),
    #[error("The AMM {0} is not supported")]
    UnsupportedAmm(Amm),
}

#[derive(Default)]
pub struct AmmsRegistry {
    concentrated: HashMap<String, HashMap<Amm, Box<dyn ConcentratedLiquidityAmmSubgraphClient>>>,
    full_range: HashMap<String, HashMap<Amm, Box<dyn FullRangeLiquidityAmmSubgraphClient>>>,
    swaps: HashMap<String, HashMap<Amm, Box<dyn SwapsAmmSubgraphClient>>>,
}

impl AmmsRegistry {
    pub fn add_concentrated(
        &mut self,
        dex: String,
        amm: Amm,
        client: Box<dyn ConcentratedLiquidityAmmSubgraphClient>,
    ) {
        self.concentrated
            .entry(dex.clone())
            .or_default()
            .insert(amm, client);
    }

    pub fn add_full_range(
        &mut self,
        dex: String,
        amm: Amm,
        client: Box<dyn FullRangeLiquidityAmmSubgraphClient>,
    ) {
        self.full_range
            .entry(dex.clone())
            .or_default()
            .insert(amm, client);
    }

    pub fn add_swaps(&mut self, dex: String, amm: Amm, client: Box<dyn SwapsAmmSubgraphClient>) {
        self.swaps
            .entry(dex.clone())
            .or_default()
            .insert(amm, client);
    }

    pub fn try_get_concentrated(
        &self,
        dex: &String,
        amm: Amm,
    ) -> Result<&dyn ConcentratedLiquidityAmmSubgraphClient, AmmsRegistryError> {
        self.concentrated
            .get(dex)
            .ok_or(AmmsRegistryError::UnsupportedDex(dex.clone()))?
            .get(&amm)
            .ok_or(AmmsRegistryError::UnsupportedAmm(amm))
            .map(|b| b.as_ref())
    }

    pub fn try_get_full_range(
        &self,
        dex: &String,
        amm: Amm,
    ) -> Result<&dyn FullRangeLiquidityAmmSubgraphClient, AmmsRegistryError> {
        self.full_range
            .get(dex)
            .ok_or(AmmsRegistryError::UnsupportedDex(dex.clone()))?
            .get(&amm)
            .ok_or(AmmsRegistryError::UnsupportedAmm(amm))
            .map(|b| b.as_ref())
    }

    pub fn try_get_swaps(
        &self,
        dex: &String,
        amm: Amm,
    ) -> Result<&dyn SwapsAmmSubgraphClient, AmmsRegistryError> {
        self.swaps
            .get(dex)
            .ok_or(AmmsRegistryError::UnsupportedDex(dex.clone()))?
            .get(&amm)
            .ok_or(AmmsRegistryError::UnsupportedAmm(amm))
            .map(|b| b.as_ref())
    }
}
