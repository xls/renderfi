//! The commands of the code editor and their keys.
//!
//! One table for each key set of `renderfi::EditKeys`: `Pc` (Windows and
//! Linux: Ctrl) and `Mac` (Cmd, with a few keys of their own, as in VS
//! Code). The editor reads its keys from here, and the edit menu and an
//! app's command list show the keys from here, so they always agree.
//! Moving the caret (arrows, Home, End, Page Up/Down) is not a command.

use renderfi::{EditKeys, Key, Modifiers};

/// A command of the code editor. Run one from code with [`super::run`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CodeCommand {
    /// Open the find bar (or send `on-find` when `find-bar="none"`).
    Find,
    /// Open the find bar with the replace field.
    Replace,
    /// Open the field that goes to a line.
    GoToLine,
    /// Select the next match of the search.
    FindNext,
    /// Select the match before.
    FindPrevious,
    /// Select the word, then add the next match of the selection as a caret.
    AddNextMatch,
    /// Select every match of the selection.
    SelectAllMatches,
    /// Comment or uncomment the lines (the language's comment marks).
    ToggleComment,
    /// Indent the selected lines.
    Indent,
    /// Outdent the selected lines.
    Outdent,
    MoveLinesUp,
    MoveLinesDown,
    /// Copy the selected lines above themselves.
    CopyLinesUp,
    /// Copy the selected lines below themselves.
    CopyLinesDown,
    DeleteLines,
    /// A new line below the caret's line.
    InsertLineBelow,
    AddCaretAbove,
    AddCaretBelow,
    /// Fold the block at the caret.
    Fold,
    /// Unfold the block at the caret.
    Unfold,
    /// Put the caret at the matching bracket.
    JumpToBracket,
    /// Turn word wrap on or off.
    WordWrap,
    /// Ask the app for completions.
    Complete,
    /// Ask the app for the definition at the caret.
    GoToDefinition,
    /// Send `on-save`.
    Save,
}

impl CodeCommand {
    /// Every command, in the order a command list shows them.
    pub const ALL: [CodeCommand; 25] = [
        CodeCommand::Find,
        CodeCommand::Replace,
        CodeCommand::FindNext,
        CodeCommand::FindPrevious,
        CodeCommand::GoToLine,
        CodeCommand::AddNextMatch,
        CodeCommand::SelectAllMatches,
        CodeCommand::ToggleComment,
        CodeCommand::Indent,
        CodeCommand::Outdent,
        CodeCommand::MoveLinesUp,
        CodeCommand::MoveLinesDown,
        CodeCommand::CopyLinesUp,
        CodeCommand::CopyLinesDown,
        CodeCommand::DeleteLines,
        CodeCommand::InsertLineBelow,
        CodeCommand::AddCaretAbove,
        CodeCommand::AddCaretBelow,
        CodeCommand::Fold,
        CodeCommand::Unfold,
        CodeCommand::JumpToBracket,
        CodeCommand::WordWrap,
        CodeCommand::Complete,
        CodeCommand::GoToDefinition,
        CodeCommand::Save,
    ];

