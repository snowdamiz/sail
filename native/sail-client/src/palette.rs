//! Command palette search and ranking engine.
//!
//! Faithfully mirrors `packages/shared/src/paletteSearch.ts` scoring tiers:
//! - Whole-name exact match (`1.5`)
//! - Whole-word boundary match (`1.0`)
//! - Word-start prefix (`0.7..0.9`)
//! - Joined words (`0.6`, e.g., `"vscode"` -> `"VS Code"`)
//! - One-edit typo tolerance (`0.45`, preserving first letter or swap)
//! - Mid-word hit (`0.3`, for tokens >= 4 chars on primary titles)
//! - Exact quoted phrase (`"fix sidebar"`)
//! - Optional filler words (`a`, `an`, `and`, `for`, `in`, `of`, `on`, `the`, `to`, `with`)
//! - Recency decay (14-day half-life) and group ranking across Projects, Threads, Worktrees,
//!   Environments, Commands, and Settings.

use std::cmp::Ordering;

const WHOLE_WORD: f64 = 1.0;
const WHOLE_NAME: f64 = 1.5;
const JOINED_WORDS: f64 = 0.6;
const TYPO: f64 = 0.45;
const MID_WORD: f64 = 0.3;

const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
const RECENCY_HALF_LIFE_MS: f64 = 14.0 * DAY_MS;
const USE_BOOST_LIMIT: f64 = 2.5;

