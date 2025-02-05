fn main() {
    cynic_codegen::register_schema("amm-subgraph")
        .from_sdl_file("../subgraphs/amm.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("../subgraphs/liquity-v2.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("../subgraphs/blocks.graphql")
        .unwrap();
}
