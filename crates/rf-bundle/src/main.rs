//! `rf-bundle`: pack an asset folder into an `.rfb` archive or a C source,
//! list an archive, or unpack it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
rf-bundle: pack app assets for renderfi

Usage:
  rf-bundle pack <dir> -o <out.rfb|out.c> [--no-compress] [--symbol NAME] [--compile-scripts CMD]
  rf-bundle unpack <file.rfb> -o <dir>
  rf-bundle list <file.rfb>
  rf-bundle keygen -o <name>
  rf-bundle sign <file.rfb> --key <name.key> [-o <signed.rfb>]
  rf-bundle verify <file.rfb> --pub <name.pub|hex>
  rf-bundle --help

pack     Pack all files under <dir> (hidden files are skipped). The output
         extension picks the format: .rfb is an archive, .c is a C source
         with `const unsigned char NAME[]` and `NAME_size` (default NAME:
         assets) for rfSetAssetBundle. --compile-scripts builds the script
         sections of the markup ahead of time, for a release build: CMD (one
         argument, words split at spaces) is a
         program of the app with its script hosts (rf_as_host
         --compile-scripts), run with <dir> and an empty folder; the
         artifacts it writes go into rf-script-cache/, and the app starts
         the sections from them without a compile.
unpack   Write all files of an archive under <dir>.
list     Print path, raw size, stored size and method of each file.
keygen   Make an Ed25519 key pair: <name>.key (secret, keep it out of the
         app and out of version control) and <name>.pub (64 hex digits, put
         it in the app).
sign     Add a signature to an archive (in place, or to -o). An app that
         embeds the public key then loads only signed archives
         (Bundle::from_signed_rfb, rfSetAssetBundleSigned, DocumentPolicy).
verify   Check the signature of an archive against a public key.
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
    key: Option<&'a str>,
    public: Option<&'a str>,
    compress: bool,
    compile: Option<&'a str>,
}

fn parse(args: &[String]) -> Result<Args<'_>, String> {
    let mut a = Args {
        pos: Vec::new(),
        out: None,
        symbol: None,
        key: None,
        public: None,
        compress: true,
        compile: None,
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
            "--key" => a.key = Some(value(arg)?),
            "--pub" => a.public = Some(value(arg)?),
            "--no-compress" => a.compress = false,
            "--compile-scripts" => a.compile = Some(value(arg)?),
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
            pack(Path::new(a.pos[0]), Path::new(out()?), a.compress, a.symbol, a.compile)
        }
        "unpack" => {
            need(1)?;
            unpack(Path::new(a.pos[0]), Path::new(out()?))
        }
        "list" => {
            need(1)?;
            list(Path::new(a.pos[0]))
        }
        "keygen" => {
            need(0)?;
            keygen(out()?)
        }
        "sign" => {
            need(1)?;
            let key = a.key.ok_or("sign needs --key <name.key>")?;
            let file = Path::new(a.pos[0]);
            sign(file, Path::new(key), a.out.map_or(file, Path::new))
        }
        "verify" => {
            need(1)?;
            let public = a.public.ok_or("verify needs --pub <name.pub|hex>")?;
            verify(Path::new(a.pos[0]), public)
        }
        c => Err(format!("unknown command {c} (see --help)")),
    }
}

/// A key from a file that holds 64 hex digits.
fn read_key(path: &Path) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    rf_bundle::sign::parse_key(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn keygen(name: &str) -> Result<(), String> {
    use rf_bundle::sign::{key_hex, new_secret_key, public_key};
    let (secret_path, public_path) = (PathBuf::from(format!("{name}.key")), PathBuf::from(format!("{name}.pub")));
    if secret_path.exists() {
        return Err(format!("{}: already there; a new key would replace it", secret_path.display()));
    }
    let secret = new_secret_key().map_err(|e| format!("no random numbers: {e}"))?;
    write_private(&secret_path, format!("{}\n", key_hex(&secret)).as_bytes())?;
    write(&public_path, format!("{}\n", key_hex(&public_key(&secret))).as_bytes())?;
    println!("secret key: {} (keep it safe)\npublic key: {}", secret_path.display(), public_path.display());
    Ok(())
}

/// Write a file that only the user can read (the secret key).
fn write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(data).map_err(|e| format!("{}: {e}", path.display()))
}

fn sign(file: &Path, key: &Path, out: &Path) -> Result<(), String> {
    let bytes = read(file)?;
    // a broken archive is not worth a signature
    rf_bundle::Bundle::from_rfb(bytes.clone()).map_err(|e| format!("{}: {e}", file.display()))?;
    write(out, &rf_bundle::sign::sign_rfb(&bytes, &read_key(key)?))
}

fn verify(file: &Path, public: &str) -> Result<(), String> {
    let key = match rf_bundle::sign::parse_key(public) {
        Ok(k) => k,
        Err(_) => read_key(Path::new(public))?,
    };
    rf_bundle::sign::verify_rfb(&read(file)?, &key).map_err(|e| format!("{}: {e}", file.display()))?;
    println!("{}: the signature is good", file.display());
    Ok(())
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}

fn pack(dir: &Path, out: &Path, compress: bool, symbol: Option<&str>, compile: Option<&str>) -> Result<(), String> {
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
    let mut files = rf_bundle::collect(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if let Some(command) = compile {
        let command: Vec<String> = command.split_whitespace().map(str::to_string).collect();
        let n = rf_bundle::add_compiled_scripts(&mut files, dir, &command)?;
        println!("{n} script sections compiled ahead of time");
    }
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