const FILLER_WORDS: &[&str] = &[
    "a", "an", "and", "for", "in", "of", "on", "the", "to", "with",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaletteCategory {
    Project,
    Thread,
    Worktree,
    Environment,
    Command,
    Setting,
}

impl PaletteCategory {
    pub fn default_order(self) -> u8 {
        match self {
            Self::Project => 0,
            Self::Thread => 1,
            Self::Worktree => 2,
            Self::Environment => 3,
            Self::Command => 4,
            Self::Setting => 5,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Thread => "thread",
            Self::Worktree => "worktree",
            Self::Environment => "environment",
            Self::Command => "command",
            Self::Setting => "setting",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteItemAction {
    OpenProject { project_id: String },
    OpenThread { thread_id: String },
    OpenWorktree { project_id: String, path: String },
    SwitchEnvironment { environment_id: String },
    RunCommand { command_id: String },
    OpenSettingsSection { section: String },
}

#[derive(Debug, Clone)]
pub struct PaletteCandidate {
    pub id: String,
    pub category: PaletteCategory,
    pub title: String,
    pub subtitle: Option<String>,
    pub keywords: Vec<String>,
    pub shortcut: Option<String>,
    pub activity_at_ms: Option<u64>,
    pub action: PaletteItemAction,
}

#[derive(Debug, Clone)]
pub struct RankedPaletteItem {
    pub candidate: PaletteCandidate,
    pub score: f64,
    pub quality: f64,
    pub whole_words: bool,
    pub strong: bool,
}

#[derive(Debug, Clone)]
struct FoldedField {
    chars: Vec<char>,
    word_starts: Vec<bool>,
    text: String,
}

fn fold_char(ch: char) -> char {
    match ch {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{03c2}' => '\u{03c3}',
        // Common Latin diacritics folded cleanly without extra Unicode crates.
        'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'É' | 'È' | 'Ê' | 'Ë' | 'é' | 'è' | 'ê' | 'ë' => 'e',
        'Í' | 'Ì' | 'Î' | 'Ï' | 'í' | 'ì' | 'î' | 'ï' => 'i',
        'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ø' | 'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
        'Ú' | 'Ù' | 'Û' | 'Ü' | 'ú' | 'ù' | 'û' | 'ü' => 'u',
        'Ñ' | 'ñ' => 'n',
        'Ç' | 'ç' => 'c',
        'Ý' | 'Ÿ' | 'ý' | 'ÿ' => 'y',
        other => other.to_lowercase().next().unwrap_or(other),
    }
}

fn is_cjk(ch: char) -> bool {
    let code = ch as u32;
    (0x3040..=0x30ff).contains(&code)
        || (0x3400..=0x4dbf).contains(&code)
        || (0x4e00..=0x9fff).contains(&code)
        || (0xf900..=0xfaff).contains(&code)
}

fn is_word_start(
    before_prev: Option<char>,
    prev: Option<char>,
    ch: char,
    next: Option<char>,
) -> bool {
    if !ch.is_alphanumeric() {
        return false;
    }
    let after_apostrophe = prev.is_some_and(|p| p == '\'' || p == '\u{2019}')
        && before_prev.is_some_and(char::is_alphanumeric);
    if after_apostrophe {
        return false;
    }
    match prev {
        None => true,
        Some(p) if !p.is_alphanumeric() => true,
        Some(p) if p.is_lowercase() && ch.is_uppercase() => true,
        Some(p)
            if p.is_uppercase() && ch.is_uppercase() && next.is_some_and(char::is_lowercase) =>
        {
            true
        }
        Some(p) if p.is_numeric() != ch.is_numeric() => true,
        _ => is_cjk(ch),
    }
}

fn prepare_field(source: &str) -> FoldedField {
    let raw: Vec<char> = source.chars().collect();
    let mut word_starts = vec![false; raw.len()];
    for i in 0..raw.len() {
        let before_prev = if i >= 2 { Some(raw[i - 2]) } else { None };
        let prev = if i >= 1 { Some(raw[i - 1]) } else { None };
        let next = raw.get(i + 1).copied();
        word_starts[i] = is_word_start(before_prev, prev, raw[i], next);
    }
    let chars: Vec<char> = raw.into_iter().map(fold_char).collect();
    let text: String = chars.iter().collect();
    FoldedField {
        chars,
        word_starts,
        text,
    }
}

fn fold_query(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    let exact = trimmed.len() > 2
        && matches!(trimmed.chars().next(), Some('"' | '\u{201c}' | '\u{201d}'))
        && matches!(trimmed.chars().last(), Some('"' | '\u{201c}' | '\u{201d}'));
    let unwrapped = trimmed.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '`' | '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}'
            )
    });
    let folded: String = unwrapped
        .split_whitespace()
        .map(|tok| tok.chars().map(fold_char).collect::<String>())
        .filter(|tok| !tok.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let is_exact = exact && !folded.is_empty();
    (folded, is_exact)
}

fn within_one_edit(left: &[char], right: &[char], swap_only: bool) -> bool {
    let diff = left.len().abs_diff(right.len());
    if diff > if swap_only { 0 } else { 1 } {
        return false;
    }
    let mut idx = 0;
    while idx < left.len() && idx < right.len() && left[idx] == right[idx] {
        idx += 1;
    }
    let rl = &left[idx..];
    let rr = &right[idx..];
    let swapped =
        rl.len() > 1 && rr.len() > 1 && rl[0] == rr[1] && rl[1] == rr[0] && rl[2..] == rr[2..];
    if swap_only {
        return swapped;
    }
    swapped
        || rl == rr
        || (!rl.is_empty() && !rr.is_empty() && rl[1..] == rr[1..])
        || (!rl.is_empty() && rl[1..] == *rr)
        || (!rr.is_empty() && *rl == rr[1..])
}

fn word_end(field: &FoldedField, start: usize) -> usize {
    let mut end = start + 1;
    while end < field.chars.len() && !field.word_starts[end] && field.chars[end].is_alphanumeric() {
        end += 1;
    }
    end
}

fn match_joined_words(field: &FoldedField, token: &[char]) -> Option<f64> {
    if token.is_empty() {
        return None;
    }
    for start in 0..field.chars.len() {
        if !field.word_starts[start] || field.chars[start] != token[0] {
            continue;
        }
        let mut at = start;
        let mut rest = token;
        let mut run_count = 0usize;
        let mut last_len = 0usize;
        let mut last_end = 0usize;
        let mut last_start = 0usize;
        while !rest.is_empty() && at < field.chars.len() {
            let end = word_end(field, at);
            let word = &field.chars[at..end];
            if rest.len() <= word.len() && word.starts_with(rest) {
                run_count += 1;
                last_start = at;
                last_end = at + rest.len();
                last_len = rest.len();
                rest = &[];
            } else if rest.starts_with(word) {
                run_count += 1;
                last_start = at;
                last_end = end;
                last_len = word.len();
                rest = &rest[word.len()..];
                at = end;
                while at < field.chars.len() && !field.word_starts[at] {
                    at += 1;
                }
            } else {
                break;
            }
        }
        if rest.is_empty()
            && run_count >= 2
            && (last_end == word_end(field, last_start)
                || last_len >= 3
                || field.word_starts.iter().position(|&w| w) == Some(start))
        {
            return Some(JOINED_WORDS);
        }
    }
    None
}

fn match_token(
    field: &FoldedField,
    token: &[char],
    typos: bool,
    is_primary: bool,
    mid_word: bool,
) -> Option<f64> {
    if token.is_empty() || token.len() > field.chars.len() {
        return None;
    }
    let own_boundary = !token[0].is_alphanumeric();
    let mut best: Option<f64> = None;

    for idx in 0..=field.chars.len() - token.len() {
        if field.chars[idx..idx + token.len()] != *token {
            continue;
        }
        if field.word_starts[idx] || own_boundary {
            let end = idx + token.len();
            let whole = end >= field.chars.len()
                || field.word_starts[end]
                || !field.chars[end].is_alphanumeric();
            let mut run_end = end;
            while run_end < field.chars.len() && field.chars[run_end].is_alphanumeric() {
                run_end += 1;
            }
            let score = if whole {
                WHOLE_WORD
            } else {
                0.7 + (0.2 * token.len() as f64) / ((run_end - idx).max(1) as f64)
            };
            if best.is_none_or(|b| score > b) {
                best = Some(score);
            }
            if (score - WHOLE_WORD).abs() < f64::EPSILON {
                return best;
            }
        } else if mid_word && token.len() >= 4 && best.is_none() {
            best = Some(MID_WORD);
        }
    }

    if best.is_none_or(|b| b <= MID_WORD)
        && is_primary
        && let Some(joined) = match_joined_words(field, token)
    {
        return Some(joined);
    }

    if best.is_some_and(|b| b > MID_WORD) || !typos || token.len() < 3 {
        return best;
    }

    // Typo tolerance for tokens with at least one letter (numbers stay exact).
    if token.iter().any(|c| c.is_alphabetic()) {
        let short = token.len() <= 4;
        let lengths: &[usize] = if short {
            &[token.len(), token.len() + 1]
        } else {
            &[token.len(), token.len() - 1, token.len() + 1]
        };
        for idx in 0..field.chars.len() {
            if !field.word_starts[idx] {
                continue;
            }
            let first_kept = field.chars[idx] == token[0]
                || (token.len() > 3
                    && field.chars[idx] == token[1]
                    && field.chars.get(idx + 1) == Some(&token[0]));
            if !first_kept {
                continue;
            }
            let mut run_end = idx + 1;
            while run_end < field.chars.len() && field.chars[run_end].is_alphanumeric() {
                run_end += 1;
            }
            let word = &field.chars[idx..run_end];
            for &len in lengths {
                if len > word.len() {
                    continue;
                }
                if within_one_edit(token, &word[..len], short && len == token.len()) {
                    return Some(TYPO);
                }
            }
        }
    }

    best
}

fn decay(age_ms: f64) -> f64 {
    2.0_f64.powf(-(age_ms.max(0.0)) / RECENCY_HALF_LIFE_MS)
}

fn score_candidate(
    candidate: &PaletteCandidate,
    normalized_query: &str,
    exact_phrase: bool,
    now_ms: u64,
) -> Option<RankedPaletteItem> {
    let primary = prepare_field(&candidate.title);
    let subtitle_field = candidate.subtitle.as_deref().map(prepare_field);
    let keyword_fields: Vec<FoldedField> = candidate
        .keywords
        .iter()
        .map(|k| prepare_field(k))
        .collect();

    if exact_phrase {
        let mut best = 0.0_f64;
        let mut primary_exact = false;
        if primary.text.contains(normalized_query) {
            best = 1.0;
            primary_exact = true;
        } else if subtitle_field
            .as_ref()
            .is_some_and(|f| f.text.contains(normalized_query))
        {
            best = 0.8;
        } else if keyword_fields
            .iter()
            .any(|f| f.text.contains(normalized_query))
        {
            best = 0.6;
        }
        if best == 0.0 {
            return None;
        }
        let bonus = if primary_exact && primary.text == normalized_query {
            WHOLE_NAME - WHOLE_WORD
        } else if primary_exact && normalized_query.contains(' ') {
            0.25
        } else {
            0.0
        };
        let quality = best + bonus;
        let boost = usage_boost(candidate, now_ms);
        return Some(RankedPaletteItem {
            candidate: candidate.clone(),
            score: quality * boost,
            quality,
            whole_words: best >= WHOLE_WORD,
            strong: true,
        });
    }

    let tokens: Vec<&str> = normalized_query
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let filler_optional = tokens.iter().any(|t| !FILLER_WORDS.contains(t));

    let mut total = 0.0_f64;
    let mut counted = 0usize;
    let mut not_whole = false;
    let mut strong = true;

    for token in &tokens {
        let chars: Vec<char> = token.chars().collect();
        let mut best = 0.0_f64;
        let mut at_word_start = false;

        // Primary title (weight 1.0, typos enabled, mid-word allowed for threads/projects).
        let allow_mid = matches!(
            candidate.category,
            PaletteCategory::Thread | PaletteCategory::Project | PaletteCategory::Worktree
        );
        if let Some(m) = match_token(&primary, &chars, true, true, allow_mid) {
            if m >= 0.7 {
                at_word_start = true;
            }
            best = best.max(m);
        }

        // Subtitle (weight 0.85, context field).
        if let Some(sub) = &subtitle_field
            && let Some(m) = match_token(sub, &chars, true, false, false)
        {
            best = best.max(m * 0.85);
        }

        // Keywords (weight 0.75, word-start only, no typos).
        for kw in &keyword_fields {
            if let Some(m) = match_token(kw, &chars, false, false, false)
                && m >= 0.7
            {
                at_word_start = true;
                best = best.max(m * 0.75);
            }
        }

        if best == 0.0 {
            if filler_optional && FILLER_WORDS.contains(token) {
                continue;
            }
            return None;
        }
        strong &= at_word_start;
        total += best;
        counted += 1;
        if FILLER_WORDS.contains(token) {
            not_whole |= !filler_optional;
        } else {
            not_whole |= token.chars().count() < 3 || best < WHOLE_WORD;
        }
    }

    if counted == 0 {
        return None;
    }

    let mut quality = total / counted as f64;
    if primary.text == normalized_query {
        quality += WHOLE_NAME - WHOLE_WORD;
    } else if tokens.len() > 1 && primary.text.contains(normalized_query) {
        quality += 0.25;
    }

    let boost = usage_boost(candidate, now_ms);
    Some(RankedPaletteItem {
        candidate: candidate.clone(),
        score: quality * boost,
        quality,
        whole_words: !not_whole,
        strong,
    })
}

fn usage_boost(candidate: &PaletteCandidate, now_ms: u64) -> f64 {
    let recency = candidate
        .activity_at_ms
        .map(|at| decay(now_ms.saturating_sub(at) as f64))
        .unwrap_or(0.0);
    (1.0 + recency).min(USE_BOOST_LIMIT)
}

/// Filters and ranks palette candidates deterministically for `query`.
/// Empty queries return candidates in deterministic category & recency order.
pub fn rank_palette_candidates(
    candidates: &[PaletteCandidate],
    query: &str,
    now_ms: u64,
    limit: usize,
) -> Vec<RankedPaletteItem> {
    let (normalized, exact) = fold_query(query);
    if normalized.is_empty() {
        let mut items: Vec<RankedPaletteItem> = candidates
            .iter()
            .cloned()
            .map(|c| {
                let score = usage_boost(&c, now_ms);
                RankedPaletteItem {
                    candidate: c,
                    score,
                    quality: 1.0,
                    whole_words: false,
                    strong: true,
                }
            })
            .collect();
        items.sort_by(|a, b| {
            a.candidate
                .category
                .default_order()
                .cmp(&b.candidate.category.default_order())
                .then_with(|| b.candidate.activity_at_ms.cmp(&a.candidate.activity_at_ms))
                .then_with(|| a.candidate.title.cmp(&b.candidate.title))
        });
        items.truncate(limit);
        return items;
    }

    let mut matched: Vec<RankedPaletteItem> = candidates
        .iter()
        .filter_map(|c| score_candidate(c, &normalized, exact, now_ms))
        .collect();

    matched.sort_by(|a, b| {
        b.strong
            .cmp(&a.strong)
            .then_with(|| b.whole_words.cmp(&a.whole_words))
            .then_with(|| b.quality.partial_cmp(&a.quality).unwrap_or(Ordering::Equal))
            .then_with(|| b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal))
            .then_with(|| {
                a.candidate
                    .category
                    .default_order()
                    .cmp(&b.candidate.category.default_order())
            })
            .then_with(|| a.candidate.title.cmp(&b.candidate.title))
    });
    matched.truncate(limit);
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, title: &str, subtitle: &str) -> PaletteCandidate {
        PaletteCandidate {
            id: id.to_owned(),
            category: PaletteCategory::Project,
            title: title.to_owned(),
            subtitle: Some(subtitle.to_owned()),
            keywords: vec![],
            shortcut: None,
            activity_at_ms: Some(1_700_000_000_000),
            action: PaletteItemAction::OpenProject {
                project_id: id.to_owned(),
            },
        }
    }

    #[test]
    fn exact_project_name_ranks_above_prefix_and_typo() {
        let candidates = vec![
            project("p1", "Sailboat", "/work/sailboat"),
            project("p2", "Sail", "/work/sail"),
            project("p3", "VS Code Bridge", "/work/vscode"),
        ];
        let ranked = rank_palette_candidates(&candidates, "sail", 1_700_000_000_000, 10);
        assert_eq!(ranked[0].candidate.id, "p2");
        assert_eq!(ranked[1].candidate.id, "p1");

        // Joined words find "VS Code Bridge" when typing "vscode".
        let joined = rank_palette_candidates(&candidates, "vscode", 1_700_000_000_000, 10);
        assert_eq!(joined.first().map(|r| r.candidate.id.as_str()), Some("p3"));

        // Typo tolerance finds "Sailboat" for "saliboat".
        let typo = rank_palette_candidates(&candidates, "saliboat", 1_700_000_000_000, 10);
        assert_eq!(typo.first().map(|r| r.candidate.id.as_str()), Some("p1"));
    }

    #[test]
    fn exact_quoted_phrase_and_filler_words_match_baseline() {
        let candidates = vec![
            project("p1", "Fix sidebar ordering", "/work/a"),
            project("p2", "Sidebar fix for ordering", "/work/b"),
        ];
        let exact = rank_palette_candidates(&candidates, "\"fix sidebar\"", 1_700_000_000_000, 10);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].candidate.id, "p1");

        let filler = rank_palette_candidates(&candidates, "fix the sidebar", 1_700_000_000_000, 10);
        assert_eq!(filler[0].candidate.id, "p1");
    }
}
