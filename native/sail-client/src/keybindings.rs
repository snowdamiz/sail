//! Sail keybindings engine: defaults, server-synced rules, `when` AST evaluation,
//! conflict detection, display formatting, and live rebinding.
//!
//! Mirrors `packages/contracts/src/keybindings.ts` and `packages/shared/src/keybindings.ts`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub const MAX_WHEN_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingShortcut {
    pub key: String,
    #[serde(default)]
    pub meta_key: bool,
    #[serde(default)]
    pub ctrl_key: bool,
    #[serde(default)]
    pub shift_key: bool,
    #[serde(default)]
    pub alt_key: bool,
    #[serde(default)]
    pub mod_key: bool,
}

impl KeybindingShortcut {
    /// Parses a normalized Sail shortcut expression like `"mod+k"`, `"mod+shift+e"`, `"alt+up"`, `"escape"`.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut meta_key = false;
        let mut ctrl_key = false;
        let mut shift_key = false;
        let mut alt_key = false;
        let mut mod_key = false;
        let mut key: Option<String> = None;

        for part in trimmed.split('+') {
            let token = part.trim().to_ascii_lowercase();
            if token.is_empty() {
                continue;
            }
            match token.as_str() {
                "mod" | "cmdorctrl" | "primary" => mod_key = true,
                "meta" | "cmd" | "command" | "super" => meta_key = true,
                "ctrl" | "control" => ctrl_key = true,
                "shift" => shift_key = true,
                "alt" | "opt" | "option" => alt_key = true,
                "space" => key = Some(" ".to_owned()),
                "esc" | "escape" => key = Some("escape".to_owned()),
                "return" | "enter" => key = Some("enter".to_owned()),
                "arrowup" | "up" => key = Some("up".to_owned()),
                "arrowdown" | "down" => key = Some("down".to_owned()),
                "arrowleft" | "left" => key = Some("left".to_owned()),
                "arrowright" | "right" => key = Some("right".to_owned()),
                other => key = Some(other.to_owned()),
            }
        }

