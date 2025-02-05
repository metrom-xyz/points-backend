use alloy::primitives::Bytes;

pub mod amm;
pub mod blocks;
pub mod liquity_v2;

struct SortableUpdate<U> {
    update_id: Bytes,
    update: U,
}
