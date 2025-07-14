use std::time::Duration;

use alloy::primitives::{Address, U256, address};

// misc (units etc)

pub static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 2] = [
    address!("0000000000000000000000000000000000000000"),
    address!("000000000000000000000000000000000000dead"),
];
pub static MIN_POINTS_DISTRIBUTION: f64 = 0.01;
pub static POINTS_SCALE: f64 = 100.0; // expect 2 decimal places for points
pub static BIPS_SCALE: U256 = ruint::uint!(10_000_U256);

// microservice related (timeouts, rps etc)

pub const RESOLVER_TIMEOUT: Duration = Duration::from_secs(30);

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: usize = 200;

// db related

pub const DB_MAX_RECORDS_CHUNK_SIZE: usize = 200;
