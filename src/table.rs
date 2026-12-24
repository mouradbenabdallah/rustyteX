// Tables as rows of cells, converted from and to LaTeX.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    fn letter(self) -> char {
        match self {
            Self::Left => 'l',
            Self::Center => 'c',
            Self::Right => 'r',
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Left => Self::Center,
            Self::Center => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
    pub columns: Vec<Align>,
    /// Separates the first row with a line.
    pub header: bool,
    pub caption: String,
}

impl Table {
    pub fn new(rows: usize, columns: usize) -> Self {
        Self { rows: vec![vec![String::new(); columns]; rows], columns: vec![Align::Left; columns], header: true, caption: String::new() }
    }

    pub fn add_row(&mut self) {
        self.rows.push(vec![String::new(); self.columns.len()]);
    }

    pub fn add_column(&mut self) {
        self.columns.push(Align::Left);
        for row in &mut self.rows {
            row.push(String::new());
        }
    }

    pub fn remove_row(&mut self, index: usize) {
        if self.rows.len() > 1 {
            self.rows.remove(index);
        }
    }

    pub fn remove_column(&mut self, index: usize) {
        if self.columns.len() > 1 {
            self.columns.remove(index);
            for row in &mut self.rows {
                row.remove(index);
            }
        }
    }

    /// Fills cells from copied spreadsheet cells, starting at a row and column.
    pub fn paste(&mut self, text: &str, row: usize, column: usize) {
        let text = text.replace("\r\n", "\n");
        for (r, line) in text.trim_end_matches('\n').split('\n').enumerate() {
            for (c, cell) in line.split('\t').enumerate() {
                while self.rows.len() <= row + r {
                    self.add_row();
                }
                while self.columns.len() <= column + c {
                    self.add_column();
                }
                self.rows[row + r][column + c] = cell.trim().to_owned();
            }
        }
        // Numbers read best aligned to the right.
        for c in column..self.columns.len() {
            let mut cells = self.rows.iter().skip(1).map(|r| r[c].trim()).filter(|t| !t.is_empty()).peekable();
            let number = |t: &str| t.trim_end_matches('%').replace([',', ' '], ".").parse::<f64>().is_ok();
            if cells.peek().is_some() && cells.all(number) {
                self.columns[c] = Align::Right;
            }
        }
    }

    pub fn to_latex(&self, floating: bool) -> String {
        let letters: String = self.columns.iter().map(|a| a.letter()).collect();
        let mut body = format!("\\begin{{tabular}}{{{letters}}}\n  \\toprule\n");
        for (i, row) in self.rows.iter().enumerate() {
            let cells: Vec<String> = row.iter().map(|c| escape(c)).collect();
            body.push_str(&format!("  {} \\\\\n", cells.join(" & ")));
            if i == 0 && self.header && self.rows.len() > 1 {
                body.push_str("  \\midrule\n");
            }
        }
        body.push_str("  \\bottomrule\n\\end{tabular}");
        if !floating {
            return body;
        }
        let caption = self.caption.trim();
        let caption = if caption.is_empty() { String::new() } else { format!("  \\caption{{{}}}\n", escape(caption)) };
        let body = body.replace('\n', "\n  ");
        format!("\\begin{{table}}[htbp]\n  \\centering\n{caption}  {body}\n\\end{{table}}")
    }

