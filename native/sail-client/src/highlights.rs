use std::{cell::RefCell, collections::HashMap, ops::Range, sync::OnceLock};

use anyhow::{Context as _, Result, bail, ensure};
use serde::Deserialize;
use wasmi::{
    Caller, Config, Engine, Extern, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder,
    TypedFunc,
};

const WASM: &[u8] = include_bytes!("../../pierre-highlights/highlights.wasm");
const MANIFEST: &str = include_str!("../../pierre-highlights/manifest.json");
const INPUT_PTR: usize = 81_920;
const PAGE_BYTES: usize = 65_536;
const MAX_INPUT_BYTES: usize = 1024 * 1024;
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const MAX_LINE_UNITS: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct TokenStyle {
    pub color: u32,
    pub italic: bool,
    pub bold: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub bytes: Range<usize>,
    pub style: TokenStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxTheme {
    Dark,
    Light,
}

impl SyntaxTheme {
    fn name(self) -> &'static str {
        match self {
            Self::Dark => "pierre-dark",
            Self::Light => "t3-light",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    languages: HashMap<String, u8>,
    themes: HashMap<String, Vec<TokenStyle>>,
    identifier_start: Vec<[u32; 2]>,
    identifier_continue: Vec<[u32; 2]>,
}

fn manifest() -> &'static Manifest {
    static MANIFEST_VALUE: OnceLock<Manifest> = OnceLock::new();
    MANIFEST_VALUE
        .get_or_init(|| serde_json::from_str(MANIFEST).expect("pinned Highlights manifest"))
}

fn identifier(caller: Caller<'_, StoreLimits>, pointer: i32, length: i32, continuing: bool) -> i32 {
    let Some(memory) = caller.get_export("memory").and_then(Extern::into_memory) else {
        return 0;
    };
    let Ok(pointer) = usize::try_from(pointer) else {
        return 0;
    };
    let Ok(length) = usize::try_from(length) else {
        return 0;
    };
    let Some(end) = pointer.checked_add(length) else {
        return 0;
    };
    let Some(text) = memory
        .data(&caller)
        .get(pointer..end)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
    else {
        return 0;
    };
    let mut chars = text.chars();
    let Some(character) = chars.next() else {
        return 0;
    };
    if chars.next().is_some() {
        return 0;
    }
    let ranges = if continuing {
        &manifest().identifier_continue
    } else {
        &manifest().identifier_start
    };
    let code = character as u32;
    let index = ranges.partition_point(|range| range[1] < code);
    i32::from(ranges.get(index).is_some_and(|range| range[0] <= code))
}

struct Lexer {
    store: Store<StoreLimits>,
    memory: Memory,
    highlight: TypedFunc<(), ()>,
}

impl Lexer {
    fn new() -> Result<Self> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, WASM)?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY_BYTES)
            .instances(1)
            .build();
        let mut store = Store::new(&engine, limits);
        store.limiter(|limits| limits);
        store.set_fuel(1_000_000)?;
        let mut linker = Linker::new(&engine);
        linker.func_wrap(
            "env",
            "is_id_start",
            |caller: Caller<'_, StoreLimits>, ptr: i32, len: i32| {
                identifier(caller, ptr, len, false)
            },
        )?;
        linker.func_wrap(
            "env",
            "is_id_continue",
            |caller: Caller<'_, StoreLimits>, ptr: i32, len: i32| {
                identifier(caller, ptr, len, true)
            },
        )?;
        let instance = linker.instantiate_and_start(&mut store, &module)?;
        let memory = instance
            .get_memory(&store, "memory")
            .context("Highlights memory export")?;
        let highlight = instance.get_typed_func::<(), ()>(&store, "highlight")?;
        Ok(Self {
            store,
            memory,
            highlight,
        })
    }

    fn records(&mut self, text: &str, language: u8) -> Result<&[u8]> {
        ensure!(
            text.len() <= MAX_INPUT_BYTES,
            "Highlights input exceeds editor preview limit"
        );
        let needed_bytes = INPUT_PTR + text.len() + 96;
        let current = self.memory.data_size(&self.store);
        if needed_bytes > current {
            self.memory.grow(
                &mut self.store,
                (needed_bytes - current).div_ceil(PAGE_BYTES) as u64,
            )?;
        }
        let mut header = [0_u8; 6];
        header[0] = language;
        header[1] = 3;
        header[2..6].copy_from_slice(&(text.len() as u32).to_le_bytes());
        self.memory.write(&mut self.store, 0, &header)?;
        self.memory
            .write(&mut self.store, INPUT_PTR, text.as_bytes())?;
        self.memory
            .write(&mut self.store, INPUT_PTR + text.len(), &[0])?;
        self.store.set_fuel(100_000 + text.len() as u64 * 1024)?;
        self.highlight.call(&mut self.store, ())?;
        let bytes = self.memory.data(&self.store);
        let offset = u32::from_le_bytes(bytes[6..10].try_into()?) as usize;
        let length = u32::from_le_bytes(bytes[10..14].try_into()?) as usize;
        ensure!(length.is_multiple_of(8), "Highlights record length");
        let end = offset
            .checked_add(length)
            .context("Highlights record range")?;
        bytes.get(offset..end).context("Highlights record buffer")
    }
}

