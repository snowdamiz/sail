//! Pure-Rust Markdown parser, syntax tokenizer, and unified diff parser for GPUI rendering.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    Strike(String),
    Code(String),
    Link { label: String, url: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading {
        level: u8,
        spans: Vec<InlineSpan>,
    },
    Paragraph(Vec<InlineSpan>),
    CodeBlock {
        lang: String,
        code: String,
        index: usize,
    },
    Blockquote(Vec<Vec<InlineSpan>>),
    BulletList(Vec<Vec<InlineSpan>>),
    OrderedList {
        start: usize,
        items: Vec<Vec<InlineSpan>>,
    },
    Table {
        headers: Vec<Vec<InlineSpan>>,
        rows: Vec<Vec<Vec<InlineSpan>>>,
    },
    ThematicBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxKind {
    Plain,
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeToken {
    pub kind: SyntaxKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Hunk,
    Metadata,
    Add,
    Delete,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
    pub old_line: Option<u64>,
    pub new_line: Option<u64>,
}

/// Parse Markdown into structured blocks suitable for rich GPUI rendering.
pub fn parse_markdown(input: &str) -> Vec<MarkdownBlock> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;
    let mut code_index = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block (``` or ~~~)
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = &trimmed[..3];
            let lang = trimmed[3..].trim().to_owned();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1; // skip closing fence
            }
            blocks.push(MarkdownBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
                index: code_index,
            });
            code_index += 1;
            continue;
        }

        // Thematic break
        if is_thematic_break(trimmed) {
            blocks.push(MarkdownBlock::ThematicBreak);
            i += 1;
            continue;
        }

        // ATX Heading
        if let Some((level, rest)) = parse_heading(trimmed) {
            blocks.push(MarkdownBlock::Heading {
                level,
                spans: parse_inlines(rest),
            });
            i += 1;
            continue;
        }

        // GFM Table
        if line.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1]) {
            let headers = split_table_row(line)
                .into_iter()
                .map(parse_inlines)
                .collect();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                rows.push(
                    split_table_row(lines[i])
                        .into_iter()
                        .map(parse_inlines)
                        .collect(),
                );
                i += 1;
            }
            blocks.push(MarkdownBlock::Table { headers, rows });
            continue;
        }

        // Blockquote
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                let stripped = lines[i].trim().trim_start_matches('>').trim_start();
                quote_lines.push(parse_inlines(stripped));
                i += 1;
            }
            blocks.push(MarkdownBlock::Blockquote(quote_lines));
            continue;
        }

        // Bullet list
        if is_bullet_line(trimmed) {
            let mut items = Vec::new();
            while i < lines.len() && is_bullet_line(lines[i].trim()) {
                let content = lines[i].trim()[2..].trim_start();
                items.push(parse_inlines(content));
                i += 1;
            }
            blocks.push(MarkdownBlock::BulletList(items));
            continue;
        }

        // Ordered list
        if let Some((start_num, first_content)) = parse_ordered_line(trimmed) {
            let mut items = vec![parse_inlines(first_content)];
            i += 1;
            while i < lines.len() {
                if let Some((_, content)) = parse_ordered_line(lines[i].trim()) {
                    items.push(parse_inlines(content));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::OrderedList {
                start: start_num,
                items,
            });
            continue;
        }

        // Paragraph: coalesce consecutive plain lines until next block boundary.
        let mut para = Vec::new();
        while i < lines.len() {
            let cur = lines[i];
            let cur_trimmed = cur.trim();
            if cur_trimmed.is_empty()
                || cur_trimmed.starts_with("```")
                || cur_trimmed.starts_with("~~~")
                || cur_trimmed.starts_with('>')
                || is_thematic_break(cur_trimmed)
                || parse_heading(cur_trimmed).is_some()
                || is_bullet_line(cur_trimmed)
                || parse_ordered_line(cur_trimmed).is_some()
                || (cur.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1]))
            {
                break;
            }
            para.push(cur);
            i += 1;
        }
        blocks.push(MarkdownBlock::Paragraph(parse_inlines(&para.join("\n"))));
    }

    blocks
}