    /// Reads a simple `tabular` environment. None if it uses features the editor does not have.
    fn from_latex(columns: &str, body: &str) -> Option<Self> {
        if ["\\multicolumn", "\\multirow", "\\begin", "\\cline", "\\cmidrule"].iter().any(|c| body.contains(c)) {
            return None;
        }
        let mut aligns = Vec::new();
        for c in columns.chars() {
            match c {
                'l' => aligns.push(Align::Left),
                'c' => aligns.push(Align::Center),
                'r' => aligns.push(Align::Right),
                '|' | ' ' => {}
                _ => return None,
            }
        }
        if aligns.is_empty() {
            return None;
        }
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut header = false;
        for (i, part) in body.split("\\\\").enumerate() {
            let mut text = part.trim().to_owned();
            for rule in ["\\toprule", "\\midrule", "\\bottomrule", "\\hline"] {
                header |= i == 1 && ["\\midrule", "\\hline"].contains(&rule) && text.starts_with(rule);
                text = text.replace(rule, "");
            }
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let mut cells = vec![String::new()];
            let mut escaped = false;
            for c in text.chars() {
                match c {
                    '&' if !escaped => cells.push(String::new()),
                    '\n' => cells.last_mut()?.push(' '),
                    c => cells.last_mut()?.push(c),
                }
                escaped = c == '\\' && !escaped;
            }
            if cells.len() > aligns.len() {
                return None;
            }
            cells.resize(aligns.len(), String::new());
            rows.push(cells.into_iter().map(|c| c.trim().to_owned()).collect());
        }
        if rows.is_empty() {
            rows.push(vec![String::new(); aligns.len()]);
        }
        Some(Self { rows, columns: aligns, header, caption: String::new() })
    }

    /// The table around a position in a text, and its `tabular` environment.
    pub fn at(text: &str, position: usize) -> Option<(Self, Range<usize>)> {
        const BEGIN: &str = "\\begin{tabular}";
        const END: &str = "\\end{tabular}";
        let start = text[..position].rfind(BEGIN)?;
        let end = start + text[start..].find(END)? + END.len();
        if position > end {
            return None;
        }
        let inner = &text[start + BEGIN.len()..end - END.len()];
        let (columns, body) = inner.strip_prefix('{')?.split_once('}')?;
        Some((Self::from_latex(columns, body)?, start..end))
    }
}

/// Whether a position is inside any table.
pub fn inside(text: &str, position: usize) -> bool {
    let before = &text[..position];
    before.rfind("\\begin{tabular").is_some_and(|i| !before[i..].contains("\\end{tabular"))
}

/// Escapes characters that would break a table, but keeps LaTeX and formulas.
fn escape(text: &str) -> String {
    let formulas = text.matches('$').count().is_multiple_of(2);
    let mut out = String::new();
    let mut math = false;
    let mut escaped = false;
    for c in text.trim().chars() {
        let special = match c {
            '$' if formulas && !escaped => {
                math = !math;
                false
            }
            '&' | '%' | '#' | '$' => true,
            '_' => !math,
            _ => false,
        };
        if special && !escaped {
            out.push('\\');
        }
        out.push(if c == '\n' { ' ' } else { c });
        escaped = c == '\\' && !escaped;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreadsheet_cells_become_a_latex_table() {
        let mut table = Table::new(1, 1);
        table.paste("Name\tShare\r\nA & B\t50%\r\nC_1\t7,5\r\n", 0, 0);
        assert_eq!(table.columns, [Align::Left, Align::Right]);
        let latex = table.to_latex(false);
        assert_eq!(
            latex,
            "\\begin{tabular}{lr}\n  \\toprule\n  Name & Share \\\\\n  \\midrule\n  A \\& B & 50\\% \\\\\n  C\\_1 & 7,5 \\\\\n  \\bottomrule\n\\end{tabular}"
        );
        let text = format!("before {latex} after");
        let (again, range) = Table::at(&text, 40).unwrap();
        assert_eq!(&text[range], latex);
        assert_eq!(again.to_latex(false), latex, "editing again must not change anything");
        assert!(Table::at(&text, 2).is_none() && Table::at(&text, text.len()).is_none());
    }

    #[test]
    fn keeps_formulas_and_refuses_complex_tables() {
        assert_eq!(escape("$x_1$ and \\textbf{a} 5$"), "\\$x\\_1\\$ and \\textbf{a} 5\\$");
        assert_eq!(escape("$x_1$ \\% done"), "$x_1$ \\% done");
        let text = "\\begin{tabular}{l|p{2cm}}a\\end{tabular}";
        assert!(Table::at(text, 20).is_none());
        let text = "\\begin{tabular}{ll}\\multicolumn{2}{c}{a}\\end{tabular}";
        assert!(Table::at(text, 20).is_none());
    }
}