        Some(Self {
            key: key?,
            meta_key,
            ctrl_key,
            shift_key,
            alt_key,
            mod_key,
        })
    }

    /// Serializes back into canonical Sail keybinding syntax (`mod+shift+k`).
    pub fn to_canonical_string(&self) -> String {
        let mut parts = Vec::new();
        if self.mod_key {
            parts.push("mod");
        }
        if self.ctrl_key {
            parts.push("ctrl");
        }
        if self.alt_key {
            parts.push("alt");
        }
        if self.shift_key {
            parts.push("shift");
        }
        if self.meta_key {
            parts.push("meta");
        }
        let key_token = if self.key == " " {
            "space"
        } else {
            self.key.as_str()
        };
        parts.push(key_token);
        parts.join("+")
    }

    /// Formats the shortcut for display (`⌘K` on macOS, `Ctrl+K` elsewhere).
    pub fn format_display(&self, is_mac: bool) -> String {
        let key_label = match self.key.as_str() {
            " " => "Space".to_owned(),
            "escape" => "Esc".to_owned(),
            "enter" => "↵".to_owned(),
            "up" => "↑".to_owned(),
            "down" => "↓".to_owned(),
            "left" => "←".to_owned(),
            "right" => "→".to_owned(),
            "backspace" => "⌫".to_owned(),
            "," => ",".to_owned(),
            "[" => "[".to_owned(),
            "]" => "]".to_owned(),
            other if other.len() == 1 => other.to_ascii_uppercase(),
            other => {
                let mut chars = other.chars();
                match chars.next() {
                    Some(c) => format!("{}{}", c.to_ascii_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            }
        };

        if is_mac {
            let mut out = String::new();
            if self.ctrl_key {
                out.push('⌃');
            }
            if self.alt_key {
                out.push('⌥');
            }
            if self.shift_key {
                out.push('⇧');
            }
            if self.mod_key || self.meta_key {
                out.push('⌘');
            }
            out.push_str(&key_label);
            out
        } else {
            let mut parts: Vec<String> = Vec::new();
            if self.mod_key || self.ctrl_key {
                parts.push("Ctrl".to_owned());
            }
            if self.alt_key {
                parts.push("Alt".to_owned());
            }
            if self.shift_key {
                parts.push("Shift".to_owned());
            }
            if self.meta_key {
                parts.push("Super".to_owned());
            }
            parts.push(key_label);
            parts.join("+")
        }
    }

    /// Checks whether a GPUI keystroke matches this shortcut.
    pub fn matches_keystroke(&self, ks: &gpui::Keystroke, is_mac: bool) -> bool {
        let pressed_key = ks.key.to_ascii_lowercase();
        if pressed_key != self.key {
            return false;
        }
        let expected_meta = self.meta_key || (is_mac && self.mod_key);
        let expected_ctrl = self.ctrl_key || (!is_mac && self.mod_key);
        ks.modifiers.platform == expected_meta
            && ks.modifiers.control == expected_ctrl
            && ks.modifiers.shift == self.shift_key
            && ks.modifiers.alt == self.alt_key
    }

    /// Converts a GPUI keystroke into a canonical shortcut (using `mod` for platform/ctrl primary).
    pub fn from_keystroke(ks: &gpui::Keystroke, is_mac: bool) -> Option<Self> {
        let key = ks.key.trim().to_ascii_lowercase();
        if key.is_empty()
            || matches!(
                key.as_str(),
                "shift" | "control" | "alt" | "meta" | "platform" | "capslock"
            )
        {
            return None;
        }
        let primary = if is_mac {
            ks.modifiers.platform
        } else {
            ks.modifiers.control
        };
        Some(Self {
            key,
            mod_key: primary,
            meta_key: !is_mac && ks.modifiers.platform,
            ctrl_key: is_mac && ks.modifiers.control,
            shift_key: ks.modifiers.shift,
            alt_key: ks.modifiers.alt,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingRule {
    pub key: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingDescriptor {
    pub command: String,
    pub label: String,
    pub category: String,
    pub default_key: String,
    #[serde(default)]
    pub when: Option<String>,
}

/// Default Sail keybindings matching `apps/server/src/keybindings.ts`.
pub fn default_keybinding_descriptors() -> Vec<KeybindingDescriptor> {
    vec![
        desc(
            "commandPalette.toggle",
            "Command Palette",
            "Navigation",
            "mod+k",
            None,
        ),
        desc(
            "sidebar.toggle",
            "Toggle Sidebar",
            "Navigation",
            "mod+b",
            None,
        ),
        desc(
            "navigation.back",
            "Navigate Back",
            "Navigation",
            "mod+[",
            None,
        ),
        desc(
            "navigation.forward",
            "Navigate Forward",
            "Navigation",
            "mod+]",
            None,
        ),
        desc(
            "settings.open",
            "Open Settings",
            "Navigation",
            "mod+,",
            None,
        ),
        desc(
            "projects.open",
            "Projects & Worktrees",
            "Navigation",
            "mod+shift+o",
            None,
        ),
        desc(
            "boats.open",
            "Open Boats",
            "Navigation",
            "mod+shift+b",
            None,
        ),
        desc("chat.new", "New Thread", "Threads", "mod+n", None),
        desc(
            "chat.newLocal",
            "New Local Thread",
            "Threads",
            "mod+shift+n",
            None,
        ),
        desc(
            "thread.previous",
            "Previous Thread",
            "Threads",
            "alt+up",
            None,
        ),
        desc("thread.next", "Next Thread", "Threads", "alt+down", None),
        desc(
            "thread.settle",
            "Settle Thread",
            "Threads",
            "mod+shift+e",
            None,
        ),
        desc(
            "thread.pin",
            "Pin / Unpin Thread",
            "Threads",
            "mod+shift+p",
            None,
        ),
        desc(
            "thread.copyReference",
            "Copy Thread Link",
            "Threads",
            "mod+shift+c",
            None,
        ),
        desc(
            "thread.stop",
            "Stop Active Turn",
            "Threads",
            "escape",
            Some("threadRunning"),
        ),
        desc(
            "modelPicker.toggle",
            "Switch Model",
            "Composer",
            "mod+shift+m",
            None,
        ),
        desc(
            "theme.select",
            "Toggle Theme",
            "Appearance",
            "mod+shift+t",
            None,
        ),
        desc(
            "thread.jump.1",
            "Jump to Thread 1",
            "Threads",
            "mod+1",
            None,
        ),
        desc(
            "thread.jump.2",
            "Jump to Thread 2",
            "Threads",
            "mod+2",
            None,
        ),
        desc(
            "thread.jump.3",
            "Jump to Thread 3",
            "Threads",
            "mod+3",
            None,
        ),
    ]
}

fn desc(
    command: &str,
    label: &str,
    category: &str,
    default_key: &str,
    when: Option<&str>,
) -> KeybindingDescriptor {
    KeybindingDescriptor {
        command: command.to_owned(),
        label: label.to_owned(),
        category: category.to_owned(),
        default_key: default_key.to_owned(),
        when: when.map(ToOwned::to_owned),
    }
}

/// Active keymap combining defaults with server-synced user overrides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapState {
    pub descriptors: Vec<KeybindingDescriptor>,
    /// User/server overrides keyed by command id.
    pub overrides: HashMap<String, KeybindingRule>,
}

impl Default for KeymapState {
    fn default() -> Self {
        Self {
            descriptors: default_keybinding_descriptors(),
            overrides: HashMap::new(),
        }
    }
}

impl KeymapState {
    /// Applies resolved keybindings received from `server.getConfig` / `subscribeServerConfig`.
    pub fn apply_server_rules(&mut self, rules: &[KeybindingRule]) {
        self.overrides.clear();
        for rule in rules {
            self.overrides.insert(rule.command.clone(), rule.clone());
        }
    }

    pub fn effective_key_for(&self, command: &str) -> Option<String> {
        if let Some(custom) = self.overrides.get(command) {
            return Some(custom.key.clone());
        }
        self.descriptors
            .iter()
            .find(|d| d.command == command)
            .map(|d| d.default_key.clone())
    }

    pub fn display_shortcut(&self, command: &str, is_mac: bool) -> String {
        self.effective_key_for(command)
            .and_then(|raw| KeybindingShortcut::parse(&raw))
            .map(|sc| sc.format_display(is_mac))
            .unwrap_or_default()
    }

    pub fn is_customized(&self, command: &str) -> bool {
        let Some(custom) = self.overrides.get(command) else {
            return false;
        };
        let default_key = self
            .descriptors
            .iter()
            .find(|d| d.command == command)
            .map(|d| d.default_key.as_str());
        default_key != Some(custom.key.as_str())
    }

    /// Rebinds `command` to `new_key` locally and returns the rule to upsert to the server.
    pub fn rebind(&mut self, command: &str, new_key: &str) -> Option<KeybindingRule> {
        let parsed = KeybindingShortcut::parse(new_key)?;
        let canonical = parsed.to_canonical_string();
        let when = self
            .descriptors
            .iter()
            .find(|d| d.command == command)
            .and_then(|d| d.when.clone());
        let rule = KeybindingRule {
            key: canonical,
            command: command.to_owned(),
            when,
        };
        self.overrides.insert(command.to_owned(), rule.clone());
        Some(rule)
    }

    pub fn reset_command(&mut self, command: &str) -> Option<KeybindingRule> {
        self.overrides.remove(command)
    }

    /// Finds any other command bound to the exact same shortcut string.
    pub fn find_conflict(&self, command: &str, candidate_key: &str) -> Option<String> {
        let candidate = KeybindingShortcut::parse(candidate_key)?;
        for desc in &self.descriptors {
            if desc.command == command {
                continue;
            }
            if let Some(effective) = self.effective_key_for(&desc.command)
                && KeybindingShortcut::parse(&effective).as_ref() == Some(&candidate)
            {
                return Some(desc.command.clone());
            }
        }
        None
    }

    /// Resolves a GPUI keystroke against active bindings and `when` context flags.
    pub fn resolve_keystroke(
        &self,
        ks: &gpui::Keystroke,
        context: &HashMap<String, bool>,
        is_mac: bool,
    ) -> Option<String> {
        // Check custom overrides first so user rebindings always win.
        for rule in self.overrides.values() {
            if let Some(sc) = KeybindingShortcut::parse(&rule.key)
                && sc.matches_keystroke(ks, is_mac)
                && evaluate_when(rule.when.as_deref(), context)
            {
                return Some(rule.command.clone());
            }
        }
        for desc in &self.descriptors {
            if self.overrides.contains_key(&desc.command) {
                continue;
            }
            if let Some(sc) = KeybindingShortcut::parse(&desc.default_key)
                && sc.matches_keystroke(ks, is_mac)
                && evaluate_when(desc.when.as_deref(), context)
            {
                return Some(desc.command.clone());
            }
        }
        None
    }
}

/// Evaluates a Sail keybinding `when` expression (`!`, `&&`, `||`, parentheses, boolean identifiers).
pub fn evaluate_when(expr: Option<&str>, context: &HashMap<String, bool>) -> bool {
    let Some(raw) = expr.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let tokens = tokenize_when(raw);
    let mut pos = 0;
    parse_or(&tokens, &mut pos, context, 0).unwrap_or(false)
}

#[derive(Debug, PartialEq, Eq)]
enum WhenToken {
    Ident(String),
    Not,
    And,
    Or,
    LParen,
    RParen,
}

fn tokenize_when(input: &str) -> Vec<WhenToken> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            b'!' => {
                out.push(WhenToken::Not);
                i += 1;
            }
            b'(' => {
                out.push(WhenToken::LParen);
                i += 1;
            }
            b')' => {
                out.push(WhenToken::RParen);
                i += 1;
            }
            b'&' if i + 1 < bytes.len() && bytes[i + 1] == b'&' => {
                out.push(WhenToken::And);
                i += 2;
            }
            b'|' if i + 1 < bytes.len() && bytes[i + 1] == b'|' => {
                out.push(WhenToken::Or);
                i += 2;
            }
            _ => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.' | b'-'))
                {
                    i += 1;
                }
                if i > start {
                    out.push(WhenToken::Ident(input[start..i].to_owned()));
                } else {
                    i += 1;
                }
            }
        }
    }
    out
}

fn parse_or(
    tokens: &[WhenToken],
    pos: &mut usize,
    ctx: &HashMap<String, bool>,
    depth: usize,
) -> Option<bool> {
    if depth > MAX_WHEN_DEPTH {
        return None;
    }
    let mut left = parse_and(tokens, pos, ctx, depth + 1)?;
    while tokens.get(*pos) == Some(&WhenToken::Or) {
        *pos += 1;
        let right = parse_and(tokens, pos, ctx, depth + 1)?;
        left = left || right;
    }
    Some(left)
}

fn parse_and(
    tokens: &[WhenToken],
    pos: &mut usize,
    ctx: &HashMap<String, bool>,
    depth: usize,
) -> Option<bool> {
    if depth > MAX_WHEN_DEPTH {
        return None;
    }
    let mut left = parse_unary(tokens, pos, ctx, depth + 1)?;
    while tokens.get(*pos) == Some(&WhenToken::And) {
        *pos += 1;
        let right = parse_unary(tokens, pos, ctx, depth + 1)?;
        left = left && right;
    }
    Some(left)
}

fn parse_unary(
    tokens: &[WhenToken],
    pos: &mut usize,
    ctx: &HashMap<String, bool>,
    depth: usize,
) -> Option<bool> {
    if depth > MAX_WHEN_DEPTH {
        return None;
    }
    match tokens.get(*pos) {
        Some(WhenToken::Not) => {
            *pos += 1;
            Some(!parse_unary(tokens, pos, ctx, depth + 1)?)
        }
        Some(WhenToken::LParen) => {
            *pos += 1;
            let val = parse_or(tokens, pos, ctx, depth + 1)?;
            if tokens.get(*pos) == Some(&WhenToken::RParen) {
                *pos += 1;
            }
            Some(val)
        }
        Some(WhenToken::Ident(name)) => {
            *pos += 1;
            Some(match name.as_str() {
                "true" => true,
                "false" => false,
                key => ctx.get(key).copied().unwrap_or(false),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_formats_rebinds_and_detects_conflicts() {
        let sc = KeybindingShortcut::parse("mod+shift+k").unwrap();
        assert_eq!(sc.to_canonical_string(), "mod+shift+k");
        assert_eq!(sc.format_display(true), "⇧⌘K");
        assert_eq!(sc.format_display(false), "Ctrl+Shift+K");

        let mut km = KeymapState::default();
        assert_eq!(km.display_shortcut("commandPalette.toggle", true), "⌘K");
        assert_eq!(
            km.find_conflict("chat.new", "mod+k").as_deref(),
            Some("commandPalette.toggle")
        );

        let rule = km.rebind("commandPalette.toggle", "mod+p").unwrap();
        assert_eq!(rule.key, "mod+p");
        assert!(km.is_customized("commandPalette.toggle"));
        assert_eq!(km.display_shortcut("commandPalette.toggle", true), "⌘P");
    }

    #[test]
    fn evaluates_when_boolean_expressions() {
        let mut ctx = HashMap::new();
        ctx.insert("threadRunning".to_owned(), true);
        ctx.insert("modalOpen".to_owned(), false);

        assert!(evaluate_when(Some("threadRunning && !modalOpen"), &ctx));
        assert!(!evaluate_when(Some("threadRunning && modalOpen"), &ctx));
        assert!(evaluate_when(
            Some("(modalOpen || threadRunning) && true"),
            &ctx
        ));
        assert!(evaluate_when(None, &ctx));
    }
}
