fn main() {
    cynic_codegen::register_schema("croc-subgraph")
        .from_sdl_file("../subgraphs/amms/croc.graphql")
        .unwrap();

    cynic_codegen::register_schema("curve-pool-subgraph")
        .from_sdl_file("../subgraphs/amms/curve-pool.graphql")
        .unwrap();

    cynic_codegen::register_schema("curve-swaps-subgraph")
        .from_sdl_file("../subgraphs/amms/curve-swaps.graphql")
        .unwrap();

    cynic_codegen::register_schema("nuri-subgraph")
        .from_sdl_file("../subgraphs/amms/nuri.graphql")
        .unwrap();

    cynic_codegen::register_schema("velodrome-subgraph")
        .from_sdl_file("../subgraphs/amms/velodrome.graphql")
        .unwrap();

    cynic_codegen::register_schema("uniswap-v3-subgraph")
        .from_sdl_file("../subgraphs/amms/uniswap-v3.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("../subgraphs/liquity-v2.graphql")
        .unwrap();
}
