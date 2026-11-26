//! Canned program output for the headless example and the tests: what a
//! shell session with colors, `ls --color`, a box-drawing table, wide
//! characters and a vim-like full-screen program sends to a terminal.

/// A shell session on the primary screen.
pub fn shell_session() -> Vec<u8> {
    let mut s = String::new();
    let prompt = "\x1b]0;user@host: ~/src\x07\x1b[1;32muser@host\x1b[0m:\x1b[1;34m~/src\x1b[0m$ ";
    s += prompt;
    s += "ls --color\r\n";
    // ls --color: directories bold blue, executables bold green, links cyan, archives bold red
    s += "\x1b[0m\x1b[01;34mcrates\x1b[0m  \x1b[01;34mdocs\x1b[0m  \x1b[01;32mbuild.sh\x1b[0m  Cargo.toml  \x1b[01;36mlatest\x1b[0m  \x1b[01;31mrelease.tar.gz\x1b[0m  README.md  \x1b[30;42mshared\x1b[0m\r\n";
    s += prompt;
    s += "./colors\r\n";
    // the 16 colors as backgrounds
    for i in 0..16 {
        let code = if i < 8 { 40 + i } else { 100 + i - 8 };
        s += &format!("\x1b[{code}m {i:>2} ");
    }
    s += "\x1b[0m\r\n";
    // a 256-color strip and a truecolor gradient
    for i in 0..36 {
        s += &format!("\x1b[48;5;{}m  ", 16 + i * 6);
    }
    s += "\x1b[0m\r\n";
    for i in 0..72 {
        let r = (i * 255 / 71) as u8;
        s += &format!("\x1b[48;2;{r};{};{}m ", 80, 255 - r);
    }
    s += "\x1b[0m\r\n";
    s += "\x1b[1mbold\x1b[0m \x1b[2mfaint\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \x1b[7minverse\x1b[0m \x1b[9mstrike\x1b[0m \x1b[38;5;208m256-orange\x1b[0m \x1b[38;2;120;200;255mtruecolor\x1b[0m \x1b[1;31mbright-red\x1b[0m\r\n";
    s += prompt;
    s += "cat table.txt\r\n";
    s += "┌──────────┬────────┬──────────┐\r\n";
    s += "│ crate    │ lines  │ status   │\r\n";
    s += "├──────────┼────────┼──────────┤\r\n";
    s += "│ rf-term  │ \x1b[33m  2100\x1b[0m │ \x1b[32mpassing\x1b[0m  │\r\n";
    s += "│ renderfi │ \x1b[33m 30000\x1b[0m │ \x1b[32mpassing\x1b[0m  │\r\n";
    s += "└──────────┴────────┴──────────┘\r\n";
    s += prompt;
    s += "echo wide\r\n";
    s += "日本語のテキスト | 한국어 | 中文 | emoji 😀👍 | end\r\n";
    s += "1234567890123456789012345678901234567890 (columns line up)\r\n";
    s += prompt;
    s += "echo emoji\r\n";
    // sequences are one cluster in two cells: a family, flags, a skin tone, a keycap, a heart
    s += "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}|\u{1F1E9}\u{1F1EA}\u{1F1EF}\u{1F1F5}|\u{1F44D}\u{1F3FD}|1\u{FE0F}\u{20E3}|\u{2764}\u{FE0F}|\u{1F600}| caf\u{0065}\u{301} | \x1b[1mbold \x1b[3mbold italic\x1b[0m \x1b[3mitalic\x1b[0m |\r\n";
    s += "12345678901234567890 (two cells each)\r\n";
    s.into_bytes()
}

/// A vim-like program: alternate screen, a status line, a scroll region,
/// colors; drawn for a `cols x rows` screen. Leaving it is [`vim_exit`].
pub fn vim_screen(cols: usize, rows: usize) -> Vec<u8> {
    let mut s = String::from("\x1b[?1049h\x1b[?1h\x1b=\x1b[H\x1b[2J");
    let code = [
        ("\x1b[35muse\x1b[0m std::io;", ""),
        ("", ""),
        ("\x1b[34m/// The entry point.\x1b[0m", ""),
        ("\x1b[35mfn\x1b[0m \x1b[33mmain\x1b[0m() {", ""),
        ("    \x1b[35mlet\x1b[0m greeting = \x1b[32m\"hello, terminal\"\x1b[0m;", ""),
        ("    println!(\x1b[32m\"{greeting}\"\x1b[0m);", ""),
        ("}", ""),
    ];
    for (i, (line, _)) in code.iter().enumerate() {
        s += &format!("\x1b[{};1H\x1b[33m{:>3} \x1b[0m{line}", i + 1, i + 1);
    }
    for y in code.len() + 1..rows - 1 {
        s += &format!("\x1b[{y};1H\x1b[34m~\x1b[0m");
    }
    // status line in inverse, message line below
    let status = format!(" src/main.rs [+]{:>w$}", "4,22  All ", w = cols.saturating_sub(17));
    s += &format!("\x1b[{};1H\x1b[7m{status}\x1b[0m", rows - 1);
    s += &format!("\x1b[{rows};1H-- INSERT --");
    // cursor back on the string, bar shape as in insert mode
    s += "\x1b[5;22H\x1b[5 q";
    s.into_bytes()
}

/// Leave the vim-like program: back to the primary screen.
pub fn vim_exit() -> Vec<u8> {
    b"\x1b[0 q\x1b[?1l\x1b>\x1b[?1049l".to_vec()
}
