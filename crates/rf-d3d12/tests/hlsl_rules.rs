//! Rules of Microsoft's HLSL compiler that glslang (the HLSL check on
//! Linux, scripts/check_hlsl_on_vulkan.sh) does not keep.

use std::path::Path;

/// The HLSL sources of the program.
fn sources() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/hlsl");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("shaders/hlsl") {
        let path = entry.expect("a file").path();
        if path.extension().is_some_and(|e| e == "hlsl") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            out.push((name, std::fs::read_to_string(&path).expect("an HLSL file")));
        }
    }
    assert!(!out.is_empty(), "no HLSL files in {}", dir.display());
    out
}

/// True for a number: `0.0`, `1e-6`, `2`, `-1.5`, `0.5f`.
fn is_number(text: &str) -> bool {
    let t = text.trim().trim_start_matches('-').trim_end_matches(['f', 'h', 'u', 'U']);
    !t.is_empty() && t.parse::<f64>().is_ok()
}

/// Microsoft's compiler does not make a vector from one number:
/// `float4(0.0)` fails with "incorrect number of arguments to numeric-type
/// constructor". Write every component (`float4(0.0, 0.0, 0.0, 0.0)`) or
/// cast (`(float4)0.0`). glslang accepts the short form, so only this test
/// finds it before a Windows machine does.
#[test]
fn no_vector_is_made_from_one_number() {
    let mut found = Vec::new();
    for (name, source) in sources() {
        for (i, line) in source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for ty in ["float", "half", "int", "uint", "bool", "min16float"] {
                for n in 2..=4 {
                    let open = format!("{ty}{n}(");
                    let mut rest = code;
                    while let Some(at) = rest.find(&open) {
                        // (not the end of a longer name: `myfloat2(`)
                        let before = rest[..at].chars().next_back();
                        let after = &rest[at + open.len()..];
                        if !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                            && let Some(end) = after.find(')')
                            && is_number(&after[..end])
                        {
                            found.push(format!("{name}:{}: {}", i + 1, line.trim()));
                        }
                        rest = after;
                    }
                }
            }
        }
    }
    assert!(found.is_empty(), "vectors made from one number (Microsoft's compiler rejects them):\n{}", found.join("\n"));
}
