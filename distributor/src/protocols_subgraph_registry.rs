use std::collections::HashMap;

use anyhow::Context;
use commons::SupportedAmm;
use metrom_commons::types::address::Address;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraphs::{
        amms::{
            ConcentratedLiquidityAmmSubgraphClientExt, FullRangeLiquidityAmmSubgraphClientExt,
            MixedLiquidityAmmSubgraphClientExt, SwapsAmmSubgraphClient, croc::CrocSubgraphClient,
            curve_pool::CurvePoolSubgraphClient, curve_swaps::CurveSwapsSubgraphClient,
            nuri::NuriSubgraphClient, uniswap_v3::UniswapV3SubgraphClient,
            velodrome::VelodromeSubgraphClient,
        },
        gmx_v1::GmxV1SubgraphClient,
    },
    types::config::LiquidityLandConfig,
};

#[cfg_attr(test, mockall_double::double)]
use crate::subgraphs::liquity_v2::LiquityV2SubgraphClient;

#[derive(Default)]
pub struct ProtocolsSubgraphRegistry {
    concentrated_liquidity_amms:
        HashMap<String, Box<dyn ConcentratedLiquidityAmmSubgraphClientExt>>,
    full_range_liquidity_amms: HashMap<String, Box<dyn FullRangeLiquidityAmmSubgraphClientExt>>,
    mixed_liquidity_amms: HashMap<String, Box<dyn MixedLiquidityAmmSubgraphClientExt>>,
    swap_amms: HashMap<i32, HashMap<Address, Box<dyn SwapsAmmSubgraphClient>>>,
    pub liquity_v2s: HashMap<String, LiquityV2SubgraphClient>,
    gmx_v1s: HashMap<String, GmxV1SubgraphClient>,
}

impl ProtocolsSubgraphRegistry {
    pub fn add_amm_liquidity(
        &mut self,
        dex: String,
        amm: SupportedAmm,
        url: String,
    ) -> anyhow::Result<()> {
        match amm {
            SupportedAmm::Croc => {
                self.concentrated_liquidity_amms
                    .insert(dex.clone(), Box::new(CrocSubgraphClient::new(dex, url)?));
            }
            SupportedAmm::UniswapV3 => {
                self.concentrated_liquidity_amms.insert(
                    dex.clone(),
                    Box::new(UniswapV3SubgraphClient::new(dex, url)?),
                );
            }
            SupportedAmm::Curve => {
                self.full_range_liquidity_amms.insert(
                    dex.clone(),
                    Box::new(CurvePoolSubgraphClient::new(url.clone())?),
                );
            }
            SupportedAmm::Nuri => {
                self.mixed_liquidity_amms.insert(
                    dex.clone(),
                    Box::new(NuriSubgraphClient::new(dex, url.clone())?),
                );
            }
            SupportedAmm::Velodrome => {
                self.mixed_liquidity_amms.insert(
                    dex.clone(),
                    Box::new(VelodromeSubgraphClient::new(dex, url.clone())?),
                );
            }
        };

        Ok(())
    }

    pub fn add_amm_swap(
        &mut self,
        chain_id: i32,
        amm: SupportedAmm,
        url: String,
        token_address: Address,
    ) -> anyhow::Result<()> {
        match amm {
            SupportedAmm::Curve => {
                self.swap_amms.entry(chain_id).or_default().insert(
                    token_address,
                    Box::new(CurveSwapsSubgraphClient::new(url.clone())?),
                );
            }
            _ => anyhow::bail!("AMM {amm} is not supported to track swaps"),
        };

        Ok(())
    }

    pub fn add_liquity_v2(
        &mut self,
        brand: String,
        subgraph_url: String,
        liquidity_land_config: Option<LiquidityLandConfig>,
    ) -> anyhow::Result<()> {
        self.liquity_v2s.insert(
            brand.clone(),
            LiquityV2SubgraphClient::new(
                brand,
                subgraph_url,
                liquidity_land_config,
                SUBGRAPH_TIMEOUT,
                SUBGRAPH_MAX_RPS,
                SUBGRAPH_PAGE_SIZE,
            )?,
        );

        Ok(())
    }

    pub fn add_gmx_v1(&mut self, brand: String, subgraph_url: String) -> anyhow::Result<()> {
        self.gmx_v1s.insert(
            brand.clone(),
            GmxV1SubgraphClient::new(brand, subgraph_url)?,
        );

        Ok(())
    }

    pub fn try_get_concentrated_liquidity(
        &self,
        dex: &String,
    ) -> anyhow::Result<&dyn ConcentratedLiquidityAmmSubgraphClientExt> {
        Ok(self
            .concentrated_liquidity_amms
            .get(dex)
            .with_context(|| format!("No concentrated liquidity dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_full_range_liquidity(
        &self,
        dex: &String,
    ) -> anyhow::Result<&dyn FullRangeLiquidityAmmSubgraphClientExt> {
        Ok(self
            .full_range_liquidity_amms
            .get(dex)
            .with_context(|| format!("No full range liquidity dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_mixed_liquidity(
        &self,
        dex: &String,
    ) -> anyhow::Result<&dyn MixedLiquidityAmmSubgraphClientExt> {
        Ok(self
            .mixed_liquidity_amms
            .get(dex)
            .with_context(|| format!("No mixed liquidity dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_swaps(
        &self,
        chain_id: i32,
        token_address: Address,
    ) -> anyhow::Result<&dyn SwapsAmmSubgraphClient> {
        Ok(self
            .swap_amms
            .get(&chain_id)
            .with_context(|| format!("No swaps dex for chain with id {chain_id}"))?
            .get(&token_address)
            .with_context(|| format!("No swaps dex for token {token_address} in the registry"))?
            .as_ref())
    }

    pub fn try_get_liquity_v2(&self, brand: &str) -> anyhow::Result<&LiquityV2SubgraphClient> {
        self.liquity_v2s
            .get(brand)
            .with_context(|| format!("No Liquity v2 brand {brand} in the registry"))
    }

    pub fn try_get_gmx_v1(&self, brand: &String) -> anyhow::Result<&GmxV1SubgraphClient> {
        self.gmx_v1s
            .get(brand)
            .with_context(|| format!("No mixed liquidity dex {brand} in the registry"))
    }

    // tests-related functions

    #[cfg(test)]
    pub fn add_mocked_concentrated_liquidity_amm(
        &mut self,
        dex: String,
        client: Box<dyn ConcentratedLiquidityAmmSubgraphClientExt>,
    ) -> anyhow::Result<()> {
        self.concentrated_liquidity_amms.insert(dex, client);
        Ok(())
    }

    #[cfg(test)]
    pub fn add_mocked_swaps_amm(
        &mut self,
        chain_id: i32,
        token_address: Address,
        client: Box<dyn SwapsAmmSubgraphClient>,
    ) -> anyhow::Result<()> {
        self.swap_amms
            .entry(chain_id)
            .or_default()
            .insert(token_address, client);
        Ok(())
    }

    #[cfg(test)]
    pub fn add_mocked_liquity_v2(
        &mut self,
        brand: String,
        client: LiquityV2SubgraphClient,
    ) -> anyhow::Result<()> {
        self.liquity_v2s.insert(brand, client);
        Ok(())
    }
}