thread_local! {
    static LEXER: RefCell<Option<Lexer>> = const { RefCell::new(None) };
}

/// Decode the incumbent's ordered UTF-16 token records into native UTF-8 ranges.
/// The lexer and its theme table come from the exact package used by Electron.
pub fn highlight_document(
    language: &str,
    text: &str,
    theme: SyntaxTheme,
) -> Result<Vec<Vec<HighlightSpan>>> {
    let manifest = manifest();
    let language = manifest
        .languages
        .get(&language.to_ascii_lowercase())
        .copied()
        .unwrap_or(0);
    let styles = manifest
        .themes
        .get(theme.name())
        .context("Highlights theme")?;
    LEXER.with_borrow_mut(|lexer| {
        if lexer.is_none() {
            *lexer = Some(Lexer::new()?);
        }
        let lexer = lexer.as_mut().context("Highlights lexer")?;
        let records = lexer.records(text, language)?;
        decode_records(text, records, styles)
    })
}

struct BytePosition<'a> {
    text: &'a str,
    bytes: usize,
    utf16: usize,
}

impl BytePosition<'_> {
    fn advance(&mut self, target: usize) -> Result<usize> {
        ensure!(
            target >= self.utf16,
            "Highlights token offsets are not ordered"
        );
        while self.utf16 < target {
            let character = self.text[self.bytes..]
                .chars()
                .next()
                .context("Highlights token offset outside input")?;
            self.utf16 += character.len_utf16();
            self.bytes += character.len_utf8();
        }
        ensure!(
            self.utf16 == target,
            "Highlights token offset splits a character"
        );
        Ok(self.bytes)
    }
}

fn decode_records(
    text: &str,
    records: &[u8],
    styles: &[TokenStyle],
) -> Result<Vec<Vec<HighlightSpan>>> {
    let default = *styles.first().context("Highlights default token style")?;
    let mut position = BytePosition {
        text,
        bytes: 0,
        utf16: 0,
    };
    let mut rows = Vec::new();
    let mut line = Vec::new();
    let mut line_start = (0, 0);
    let (pairs, remainder) = records.as_chunks::<8>();
    ensure!(remainder.is_empty(), "Highlights record length");
    for pair in pairs {
        let end = u32::from_le_bytes(pair[..4].try_into()?) as usize;
        let token = u32::from_le_bytes(pair[4..].try_into()?);
        if token == u32::MAX {
            finish_line(
                &mut rows,
                &mut line,
                line_start,
                (position.bytes, position.utf16),
                default,
            );
            let previous = position.bytes;
            let next = position.advance(end)?;
            if !matches!(&text[previous..next], "\n" | "\r\n" | "\r") {
                bail!("Highlights invalid line boundary");
            }
            line_start = (next, end);
        } else {
            let start = position.bytes;
            let end = position.advance(end)?;
            ensure!(
                !text[start..end].contains('\n'),
                "Highlights token spans line boundary"
            );
            let style = *styles.get(token as usize).context("Highlights token ID")?;
            if start < end {
                line.push(HighlightSpan {
                    bytes: start..end,
                    style,
                });
            }
        }
    }
    finish_line(
        &mut rows,
        &mut line,
        line_start,
        (position.bytes, position.utf16),
        default,
    );
    ensure!(
        position.bytes == text.len(),
        "Highlights tokens do not cover source"
    );
    Ok(rows)
}

fn finish_line(
    rows: &mut Vec<Vec<HighlightSpan>>,
    line: &mut Vec<HighlightSpan>,
    start: (usize, usize),
    end: (usize, usize),
    default: TokenStyle,
) {
    if end.1 - start.1 >= MAX_LINE_UNITS {
        line.clear();
        if start.0 < end.0 {
            line.push(HighlightSpan {
                bytes: start.0..end.0,
                style: default,
            });
        }
    }
    rows.push(std::mem::take(line));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    struct Token {
        content: String,
        #[serde(flatten)]
        style: TokenStyle,
    }
    #[derive(Deserialize)]
    struct Fixture {
        language: String,
        text: String,
        theme: String,
        rows: Vec<Vec<Token>>,
    }

    #[test]
    fn matches_incumbent_token_content_and_styles() {
        let fixtures: Vec<Fixture> =
            serde_json::from_str(include_str!("../../pierre-highlights/fixtures.json")).unwrap();
        for fixture in fixtures {
            let theme = if fixture.theme == "pierre-dark" {
                SyntaxTheme::Dark
            } else {
                SyntaxTheme::Light
            };
            let rows = highlight_document(&fixture.language, &fixture.text, theme).unwrap();
            let actual: Vec<Vec<Token>> = rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|span| Token {
                            content: fixture.text[span.bytes].to_owned(),
                            style: span.style,
                        })
                        .collect()
                })
                .collect();
            assert_eq!(
                actual, fixture.rows,
                "{} {}",
                fixture.language, fixture.theme
            );
        }
    }

    #[test]
    fn malformed_offsets_are_rejected_without_slicing_invalid_utf8() {
        let style = TokenStyle {
            color: 0,
            bold: false,
            italic: false,
        };
        let record = [1_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat();
        assert!(decode_records("🙂", &record, &[style]).is_err());
    }
}
