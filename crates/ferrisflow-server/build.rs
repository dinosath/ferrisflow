use prost::Message;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto");
    let descriptors = protox::compile(["entities.proto"], ["proto"])?;
    let descriptor_path =
        std::path::PathBuf::from(std::env::var("OUT_DIR")?).join("connect_descriptor.bin");
    std::fs::write(&descriptor_path, descriptors.encode_to_vec())?;
    connectrpc_build::Config::new()
        .descriptor_set(descriptor_path)
        // It would watch the descriptor written above, which is always newer than this run, so every
        // Cargo command would compile the server and all that depends on it again.
        .emit_rerun_directives(false)
        .files(&["entities.proto"])
        .include_file("_connectrpc.rs")
        .compile()?;
    Ok(())
}
