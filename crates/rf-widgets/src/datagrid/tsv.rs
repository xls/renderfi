//! Ranges of cells as text: tab separated values, the format spreadsheets
//! put on the clipboard. A cell with a tab, a line break or a quote is put
//! in double quotes, with quotes inside doubled.

/// Add one cell to a line of TSV.
pub fn push_cell(out: &mut String, cell: &str) {
    if cell.contains(['\t', '\n', '\r', '"']) {
        out.push('"');
        out.push_str(&cell.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(cell);
    }
}

/// Rows of cells as TSV. Lines end with `\n`, the last one too.
pub fn to_tsv<S: AsRef<str>>(rows: &[Vec<S>]) -> String {
    let mut out = String::new();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                out.push('\t');
            }
            push_cell(&mut out, cell.as_ref());
        }
        out.push('\n');
    }
    out
}

/// Read TSV into rows of cells. Takes `\n` and `\r\n` line ends; a last
/// line end makes no empty row.
pub fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut any = false; // something was read for the current row
    while let Some(ch) = chars.next() {
        any = true;
        if quoted {
            match ch {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = false,
                _ => cell.push(ch),
            }
            continue;
        }
        match ch {
            '"' if cell.is_empty() => quoted = true,
            '\t' => row.push(std::mem::take(&mut cell)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
                any = false;
            }
            _ => cell.push(ch),
        }
    }
    if any {
        row.push(cell);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let rows = vec![vec!["a".to_string(), "b\tc".into(), "say \"hi\"".into()], vec!["".into(), "two\nlines".into(), "".into()]];
        let text = to_tsv(&rows);
        assert_eq!(text, "a\t\"b\tc\"\t\"say \"\"hi\"\"\"\n\t\"two\nlines\"\t\n");
        assert_eq!(parse_tsv(&text), rows);
        assert_eq!(parse_tsv("1\t2\r\n3\t4"), vec![vec!["1", "2"], vec!["3", "4"]]);
        assert!(parse_tsv("").is_empty());
    }
}