fn is_thematic_break(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let bytes = trimmed.as_bytes();
    let ch = bytes[0];
    if !matches!(ch, b'-' | b'*' | b'_') {
        return false;
    }
    let count = trimmed.chars().filter(|c| *c as u8 == ch).count();
    let only_ch_and_space = trimmed.chars().all(|c| c == ch as char || c == ' ');
    only_ch_and_space && count >= 3
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if rest.starts_with(' ') || rest.is_empty() {
        Some((hashes as u8, rest.trim()))
    } else {
        None
    }
}

fn is_bullet_line(trimmed: &str) -> bool {
    trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ")
}

fn parse_ordered_line(trimmed: &str) -> Option<(usize, &str)> {
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 6 {
        return None;
    }
    let rest = &trimmed[digits..];
    if let Some(after) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
        let num = trimmed[..digits].parse::<usize>().ok()?;
        Some((num, after.trim_start()))
    } else {
        None
    }
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('-') {
        return false;
    }
    let cells = split_table_row(trimmed);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let c = cell.trim();
            !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')) && c.contains('-')
        })
}

fn split_table_row(line: &str) -> Vec<&str> {
    let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
    trimmed.split('|').map(str::trim).collect()
}

pub fn parse_inlines(input: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    let flush_text = |buf: &mut String, out: &mut Vec<InlineSpan>| {
        if !buf.is_empty() {
            out.push(InlineSpan::Text(std::mem::take(buf)));
        }
    };

    while i < chars.len() {
        // Inline code `...`
        if chars[i] == '`'
            && let Some(end) = (i + 1..chars.len()).find(|&j| chars[j] == '`')
        {
            flush_text(&mut buf, &mut out);
            let code: String = chars[i + 1..end].iter().collect();
            out.push(InlineSpan::Code(code));
            i = end + 1;
            continue;
        }

        // Bold **...**
        if i + 1 < chars.len()
            && chars[i] == '*'
            && chars[i + 1] == '*'
            && let Some(end) = find_double(&chars, i + 2, '*')
        {
            flush_text(&mut buf, &mut out);
            let content: String = chars[i + 2..end].iter().collect();
            out.push(InlineSpan::Bold(content));
            i = end + 2;
            continue;
        }

        // Strikethrough ~~...~~
        if i + 1 < chars.len()
            && chars[i] == '~'
            && chars[i + 1] == '~'
            && let Some(end) = find_double(&chars, i + 2, '~')
        {
            flush_text(&mut buf, &mut out);
            let content: String = chars[i + 2..end].iter().collect();
            out.push(InlineSpan::Strike(content));
            i = end + 2;
            continue;
        }

        // Italic *...*
        if chars[i] == '*'
            && (i + 1 < chars.len() && chars[i + 1] != ' ' && chars[i + 1] != '*')
            && let Some(end) = (i + 1..chars.len()).find(|&j| chars[j] == '*')
        {
            flush_text(&mut buf, &mut out);
            let content: String = chars[i + 1..end].iter().collect();
            out.push(InlineSpan::Italic(content));
            i = end + 1;
            continue;
        }

        // Markdown link [label](url)
        if chars[i] == '['
            && let Some((label, url, next_i)) = parse_link(&chars, i)
        {
            flush_text(&mut buf, &mut out);
            out.push(InlineSpan::Link { label, url });
            i = next_i;
            continue;
        }

        buf.push(chars[i]);
        i += 1;
    }

    flush_text(&mut buf, &mut out);
    if out.is_empty() {
        out.push(InlineSpan::Text(String::new()));
    }
    out
}