    /// The name a menu or command list shows (English; [`Self::lang_key`]
    /// is its language key).
    pub fn name(self) -> &'static str {
        match self {
            CodeCommand::Find => "Find",
            CodeCommand::Replace => "Replace",
            CodeCommand::GoToLine => "Go to Line",
            CodeCommand::FindNext => "Find Next",
            CodeCommand::FindPrevious => "Find Previous",
            CodeCommand::AddNextMatch => "Add Next Match",
            CodeCommand::SelectAllMatches => "Select All Matches",
            CodeCommand::ToggleComment => "Toggle Line Comment",
            CodeCommand::Indent => "Indent Lines",
            CodeCommand::Outdent => "Outdent Lines",
            CodeCommand::MoveLinesUp => "Move Lines Up",
            CodeCommand::MoveLinesDown => "Move Lines Down",
            CodeCommand::CopyLinesUp => "Copy Lines Up",
            CodeCommand::CopyLinesDown => "Copy Lines Down",
            CodeCommand::DeleteLines => "Delete Lines",
            CodeCommand::InsertLineBelow => "Insert Line Below",
            CodeCommand::AddCaretAbove => "Add Caret Above",
            CodeCommand::AddCaretBelow => "Add Caret Below",
            CodeCommand::Fold => "Fold",
            CodeCommand::Unfold => "Unfold",
            CodeCommand::JumpToBracket => "Go to Bracket",
            CodeCommand::WordWrap => "Word Wrap",
            CodeCommand::Complete => "Show Completions",
            CodeCommand::GoToDefinition => "Go to Definition",
            CodeCommand::Save => "Save",
        }
    }

    /// The language key of the name: `rf.code.find`, `rf.code.go-to-line`, ...
    pub fn lang_key(self) -> &'static str {
        match self {
            CodeCommand::Find => "rf.code.find",
            CodeCommand::Replace => "rf.code.replace",
            CodeCommand::GoToLine => "rf.code.go-to-line",
            CodeCommand::FindNext => "rf.code.find-next",
            CodeCommand::FindPrevious => "rf.code.find-previous",
            CodeCommand::AddNextMatch => "rf.code.add-next-match",
            CodeCommand::SelectAllMatches => "rf.code.select-all-matches",
            CodeCommand::ToggleComment => "rf.code.toggle-comment",
            CodeCommand::Indent => "rf.code.indent",
            CodeCommand::Outdent => "rf.code.outdent",
            CodeCommand::MoveLinesUp => "rf.code.move-lines-up",
            CodeCommand::MoveLinesDown => "rf.code.move-lines-down",
            CodeCommand::CopyLinesUp => "rf.code.copy-lines-up",
            CodeCommand::CopyLinesDown => "rf.code.copy-lines-down",
            CodeCommand::DeleteLines => "rf.code.delete-lines",
            CodeCommand::InsertLineBelow => "rf.code.insert-line-below",
            CodeCommand::AddCaretAbove => "rf.code.add-caret-above",
            CodeCommand::AddCaretBelow => "rf.code.add-caret-below",
            CodeCommand::Fold => "rf.code.fold",
            CodeCommand::Unfold => "rf.code.unfold",
            CodeCommand::JumpToBracket => "rf.code.go-to-bracket",
            CodeCommand::WordWrap => "rf.code.word-wrap",
            CodeCommand::Complete => "rf.code.complete",
            CodeCommand::GoToDefinition => "rf.code.go-to-definition",
            CodeCommand::Save => "rf.code.save",
        }
    }

    /// The command changes the text (read-only editors skip it).
    pub fn edits(self) -> bool {
        matches!(
            self,
            CodeCommand::ToggleComment
                | CodeCommand::Indent
                | CodeCommand::Outdent
                | CodeCommand::MoveLinesUp
                | CodeCommand::MoveLinesDown
                | CodeCommand::CopyLinesUp
                | CodeCommand::CopyLinesDown
                | CodeCommand::DeleteLines
                | CodeCommand::InsertLineBelow
        )
    }
}

/// The key that runs `command`, as a menu shows it ("Ctrl+F", "Cmd+F").
/// Empty: the command has no key in this key set.
pub fn shortcut(keys: EditKeys, command: CodeCommand) -> &'static str {
    use CodeCommand as C;
    let mac = keys == EditKeys::Mac;
    match command {
        C::Find => if mac { "Cmd+F" } else { "Ctrl+F" },
        C::Replace => if mac { "Cmd+Alt+F" } else { "Ctrl+H" },
        C::GoToLine => "Ctrl+G",
        C::FindNext => if mac { "Cmd+G" } else { "F3" },
        C::FindPrevious => if mac { "Cmd+Shift+G" } else { "Shift+F3" },
        C::AddNextMatch => if mac { "Cmd+D" } else { "Ctrl+D" },
        C::SelectAllMatches => if mac { "Cmd+Shift+L" } else { "Ctrl+Shift+L" },
        C::ToggleComment => if mac { "Cmd+/" } else { "Ctrl+/" },
        C::Indent => if mac { "Cmd+]" } else { "Ctrl+]" },
        C::Outdent => if mac { "Cmd+[" } else { "Ctrl+[" },
        C::MoveLinesUp => "Alt+Up",
        C::MoveLinesDown => "Alt+Down",
        C::CopyLinesUp => "Shift+Alt+Up",
        C::CopyLinesDown => "Shift+Alt+Down",
        C::DeleteLines => if mac { "Cmd+Shift+K" } else { "Ctrl+Shift+K" },
        C::InsertLineBelow => if mac { "Cmd+Enter" } else { "Ctrl+Enter" },
        C::AddCaretAbove => if mac { "Cmd+Alt+Up" } else { "Ctrl+Alt+Up" },
        C::AddCaretBelow => if mac { "Cmd+Alt+Down" } else { "Ctrl+Alt+Down" },
        C::Fold => if mac { "Cmd+Alt+[" } else { "Ctrl+Shift+[" },
        C::Unfold => if mac { "Cmd+Alt+]" } else { "Ctrl+Shift+]" },
        C::JumpToBracket => if mac { "Cmd+Shift+\\" } else { "Ctrl+Shift+\\" },
        C::WordWrap => "Alt+Z",
        C::Complete => "Ctrl+Space",
        C::GoToDefinition => "F12",
        C::Save => if mac { "Cmd+S" } else { "Ctrl+S" },
    }
}

