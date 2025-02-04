use std::time::Duration;

use alloy::primitives::{address, Address};

// misc (units etc)

pub static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 2] = [
    address!("0000000000000000000000000000000000000000"),
    address!("000000000000000000000000000000000000dead"),
];

// microservice related (timeouts, rps etc)

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: i32 = 200;

// db related

pub const DB_MAX_RECORDS_CHUNK_SIZE: usize = 200;