fn find_double(chars: &[char], start: usize, marker: char) -> Option<usize> {
    let mut j = start;
    while j + 1 < chars.len() {
        if chars[j] == marker && chars[j + 1] == marker {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn parse_link(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let close_bracket = (start + 1..chars.len()).find(|&j| chars[j] == ']')?;
    if close_bracket + 1 >= chars.len() || chars[close_bracket + 1] != '(' {
        return None;
    }
    let close_paren = (close_bracket + 2..chars.len()).find(|&j| chars[j] == ')')?;
    let label: String = chars[start + 1..close_bracket].iter().collect();
    let url: String = chars[close_bracket + 2..close_paren].iter().collect();
    if url.is_empty() {
        return None;
    }
    Some((label, url, close_paren + 1))
}

pub fn spans_to_plain_text(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for span in spans {
        match span {
            InlineSpan::Text(t)
            | InlineSpan::Bold(t)
            | InlineSpan::Italic(t)
            | InlineSpan::Strike(t)
            | InlineSpan::Code(t) => out.push_str(t),
            InlineSpan::Link { label, .. } => out.push_str(label),
        }
    }
    out
}

/// Lightweight per-line syntax highlighter for code blocks across common languages.
pub fn highlight_code_line(lang: &str, line: &str) -> Vec<CodeToken> {
    let lang_lower = lang.trim().to_ascii_lowercase();
    let trimmed = line.trim_start();
    if matches!(lang_lower.as_str(), "diff" | "patch") {
        let kind = if line.starts_with('+') && !line.starts_with("+++") {
            SyntaxKind::String
        } else if line.starts_with('-') && !line.starts_with("---") {
            SyntaxKind::Keyword
        } else if line.starts_with("@@") {
            SyntaxKind::Type
        } else {
            SyntaxKind::Plain
        };
        return vec![CodeToken {
            kind,
            text: line.to_owned(),
        }];
    }
    if trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with("--") {
        return vec![CodeToken {
            kind: SyntaxKind::Comment,
            text: line.to_owned(),
        }];
    }

    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Line comment mid-line
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            tokens.push(CodeToken {
                kind: SyntaxKind::Comment,
                text: line[i..].to_owned(),
            });
            break;
        }
        // String literal
        if matches!(bytes[i], b'"' | b'\'' | b'`') {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push(CodeToken {
                kind: SyntaxKind::String,
                text: line[start..i].to_owned(),
            });
            continue;
        }
        // Number
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_'))
            {
                i += 1;
            }
            tokens.push(CodeToken {
                kind: SyntaxKind::Number,
                text: line[start..i].to_owned(),
            });
            continue;
        }
        // Identifier / keyword / type / function
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            let kind = if is_keyword(&lang_lower, word) {
                SyntaxKind::Keyword
            } else if bytes.get(i) == Some(&b'(') {
                SyntaxKind::Function
            } else if word.chars().next().is_some_and(char::is_uppercase) {
                SyntaxKind::Type
            } else {
                SyntaxKind::Plain
            };
            tokens.push(CodeToken {
                kind,
                text: word.to_owned(),
            });
            continue;
        }
        // Punctuation / whitespace / non-ASCII UTF-8 char
        let start = i;
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
        while i < bytes.len()
            && !bytes[i].is_ascii_alphanumeric()
            && !matches!(bytes[i], b'_' | b'"' | b'\'' | b'`' | b'/')
        {
            let step = line[i..].chars().next().map_or(1, char::len_utf8);
            i += step;
        }
        tokens.push(CodeToken {
            kind: SyntaxKind::Plain,
            text: line[start..i].to_owned(),
        });
    }

    if tokens.is_empty() {
        tokens.push(CodeToken {
            kind: SyntaxKind::Plain,
            text: String::new(),
        });
    }
    tokens
}

fn is_keyword(lang: &str, word: &str) -> bool {
    let common = matches!(
        word,
        "if" | "else"
            | "for"
            | "while"
            | "return"
            | "true"
            | "false"
            | "null"
            | "async"
            | "await"
            | "in"
            | "as"
            | "break"
            | "continue"
    );
    if common {
        return true;
    }
    match lang {
        "rs" | "rust" => matches!(
            word,
            "fn" | "let"
                | "mut"
                | "pub"
                | "struct"
                | "enum"
                | "impl"
                | "trait"
                | "use"
                | "mod"
                | "match"
                | "const"
                | "static"
                | "self"
                | "Self"
                | "where"
                | "move"
                | "ref"
                | "loop"
                | "crate"
                | "super"
        ),
        "ts" | "tsx" | "js" | "jsx" | "typescript" | "javascript" => matches!(
            word,
            "function"
                | "const"
                | "let"
                | "var"
                | "export"
                | "import"
                | "from"
                | "type"
                | "interface"
                | "class"
                | "new"
                | "extends"
                | "implements"
                | "readonly"
                | "undefined"
                | "throw"
                | "try"
                | "catch"
                | "switch"
                | "case"
        ),
        "py" | "python" => matches!(
            word,
            "def"
                | "class"
                | "import"
                | "from"
                | "elif"
                | "None"
                | "True"
                | "False"
                | "with"
                | "yield"
                | "lambda"
                | "pass"
                | "raise"
                | "try"
                | "except"
        ),
        "sh" | "bash" | "zsh" | "shell" => matches!(
            word,
            "set" | "export" | "local" | "then" | "fi" | "do" | "done" | "case" | "esac" | "echo"
        ),
        _ => matches!(
            word,
            "fn" | "let" | "const" | "function" | "export" | "import" | "struct" | "class" | "def"
        ),
    }
}

