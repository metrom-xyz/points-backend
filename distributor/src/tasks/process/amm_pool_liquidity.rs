mod concentrated_liquidity;
mod full_range_liquidity;
mod gmx_v1_liquidity;
mod mixed_liquidity;

use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use anyhow::Context;
use chrono::NaiveDateTime;
use commons::SupportedAmm;
use metrom_commons::types::{amm_pool_id::AmmPoolId, LightBlock};

use crate::{
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    tasks::process::amm_pool_liquidity::{
        concentrated_liquidity::process_concentrated_amm_pool_liquidity_campaign,
        full_range_liquidity::process_full_range_amm_pool_liquidity_campaign,
        gmx_v1_liquidity::process_gmx_v1_amm_pool_liquidity_campaign,
        mixed_liquidity::process_mixed_amm_pool_liquidity_campaign,
    },
    types::campaign::{Campaign, ProcessedCampaign},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    db: Arc<Db>,
    protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<LightBlock>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    amm: SupportedAmm,
    dex: &String,
    pool_id: AmmPoolId,
    invert_tokens: bool,
    weight_target_token: Option<Address>,
) -> anyhow::Result<ProcessedCampaign> {
    match amm {
        SupportedAmm::Croc | SupportedAmm::UniswapV3 => {
            process_concentrated_amm_pool_liquidity_campaign(
                db.clone(),
                protocols_subgraph_registry
                    .try_get_concentrated_liquidity(dex)
                    .with_context(|| format!("No Croc subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                pool_id,
                invert_tokens,
                weight_target_token,
            )
            .await
        }
        SupportedAmm::Curve => {
            process_full_range_amm_pool_liquidity_campaign(
                db.clone(),
                protocols_subgraph_registry
                    .try_get_full_range_liquidity(dex)
                    .with_context(|| format!("No Curve subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                pool_id,
                weight_target_token,
            )
            .await
        }
        SupportedAmm::Nuri | SupportedAmm::Velodrome => {
            process_mixed_amm_pool_liquidity_campaign(
                db.clone(),
                protocols_subgraph_registry
                    .try_get_mixed_liquidity(dex)
                    .with_context(|| format!("No mixed subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                pool_id,
                invert_tokens,
                weight_target_token,
            )
            .await
        }
        SupportedAmm::GmxV1 => {
            process_gmx_v1_amm_pool_liquidity_campaign(
                db.clone(),
                protocols_subgraph_registry
                    .try_get_gmx_v1(dex)
                    .with_context(|| format!("No mixed subgraph client for dex {dex}"))?,
                campaign,
                activation_block,
                from,
                to,
                pool_id,
            )
            .await
        }
    }
}

#[cfg(test)]
mod test {
    use alloy::primitives::{Address, Bytes, U256};

    use super::*;

    use crate::types::{
        campaign::{AmmPoolLiquidityTarget, CampaignTarget},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolPosition,
            Positions, TokenAddressWithDecimals, TokenizedVaultPosition,
        },
    };

    #[cfg_attr(test, mockall_double::double)]
    use crate::subgraphs::amms::croc::CrocSubgraphClient;

    macro_rules! test_concentrated_liquidity_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr
            },
            amm_pool: {
                token0: {
                    address: $amm_pool_token0_address:expr,
                    decimals: $amm_pool_token0_decimals:expr
                },
                token1: {
                    address: $amm_pool_token1_address:expr,
                    decimals: $amm_pool_token1_decimals:expr
                },
                tick: $amm_pool_tick:expr,
                sqrt_price_x96: $amm_pool_sqrt_price_x96:expr
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr,
                lower_tick: $position_lower_tick:expr,
                upper_tick: $position_upper_tick:expr,
                liquidity: $position_liquidity:expr,
                tokenized_vault_id: $position_tokenized_vault_id:expr
            }),*],
            tokenized_vault_positions: [$({
                owner: $tokenized_vault_position_owner:expr,
                weight: $tokenized_vault_position_weight:expr,
                minimum_weight: $tokenized_vault_position_minimum_weight:expr,
                liquidity: $tokenized_vault_position_liquidity:expr,
                tokenized_vault_id: $tokenized_vault_position_tokenized_vault_id:expr,
            }),*],
            updates: [$($update:expr),*],
            distributions: [$({
                account: $distribution_account_assertion:expr,
                amount: $distribution_amount_assertion:expr
            }),*]
        }) => {
            let chain_id = 1;
            let campaign_id = 1;
            let from = chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc();
            let to = chrono::DateTime::from_timestamp($campaign_to, 0).unwrap().naive_utc();

            let mut positions = Positions::<ConcentratedLiquidityAmmPoolPosition>::default();
            $(
                let id = alloy::primitives::B256::random().0;
                positions.insert_base_position(ConcentratedLiquidityAmmPoolPosition {
                    base: BasePosition {
                        id: id.into(),
                        owner: $position_owner,
                        last_accrued_at: from,
                        weight: $position_weight,
                        minimum_weight: $position_minimum_weight,
                        tokenized_vault_id: $position_tokenized_vault_id
                    },
                    lower_tick: $position_lower_tick,
                    upper_tick: $position_upper_tick,
                    liquidity: $position_liquidity
                });
            )*
            $(
                positions.insert_tokenized_vault_position(
                    TokenizedVaultPosition::new(
                        $tokenized_vault_position_owner,
                        from,
                        None,
                        None,
                        $tokenized_vault_position_liquidity,
                        $tokenized_vault_position_tokenized_vault_id
                    )
                ).unwrap();
            )*

            positions.update_tokenized_vault_weights(from).unwrap();

            let amm_pool = ConcentratedLiquidityAmmPool {
                token0: TokenAddressWithDecimals {
                    address: $amm_pool_token0_address,
                    decimals: $amm_pool_token0_decimals,
                },
                token1: TokenAddressWithDecimals {
                    address: $amm_pool_token1_address,
                    decimals: $amm_pool_token1_decimals,
                },
                tick: $amm_pool_tick,
                sqrt_price_x96: $amm_pool_sqrt_price_x96,
            };

            let invert_tokens = false;
            let weight_target_token = None;

            let mut resolved_token_prices = HashMap::new();
            resolved_token_prices.insert($amm_pool_token0_address, 1.0);
            resolved_token_prices.insert($amm_pool_token1_address, 1.0);
            let resolved_token_prices = Arc::new(resolved_token_prices);

            let mut db = Db::default();
            db.expect_get_campaign_concentrated_liquidity_amm_pool_and_positions()
                .times(1)
                .withf(move |arg_chain_id, arg_campaign_id| {
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_campaign_id, campaign_id);
                    true
                })
                .return_once(move |_, _| Ok(Some((amm_pool, positions))));

            let pool_id = AmmPoolId::B256(alloy::primitives::B256::random());
            let mut amm_subgraph_client = CrocSubgraphClient::default();
            amm_subgraph_client.expect_fetch_pool_updates_in_range()
                .times(1)
                .withf(move |_, arg_from, arg_to| {
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                })
                .return_once(move |_, _, _| Ok(vec![$($update),*]));

            let mut amms_registry = ProtocolsSubgraphRegistry::default();
            let dex: String = "foo".into();
            let amm = SupportedAmm::Croc;
            amms_registry.add_mocked_concentrated_liquidity_amm(
                dex.clone(),
                Box::new(amm_subgraph_client)
            ).unwrap();

            let mut processed = process_amm_pool_liquidity_campaign(
                Arc::new(db),
                Arc::new(amms_registry),
                &Campaign {
                    chain_id,
                    id: campaign_id,
                    brand: "foo".into(),
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: CampaignTarget::AmmPoolLiquidity(AmmPoolLiquidityTarget {
                        dex: dex.clone(),
                        amm,
                        pool_id,
                        invert_tokens,
                        weight_target_token
                    }),
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                resolved_token_prices,
                None,
                from,
                to,
                amm,
                &dex,
                pool_id,
                invert_tokens,
                weight_target_token
            )
            .await
            .unwrap();

            $(
                assert_eq!(
                    processed.point_distributions.remove(&$distribution_account_assertion).unwrap(),
                    $distribution_amount_assertion
                );
            )*
        };
    }

    #[tokio::test]
    async fn test_single_position() {
        let position_owner = Address::random();

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 7,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });
    }

    #[tokio::test]
    async fn test_multiple_positions_asdfasdf() {
        let t0_address = Address::random();
        let t1_address = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();
        let third_owner = Address::random();
        let fourth_owner = Address::random();

        let tokenized_vault_id = Bytes::from_static(&[1]);

        // test_concentrated_liquidity_scenario!({
        //     campaign: {
        //         from: 0,
        //         to: 7,
        //         interval_seconds: 5,
        //         multiplier: 1.0
        //     },
        //     amm_pool: {
        //         token0: {
        //             address: t0_address,
        //             decimals: 18
        //         },
        //         token1: {
        //             address: t1_address,
        //             decimals: 18
        //         },
        //         tick: 0,
        //         sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
        //     },
        //     positions: [
        //         {
        //             owner: first_owner,
        //             weight: 1000.0,
        //             minimum_weight: 1000.0,
        //             lower_tick: -10,
        //             upper_tick: 10,
        //             liquidity: "10000000".parse().unwrap(),
        //             tokenized_vault_id: None
        //         },
        //         {
        //             owner: second_owner,
        //             weight: 500.0,
        //             minimum_weight: 500.0,
        //             lower_tick: -10,
        //             upper_tick: 10,
        //             liquidity: "10000000".parse().unwrap(),
        //             tokenized_vault_id: None
        //         }
        //     ],
        //     tokenized_vault_positions: [],
        //     updates: [],
        //     distributions: [
        //         { account: first_owner, amount: 1000.0 },
        //         { account: second_owner, amount: 500.0 }
        //     ]
        // });

        // test_concentrated_liquidity_scenario!({
        //     campaign: {
        //         from: 0,
        //         to: 10,
        //         interval_seconds: 5,
        //         multiplier: 1.0
        //     },
        //     amm_pool: {
        //         token0: {
        //             address: t0_address,
        //             decimals: 18
        //         },
        //         token1: {
        //             address: t1_address,
        //             decimals: 18
        //         },
        //         tick: 0,
        //         sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
        //     },
        //     positions: [
        //         {
        //             owner: first_owner,
        //             weight: 1000.0,
        //             minimum_weight: 1000.0,
        //             lower_tick: -10,
        //             upper_tick: 10,
        //             liquidity: U256::ZERO,
        //             tokenized_vault_id: None
        //         },
        //         {
        //             owner: second_owner,
        //             weight: 500.0,
        //             minimum_weight: 500.0,
        //             lower_tick: -10,
        //             upper_tick: 10,
        //             liquidity: U256::ZERO,
        //             tokenized_vault_id: None
        //         }
        //     ],
        //     tokenized_vault_positions: [],
        //     updates: [],
        //     distributions: [
        //         { account: first_owner, amount: 2000.0 },
        //         { account: second_owner, amount: 1000.0 }
        //     ]
        // });

        // test_concentrated_liquidity_scenario!({
        //     campaign: {
        //         from: 0,
        //         to: 20,
        //         interval_seconds: 5,
        //         multiplier: 1.0
        //     },
        //     amm_pool: {
        //         token0: {
        //             address: t0_address,
        //             decimals: 18
        //         },
        //         token1: {
        //             address: t1_address,
        //             decimals: 18
        //         },
        //         tick: 0,
        //         sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
        //     },
        //     positions: [
        //         {
        //             owner: first_owner,
        //             weight: 1000.0,
        //             minimum_weight: 1000.0,
        //             lower_tick: -10,
        //             upper_tick: 10,
        //             liquidity: U256::ZERO,
        //             tokenized_vault_id: None
        //         },
        //         {
        //             owner: second_owner,
        //             weight: 500.0,
        //             minimum_weight: 500.0,
        //             lower_tick: -10,
        //             upper_tick: 10,
        //             liquidity: U256::ZERO,
        //             tokenized_vault_id: None
        //         }
        //     ],
        //     tokenized_vault_positions: [],
        //     updates: [],
        //     distributions: [
        //         { account: first_owner, amount: 4000.0 },
        //         { account: second_owner, amount: 2000.0 }
        //     ]
        // });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0: {
                    address: t0_address,
                    decimals: 18
                },
                token1: {
                    address: t1_address,
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                },
                {
                    owner: first_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -20,
                    upper_tick: -10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                }
            ],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0
            },
            amm_pool: {
                token0: {
                    address: t0_address,
                    decimals: 18
                },
                token1: {
                    address: t1_address,
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                },
                {
                    owner: second_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: Some(tokenized_vault_id.clone())
                }
            ],
            tokenized_vault_positions: [
                {
                    owner: third_owner,
                    weight: 200.0,
                    minimum_weight: 200.0,
                    liquidity: U256::from_str_radix("200000", 10).unwrap(),
                    tokenized_vault_id: tokenized_vault_id.clone(),
                },
                {
                    owner: fourth_owner,
                    weight: 800.0,
                    minimum_weight: 800.0,
                    liquidity: U256::from_str_radix("800000", 10).unwrap(),
                    tokenized_vault_id: tokenized_vault_id.clone(),
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 },
                { account: third_owner, amount: 800.0 },
                { account: fourth_owner, amount: 3200.0 }
            ]
        });
    }
}
