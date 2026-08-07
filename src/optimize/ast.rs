use tree_sitter::{Language, Parser};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageHint {
    Rust,
    Go,
    Python,
    JavaScript,
    TypeScript,
}

impl LanguageHint {
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim().to_ascii_lowercase().as_str() {
            "rs" | "rust" => Some(Self::Rust),
            "go" | "golang" => Some(Self::Go),
            "py" | "python" => Some(Self::Python),
            "js" | "javascript" => Some(Self::JavaScript),
            "ts" | "tsx" | "typescript" => Some(Self::TypeScript),
            _ => None,
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Go => "go",
            Self::Python => "python",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AstCompressionResult {
    pub code: String,
    pub compactions: usize,
}

#[derive(Debug)]
struct Replacement {
    start: usize,
    end: usize,
    content: String,
}

pub fn compress_code(
    language: Option<LanguageHint>,
    code: &str,
    min_lines: usize,
    min_bytes: usize,
) -> AstCompressionResult {
    let Some(language) = language else {
        return AstCompressionResult {
            code: code.to_owned(),
            compactions: 0,
        };
    };

    let Some(parsed_language) = parser_language(language) else {
        return AstCompressionResult {
            code: code.to_owned(),
            compactions: 0,
        };
    };

    let mut parser = Parser::new();
    if parser.set_language(&parsed_language).is_err() {
        return AstCompressionResult {
            code: code.to_owned(),
            compactions: 0,
        };
    }

    let Some(tree) = parser.parse(code, None) else {
        return AstCompressionResult {
            code: code.to_owned(),
            compactions: 0,
        };
    };

    let mut replacements = Vec::new();
    collect_replacements(
        tree.root_node(),
        code,
        language,
        min_lines,
        min_bytes,
        &mut replacements,
    );

    if replacements.is_empty() {
        return AstCompressionResult {
            code: code.to_owned(),
            compactions: 0,
        };
    }

    replacements.sort_by_key(|replacement| replacement.start);
    let mut rewritten = code.to_owned();
    for replacement in replacements.iter().rev() {
        rewritten.replace_range(replacement.start..replacement.end, &replacement.content);
    }

    AstCompressionResult {
        code: rewritten,
        compactions: replacements.len(),
    }
}

fn collect_replacements(
    node: tree_sitter::Node<'_>,
    source: &str,
    language: LanguageHint,
    min_lines: usize,
    min_bytes: usize,
    replacements: &mut Vec<Replacement>,
) {
    if is_function_like(node.kind()) {
        if let Some(body) = function_body(node) {
            let lines = body
                .end_position()
                .row
                .saturating_sub(body.start_position().row)
                + 1;
            let bytes = body.end_byte().saturating_sub(body.start_byte());

            if lines >= min_lines && bytes >= min_bytes {
                let original = &source[body.start_byte()..body.end_byte()];
                replacements.push(Replacement {
                    start: body.start_byte(),
                    end: body.end_byte(),
                    content: hidden_body(language, original, lines),
                });
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_replacements(child, source, language, min_lines, min_bytes, replacements);
    }
}

fn function_body(node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
    node.child_by_field_name("body").or_else(|| {
        let mut cursor = node.walk();
        let body = node
            .named_children(&mut cursor)
            .find(|child| matches!(child.kind(), "block" | "statement_block" | "body" | "suite"));
        body
    })
}

fn is_function_like(kind: &str) -> bool {
    matches!(
        kind,
        "function_item"
            | "function_declaration"
            | "function_definition"
            | "method_definition"
            | "method_declaration"
            | "function"
            | "generator_function_declaration"
            | "lexical_declaration"
            | "arrow_function"
    )
}

fn hidden_body(language: LanguageHint, original: &str, lines: usize) -> String {
    match language {
        LanguageHint::Python => format!(
            "\n    # contextguard: implementation hidden ({} lines)\n",
            lines
        ),
        _ if original.trim_start().starts_with('{') => {
            format!(
                "{{ /* contextguard: implementation hidden ({} lines) */ }}",
                lines
            )
        }
        _ => format!(
            "/* contextguard: implementation hidden ({} lines) */",
            lines
        ),
    }
}

fn parser_language(language: LanguageHint) -> Option<Language> {
    match language {
        LanguageHint::Rust => Some(tree_sitter_rust::LANGUAGE.into()),
        LanguageHint::Go => Some(tree_sitter_go::LANGUAGE.into()),
        LanguageHint::Python => Some(tree_sitter_python::LANGUAGE.into()),
        LanguageHint::JavaScript => Some(tree_sitter_javascript::LANGUAGE.into()),
        LanguageHint::TypeScript => Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{compress_code, LanguageHint};

    #[test]
    fn compresses_large_rust_body() {
        let code = format!(
            "fn main() {{\n{}\n}}\n",
            (0..24)
                .map(|index| format!("println!(\"{}\");", index))
                .collect::<Vec<_>>()
                .join("\n")
        );

        let result = compress_code(Some(LanguageHint::Rust), &code, 5, 20);
        assert!(result.code.contains("contextguard: implementation hidden"));
        assert_eq!(result.compactions, 1);
    }
}
