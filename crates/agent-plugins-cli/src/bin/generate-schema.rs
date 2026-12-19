use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let v2 = root.join("v2");
    std::fs::create_dir_all(&v2).expect("create schema directory");

    let source = agent_plugins_core::manifest::source_manifest_schema_json()
        .expect("generate source manifest schema");
    let source_out = v2.join("source-manifest.schema.json");
    std::fs::write(&source_out, &source).expect("write source manifest schema");
    println!("Generated {}", source_out.display());

    let discovery = agent_plugins_core::listing::listing_schema_json()
        .expect("generate discovery listing schema");
    let discovery_out = v2.join("discovery.schema.json");
    std::fs::write(&discovery_out, &discovery).expect("write discovery listing schema");
    println!("Generated {}", discovery_out.display());
}
