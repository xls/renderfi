//! `rf-bundle`: pack an asset folder into an `.rfb` archive or a C source,
//! list an archive, or unpack it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
rf-bundle: pack app assets for renderfi

Usage:
  rf-bundle pack <dir> -o <out.rfb|out.c> [--no-compress] [--symbol NAME]
  rf-bundle unpack <file.rfb> -o <dir>
  rf-bundle list <file.rfb>
  rf-bundle --help

pack     Pack all files under <dir> (hidden files are skipped). The output
         extension picks the format: .rfb is an archive, .c is a C source
         with `const unsigned char NAME[]` and `NAME_size` (default NAME:
         assets) for rfSetAssetBundle.
unpack   Write all files of an archive under <dir>.
list     Print path, raw size, stored size and method of each file.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rf-bundle: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Parsed command line: positional args and options.
struct Args<'a> {
    pos: Vec<&'a str>,
    out: Option<&'a str>,
    symbol: Option<&'a str>,
    compress: bool,
}

fn parse(args: &[String]) -> Result<Args<'_>, String> {
    let mut a = Args {
        pos: Vec::new(),
        out: None,
        symbol: None,
        compress: true,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .map(String::as_str)
                .ok_or(format!("{name} needs a value"))
        };
        match arg.as_str() {
            "-o" | "--output" => a.out = Some(value(arg)?),
            "--symbol" => a.symbol = Some(value(arg)?),
            "--no-compress" => a.compress = false,
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unknown option {s} (see --help)"));
            }
            s => a.pos.push(s),
        }
    }
    Ok(a)
}

fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") || args[0] == "help" {
        print!("{HELP}");
        return Ok(());
    }
    let a = parse(&args[1..])?;
    let need = |n: usize| {
        if a.pos.len() == n {
            Ok(())
        } else {
            Err(format!(
                "{} takes {n} path(s), got {} (see --help)",
                args[0],
                a.pos.len()
            ))
        }
    };
    let out = || a.out.ok_or_else(|| format!("{} needs -o <path>", args[0]));
    match args[0].as_str() {
        "pack" => {
            need(1)?;
            pack(Path::new(a.pos[0]), Path::new(out()?), a.compress, a.symbol)
        }
        "unpack" => {
            need(1)?;
            unpack(Path::new(a.pos[0]), Path::new(out()?))
        }
        "list" => {
            need(1)?;
            list(Path::new(a.pos[0]))
        }
        c => Err(format!("unknown command {c} (see --help)")),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}

fn pack(dir: &Path, out: &Path, compress: bool, symbol: Option<&str>) -> Result<(), String> {
    let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext != "rfb" && ext != "c" {
        return Err(format!(
            "{}: the output must end in .rfb or .c",
            out.display()
        ));
    }
    if symbol.is_some() && ext != "c" {
        return Err("--symbol only works with a .c output".into());
    }
    let symbol = symbol.unwrap_or("assets");
    let c_name = symbol
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && symbol
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !c_name {
        return Err(format!("{symbol:?} is not a C name"));
    }
    let files = rf_bundle::collect(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if ext == "c" {
        write(out, rf_bundle::write_c(&files, symbol, compress).as_bytes())
    } else {
        write(out, &rf_bundle::write_rfb(&files, compress))
    }
}

fn unpack(file: &Path, dir: &Path) -> Result<(), String> {
    let files =
        rf_bundle::read_rfb(&read(file)?).map_err(|e| format!("{}: {e}", file.display()))?;
    // read_rfb refuses paths with `..`, a leading `/` or a backslash.
    for (path, data) in &files {
        let target: PathBuf = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        write(&target, data)?;
    }
    Ok(())
}

fn list(file: &Path) -> Result<(), String> {
    let bundle =
        rf_bundle::Bundle::from_rfb(read(file)?).map_err(|e| format!("{}: {e}", file.display()))?;
    for (path, method, raw, stored) in bundle.entries() {
        let method = if method == rf_bundle::DEFLATE {
            "deflate"
        } else {
            "stored"
        };
        println!("{path}\t{raw}\t{stored}\t{method}");
    }
    Ok(())
}