/// Parse a unified diff string into classified diff lines.
pub fn parse_unified_diff(diff: &str) -> Vec<DiffLine> {
    parse_diff_lines(Some(diff), None, None)
}

fn hunk_range(field: &str, prefix: char) -> Option<(u64, u64)> {
    let range = field.strip_prefix(prefix)?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    let start = start.parse::<u64>().ok()?;
    let count = count.parse::<u64>().ok()?;
    if count > 0 && (start == 0 || start.checked_add(count - 1).is_none()) {
        return None;
    }
    Some((start, count))
}

#[derive(Clone, Copy)]
struct DiffHunk {
    old: (u64, u64),
    new: (u64, u64),
}

impl DiffHunk {
    fn parse(line: &str) -> Option<Self> {
        let mut header = line.split_whitespace();
        if header.next()? != "@@" {
            return None;
        }
        let old = hunk_range(header.next()?, '-')?;
        let new = hunk_range(header.next()?, '+')?;
        (header.next()? == "@@").then_some(Self { old, new })
    }

    fn line(range: &mut (u64, u64)) -> Option<u64> {
        let (number, remaining) = range;
        if *remaining == 0 {
            return None;
        }
        let current = *number;
        *remaining -= 1;
        if *remaining > 0 {
            *number += 1;
        }
        Some(current)
    }
}

