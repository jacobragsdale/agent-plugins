use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let source = agent_plugins_core::manifest::source_manifest_schema_json()
        .expect("generate source manifest schema");
    let output = root.join("v2").join("source-manifest.schema.json");
    std::fs::create_dir_all(output.parent().expect("schema parent"))
        .expect("create schema directory");
    std::fs::write(&output, &source).expect("write source manifest schema");
    println!("Generated {}", output.display());
}
