// Compile ui/<scenario>.slint into $OUT_DIR/<scenario>.rs, one file per
// scenario, so each binary includes only its own UI.

const SCENARIOS: [&str; 7] = ["hello", "list", "form", "dashboard", "editor", "cards", "app"];

fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=ui/common.slint");
    for s in SCENARIOS {
        let input = format!("ui/{s}.slint");
        println!("cargo:rerun-if-changed={input}");
        let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
        slint_build::compile_with_output_path(&input, out.join(format!("{s}.rs")), config)
            .unwrap_or_else(|e| panic!("{input}: {e}"));
    }
}