/// Parse a unified diff string or synthesize a compact diff from `old_str` and `new_str`.
pub fn parse_diff_lines(
    diff_str: Option<&str>,
    old_str: Option<&str>,
    new_str: Option<&str>,
) -> Vec<DiffLine> {
    if let Some(diff) = diff_str.filter(|s| !s.trim().is_empty()) {
        let mut hunk = None;
        return diff
            .lines()
            .map(|line| {
                let (kind, old_line, new_line) = if line.starts_with("@@") {
                    hunk = DiffHunk::parse(line);
                    (DiffLineKind::Hunk, None, None)
                } else if line == "\\ No newline at end of file" {
                    (DiffLineKind::Metadata, None, None)
                } else if let Some(active) = hunk.as_mut() {
                    let result = match line.as_bytes().first() {
                        Some(b'+') if active.new.1 > 0 => {
                            (DiffLineKind::Add, None, DiffHunk::line(&mut active.new))
                        }
                        Some(b'-') if active.old.1 > 0 => {
                            (DiffLineKind::Delete, DiffHunk::line(&mut active.old), None)
                        }
                        Some(b' ') if active.old.1 > 0 && active.new.1 > 0 => (
                            DiffLineKind::Context,
                            DiffHunk::line(&mut active.old),
                            DiffHunk::line(&mut active.new),
                        ),
                        _ => (DiffLineKind::Metadata, None, None),
                    };
                    if active.old.1 == 0 && active.new.1 == 0 || result.0 == DiffLineKind::Metadata
                    {
                        hunk = None;
                    }
                    result
                } else if line.starts_with("+++ ")
                    || line.starts_with("--- ")
                    || line.starts_with("diff --git ")
                    || line.starts_with("index ")
                {
                    (DiffLineKind::Metadata, None, None)
                } else if line.starts_with('+') {
                    (DiffLineKind::Add, None, None)
                } else if line.starts_with('-') {
                    (DiffLineKind::Delete, None, None)
                } else {
                    (DiffLineKind::Context, None, None)
                };
                DiffLine {
                    kind,
                    text: line.to_owned(),
                    old_line,
                    new_line,
                }
            })
            .collect();
    }

    let mut out = Vec::new();
    if let Some(old) = old_str {
        for (index, line) in old.lines().enumerate() {
            out.push(DiffLine {
                kind: DiffLineKind::Delete,
                text: format!("-{line}"),
                old_line: Some(index as u64 + 1),
                new_line: None,
            });
        }
    }
    if let Some(new) = new_str {
        for (index, line) in new.lines().enumerate() {
            out.push(DiffLine {
                kind: DiffLineKind::Add,
                text: format!("+{line}"),
                old_line: None,
                new_line: Some(index as u64 + 1),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_lists_tables_and_code_blocks() {
        let md = "\
# Overview

Here is **bold**, *italic*, ~~old~~, `code`, and [Sail](https://example.test).

```rust
pub fn sum(a: i32, b: i32) -> i32 {
    // add two values
    a + b
}
```

- First item
- Second item

| Col A | Col B |
| --- | --- |
| 1 | 2 |
";
        let blocks = parse_markdown(md);
        assert!(matches!(
            &blocks[0],
            MarkdownBlock::Heading { level: 1, .. }
        ));
        assert!(matches!(&blocks[1], MarkdownBlock::Paragraph(spans) if spans.len() >= 9));
        assert!(matches!(
            &blocks[2],
            MarkdownBlock::CodeBlock { lang, index: 0, .. } if lang == "rust"
        ));
        assert!(matches!(&blocks[3], MarkdownBlock::BulletList(items) if items.len() == 2));
        assert!(
            matches!(&blocks[4], MarkdownBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1)
        );
    }

    #[test]
    fn highlights_rust_and_parses_unified_diff() {
        let tokens = highlight_code_line("rust", "pub fn add(x: usize) -> usize { 42 }");
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == SyntaxKind::Keyword && t.text == "pub")
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == SyntaxKind::Function && t.text == "add")
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == SyntaxKind::Number && t.text == "42")
        );

        let diff = parse_diff_lines(Some("@@ -1,2 +1,2 @@\n-old\n+new\n ctx"), None, None);
        assert_eq!(diff.len(), 4);
        assert_eq!(diff[0].kind, DiffLineKind::Hunk);
        assert_eq!(diff[1].kind, DiffLineKind::Delete);
        assert_eq!(diff[2].kind, DiffLineKind::Add);
        assert_eq!(diff[3].kind, DiffLineKind::Context);
    }

    #[test]
    fn unified_diff_tracks_both_line_numbers_and_distinguishes_headers_from_content() {
        let lines = parse_unified_diff(concat!(
            "diff --git a/sample b/sample\n",
            "--- a/sample\n+++ b/sample\n",
            "@@ -4,2 +7,2 @@ section\n",
            "--- old literal\n+++ new literal\n shared\n",
            "\\ No newline at end of file\n",
            "@@ -20,0 +24 @@\n+new line\n",
            "@@ -40 +44,0 @@\n-old line\n",
        ));
        let observed = lines
            .iter()
            .map(|line| (line.kind, line.old_line, line.new_line))
            .collect::<Vec<_>>();
        use DiffLineKind::*;
        assert_eq!(
            observed,
            vec![
                (Metadata, None, None),
                (Metadata, None, None),
                (Metadata, None, None),
                (Hunk, None, None),
                (Delete, Some(4), None),
                (Add, None, Some(7)),
                (Context, Some(5), Some(8)),
                (Metadata, None, None),
                (Hunk, None, None),
                (Add, None, Some(24)),
                (Hunk, None, None),
                (Delete, Some(40), None),
            ]
        );
    }

    #[test]
    fn malformed_patch_ranges_never_invent_line_numbers() {
        let lines = parse_unified_diff("@@ -0,1 +18446744073709551615,2 @@\n-old\n+new");
        assert!(
            lines
                .iter()
                .all(|line| line.old_line.is_none() && line.new_line.is_none())
        );
        let lines = parse_unified_diff("@@ -18446744073709551615 +1,0 @@\n-old");
        assert_eq!(lines[1].old_line, Some(u64::MAX));
    }

    #[test]
    fn old_and_new_text_fallback_has_independent_line_numbers() {
        let lines = parse_diff_lines(None, Some("first\nsecond"), Some("replacement"));
        assert_eq!(lines[0].old_line, Some(1));
        assert_eq!(lines[1].old_line, Some(2));
        assert_eq!(lines[2].new_line, Some(1));
        assert_eq!(lines[2].old_line, None);
    }
}
