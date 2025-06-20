use alloy::primitives::Bytes;
use metrom_commons::{
    impl_subgraph_scalars,
    subgraphs::{
        SerdeAddress, SerdeAmmPoolId, SerdeB256, SerdeBytes, SerdeF64, SerdeI256, SerdeU256,
    },
};

pub mod amms;
pub mod gmx_v1;
pub mod liquity_v2;

struct SortableUpdate<U> {
    update_id: Bytes,
    update: U,
}

#[cynic::schema("curve-swaps-subgraph")]
pub mod curve_swaps_subgraph_schema {}

impl_subgraph_scalars!(curve_swaps_subgraph_schema);