/// The command of a key press in the key set `keys`, if it is one.
/// The edit keys (copy, paste, undo...) are not here: they are
/// `renderfi::EditKeys::command`. Tab and Shift+Tab are typing (Tab
/// inserts an indent when nothing is selected) and stay in the editor.
pub fn command_of(keys: EditKeys, key: &Key, m: Modifiers) -> Option<CodeCommand> {
    use CodeCommand as C;
    let mac = keys == EditKeys::Mac;
    // the command key: Cmd on a Mac; Ctrl (or Super) on a PC
    let cmd = if mac { m.logo } else { m.ctrl || m.logo };
    let (shift, alt) = (m.shift, m.alt);
    let plain = !cmd && !alt && !m.ctrl;
    Some(match key {
        Key::Char(c) => {
            let c = c.to_ascii_lowercase();
            match c {
                'f' if cmd && alt && mac && !shift => C::Replace,
                'f' if cmd && !alt && !shift => C::Find,
                'h' if cmd && !alt && !shift => C::Replace,
                'g' if m.ctrl && !m.logo && !alt && !shift => C::GoToLine,
                'g' if mac && cmd && !alt => if shift { C::FindPrevious } else { C::FindNext },
                'd' if cmd && !alt && !shift => C::AddNextMatch,
                'l' if cmd && shift && !alt => C::SelectAllMatches,
                '/' if cmd && !alt => C::ToggleComment,
                'k' if cmd && shift && !alt => C::DeleteLines,
                's' if cmd && !alt && !shift => C::Save,
                'z' if alt && !cmd && !m.ctrl && !shift => C::WordWrap,
                '[' if mac && cmd && alt => C::Fold,
                ']' if mac && cmd && alt => C::Unfold,
                '[' if !mac && cmd && shift && !alt => C::Fold,
                ']' if !mac && cmd && shift && !alt => C::Unfold,
                '[' if cmd && !shift && !alt => C::Outdent,
                ']' if cmd && !shift && !alt => C::Indent,
                '\\' if cmd && shift && !alt => C::JumpToBracket,
                ' ' if m.ctrl && !alt && !shift => C::Complete,
                _ => return None,
            }
        }
        Key::F(3) if !cmd && !alt => if shift { C::FindPrevious } else { C::FindNext },
        Key::F(12) if plain && !shift => C::GoToDefinition,
        Key::Up | Key::Down => {
            let up = *key == Key::Up;
            match () {
                _ if cmd && alt && !shift => if up { C::AddCaretAbove } else { C::AddCaretBelow },
                _ if alt && shift && !cmd && !m.ctrl => if up { C::CopyLinesUp } else { C::CopyLinesDown },
                _ if alt && !shift && !cmd && !m.ctrl => if up { C::MoveLinesUp } else { C::MoveLinesDown },
                _ => return None,
            }
        }
        Key::Enter if cmd && !alt && !shift => C::InsertLineBelow,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keys: EditKeys, s: &str) -> Option<CodeCommand> {
        let mut m = Modifiers::default();
        let mut key = None;
        for part in s.split('+') {
            match part {
                "Ctrl" => m.ctrl = true,
                "Cmd" => m.logo = true,
                "Alt" => m.alt = true,
                "Shift" => m.shift = true,
                "Up" => key = Some(Key::Up),
                "Down" => key = Some(Key::Down),
                "Enter" => key = Some(Key::Enter),
                "Space" => key = Some(Key::Char(' ')),
                f if f.starts_with('F') && f.len() > 1 => key = Some(Key::F(f[1..].parse().unwrap())),
                c => key = Some(Key::Char(c.chars().next().unwrap().to_ascii_lowercase())),
            }
        }
        command_of(keys, &key.unwrap(), m)
    }

    /// Every key a menu shows runs its command, in both key sets.
    #[test]
    fn shortcuts_run_their_commands() {
        for keys in [EditKeys::Pc, EditKeys::Mac] {
            for c in CodeCommand::ALL {
                let s = shortcut(keys, c);
                assert_eq!(press(keys, s), Some(c), "{keys:?}: {s}");
            }
        }
    }

    #[test]
    fn platform_keys() {
        use CodeCommand as C;
        assert_eq!(press(EditKeys::Pc, "Ctrl+H"), Some(C::Replace));
        assert_eq!(press(EditKeys::Mac, "Cmd+H"), Some(C::Replace));
        // Ctrl+F on a Mac is no shortcut (Cmd is)
        assert_eq!(press(EditKeys::Mac, "Ctrl+F"), None);
        assert_eq!(press(EditKeys::Mac, "F3"), Some(C::FindNext));
        assert_eq!(press(EditKeys::Pc, "Ctrl+G"), Some(C::GoToLine));
        assert_eq!(press(EditKeys::Pc, "Ctrl+Shift+F"), None);
        assert_eq!(press(EditKeys::Pc, "Alt+Up"), Some(C::MoveLinesUp));
    }
}
