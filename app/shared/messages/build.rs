//! Compile GUI messages into Rust constants and typed formatters for each client.
use std::{collections::BTreeMap, env, fs, path::PathBuf};

pub fn compile(path: &str) -> BTreeMap<String, String> {
    println!("cargo:rerun-if-changed={path}");
    let messages: BTreeMap<String, String> =
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let mut rust = String::new();
    for (key, value) in &messages {
        assert!(
            key.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'),
            "invalid key {key}"
        );
        let arg = if value.contains("{count}") {
            "count: usize"
        } else if value.contains("{name}") {
            "name: &str"
        } else {
            assert!(!value.contains(['{', '}']), "unknown placeholder in {key}");
            let name = key.to_ascii_uppercase();
            rust.push_str(&format!("pub const {name}: &str = {value:?};\n"));
            continue;
        };
        rust.push_str(&format!(
            "pub fn {key}({arg}) -> String {{ format!({value:?}) }}\n"
        ));
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("messages.rs"), rust).unwrap();
    messages
}
