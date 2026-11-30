//! Files and text dropped on the terminal from other apps.
//!
//! The view's root node has `on-drop` (see [`DROP_ACTION`]), so renderfi
//! finds it, asks for files or text, and gives the paths or the text as
//! the drop action's payload. Like other terminals, vterm types files as
//! their paths, quoted for the shell, with a space after each.

/// The action name of a drop on the terminal.
pub const DROP_ACTION: &str = "term.drop";

/// What a drop types: `payload` is the drop action's payload (paths one
/// per line when `files`, else the text).
pub fn dropped_text(payload: &str, files: bool) -> String {
    if !files {
        return payload.to_string();
    }
    payload.lines().filter(|l| !l.is_empty()).map(|p| shell_quote(p) + " ").collect()
}

/// `s` quoted for a POSIX shell. Plain words stay as they are; anything
/// else goes in single quotes (a quote inside becomes `'\''`).
pub fn shell_quote(s: &str) -> String {
    let plain = !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+,:@%=".contains(&b));
    if plain { s.to_string() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_quoted_for_the_shell() {
        assert_eq!(shell_quote("/home/me/notes.txt"), "/home/me/notes.txt");
        assert_eq!(shell_quote("/tmp/my file"), "'/tmp/my file'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote("$HOME;rm"), "'$HOME;rm'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(dropped_text("/a/b\n/tmp/c d", true), "/a/b '/tmp/c d' ");
        assert_eq!(dropped_text("echo hi\n", false), "echo hi\n");
    }
}
