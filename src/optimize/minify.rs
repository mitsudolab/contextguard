use once_cell::sync::Lazy;
use regex::Regex;

use super::ast::LanguageHint;

static FENCED_CODE_BLOCK: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?s)```(?P<lang>[A-Za-z0-9_+-]*)\n(?P<code>.*?)\n```").expect("valid fence regex")
});

static BLOCK_COMMENT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?s)/\*.*?\*/").expect("valid block comment regex"));

pub fn contains_fenced_code(text: &str) -> bool {
    FENCED_CODE_BLOCK.is_match(text)
}

pub fn rewrite_fenced_code_blocks<F>(text: &str, mut rewrite: F) -> String
where
    F: FnMut(Option<LanguageHint>, &str) -> String,
{
    let mut rewritten = String::with_capacity(text.len());
    let mut last_end = 0;

    for captures in FENCED_CODE_BLOCK.captures_iter(text) {
        let matched = captures.get(0).expect("full match");
        let language = captures
            .name("lang")
            .and_then(|value| LanguageHint::from_tag(value.as_str()));
        let code = captures
            .name("code")
            .map(|value| value.as_str())
            .unwrap_or_default();

        rewritten.push_str(&text[last_end..matched.start()]);
        rewritten.push_str("```");
        if let Some(lang) = language {
            rewritten.push_str(lang.tag());
        }
        rewritten.push('\n');
        rewritten.push_str(&rewrite(language, code));
        rewritten.push_str("\n```");
        last_end = matched.end();
    }

    rewritten.push_str(&text[last_end..]);
    rewritten
}

pub fn minify_code(language: Option<LanguageHint>, code: &str) -> String {
    let without_block_comments = BLOCK_COMMENT.replace_all(code, "");
    let mut lines = Vec::new();

    for raw_line in without_block_comments.lines() {
        let line = strip_line_comment(language, raw_line).trim_end();
        if line.trim().is_empty() {
            continue;
        }

        lines.push(collapse_spaces(line));
    }

    lines.join("\n")
}

fn strip_line_comment(language: Option<LanguageHint>, line: &str) -> &str {
    let comment_markers: &[&str] = match language {
        Some(LanguageHint::Python) => &["#"],
        _ => &["//", "#"],
    };

    let mut cutoff = line.len();
    for marker in comment_markers {
        if let Some(index) = line.find(marker) {
            cutoff = cutoff.min(index);
        }
    }

    &line[..cutoff]
}

fn collapse_spaces(line: &str) -> String {
    let mut compact = String::with_capacity(line.len());
    let mut previous_was_space = false;

    for ch in line.trim().chars() {
        if ch.is_whitespace() {
            if !previous_was_space {
                compact.push(' ');
            }
            previous_was_space = true;
        } else {
            compact.push(ch);
            previous_was_space = false;
        }
    }

    compact
}

#[cfg(test)]
mod tests {
    use super::minify_code;
    use crate::optimize::ast::LanguageHint;

    #[test]
    fn removes_trivial_comments_and_blanks() {
        let source = r#"
// heading
fn main() {   // inline note
    println!("hi");
}
"#;
        let result = minify_code(Some(LanguageHint::Rust), source);
        assert_eq!(result, "fn main() {\nprintln!(\"hi\");\n}");
    }
}
