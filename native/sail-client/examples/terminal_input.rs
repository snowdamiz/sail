#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    use sail_client::terminal::{Grid, OutputUpdate};
    use sail_client::terminal_native::{
        NativeTerminal, TerminalKeyAction, TerminalKeyModifiers, TerminalKeyboardEvent,
        TerminalTheme,
    };
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        id: String,
        setup: String,
        #[serde(flatten)]
        input: Input,
    }
    #[derive(Deserialize)]
    #[serde(
        tag = "kind",
        rename_all = "camelCase",
        rename_all_fields = "camelCase"
    )]
    enum Input {
        Key {
            code: String,
            key: String,
            mods: u16,
            action: String,
            composing: bool,
            layout_character: Option<char>,
            macos: bool,
        },
        Paste {
            text: String,
        },
        Focus {
            focused: bool,
        },
    }

    let cases: Vec<Case> = serde_json::from_reader(std::io::stdin().lock())?;
    let mut output = Vec::with_capacity(cases.len());
    for case in cases {
        let grid = Grid::new(80, 24).unwrap();
        let mut engine = NativeTerminal::new(
            grid,
            TerminalTheme {
                foreground: 0xeeeeee,
                background: 0x080808,
                cursor: 0xb4cbff,
                palette: TerminalTheme::DARK_PALETTE,
            },
        )?;
        engine.resize(grid, 8, 16)?;
        engine.apply_output(OutputUpdate::Append(case.setup))?;
        let (normalized_key, encoded) = match case.input {
            Input::Key {
                code,
                key,
                mods,
                action,
                composing,
                layout_character,
                macos,
            } => {
                let event = TerminalKeyboardEvent {
                    code: &code,
                    key: &key,
                    modifiers: TerminalKeyModifiers::from_bits(mods)
                        .ok_or_else(|| anyhow::anyhow!("invalid modifiers"))?,
                    action: match action.as_str() {
                        "press" => TerminalKeyAction::Press,
                        "repeat" => TerminalKeyAction::Repeat,
                        "release" => TerminalKeyAction::Release,
                        _ => anyhow::bail!("unknown action"),
                    },
                    composing,
                    layout_character,
                    macos,
                }
                .normalized();
                (Some(event.key as u32), engine.encode_key(event)?)
            }
            Input::Paste { text } => (None, engine.encode_paste(&text)?),
            Input::Focus { focused } => (None, engine.encode_focus(focused)?),
        };
        output.push(json!({"id":case.id, "normalizedKey":normalized_key, "encoded":encoded}));
    }
    serde_json::to_writer(std::io::stdout().lock(), &output)?;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
