use std::{env, fs, path::PathBuf};

#[path = "../shared/messages/build.rs"]
mod messages;

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut slint = String::from("export global Messages {\n");
    for (key, text) in messages::compile("../shared/messages/en.json") {
        let key = key.replace('_', "-");
        let literal = serde_json::to_string(&text).unwrap();
        if text.contains("{name}") {
            // File-specific notices are formatted by Rust.
            continue;
        }
        if text.contains("{count}") {
            let body = literal.replace("{count}", r"\{count}");
            slint.push_str(&format!(
                "public pure function {key}(count: int) -> string {{ return {body}; }}\n"
            ));
        } else {
            slint.push_str(&format!("out property <string> {key}: {literal};\n"));
        }
    }
    slint.push_str("}\n");
    fs::write(out.join("messages.slint"), slint).unwrap();

    let mut config = slint_build::CompilerConfiguration::new().with_include_paths(vec![out]);
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        config = config.with_style("material".into());
    }
    slint_build::compile_with_config("ui/window.slint", config).unwrap();
}
