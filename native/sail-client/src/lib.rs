mod code_line;
pub mod composer;
pub mod connection;
mod css_paint;
pub mod deeplink;
pub mod diff_panel;
pub mod diff_selection;
pub mod dpop;
pub mod file_editor;
pub mod highlights;
pub mod i18n;
pub mod icons;
pub mod keybindings;
pub mod markdown;
pub mod notifications;
pub mod palette;
pub mod persistence;
pub mod recorded_tree;
mod sampled_svg;
pub mod source_control;
pub mod source_editor;
pub mod state;
pub mod terminal;
#[cfg(all(feature = "ghostty-native", not(target_arch = "wasm32")))]
pub mod terminal_native;
#[cfg(all(feature = "ghostty-native", not(target_arch = "wasm32")))]
pub mod terminal_render;
#[cfg(all(feature = "ghostty-native", not(target_arch = "wasm32")))]
pub mod terminal_selection;
#[cfg(all(feature = "ghostty-native", not(target_arch = "wasm32")))]
pub mod terminal_view;
pub mod theme;
pub mod transport;
pub mod ui;
pub mod ui_boats;
pub mod ui_cards;
mod ui_diff;
pub use ui_diff::recorded_diff_row_surface;
pub mod ui_p06;
pub mod ui_palette;
pub mod ui_projects;
pub mod ui_settings;
pub mod wire;
pub mod wire_p06;
pub mod workspace_tree;
pub mod workspace_tree_view;

use std::borrow::Cow;

use composer::{Composer, bind_composer_keys};
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, FontWeight, KeyBinding, Role, TitlebarOptions,
    Window, WindowBounds, WindowDecorations, WindowOptions, actions, div, point, prelude::*, px,
    rgb, size,
};
use transport::ClientLaunchConfig;
use ui::{ChatApp, bind_chat_keys};

const TITLE: &str = "Sail GPUI preview";
const CHAT_TITLE: &str = "Sail";
const PROJECT: &str = "Sail";
const THREAD: &str = "Release checklist";
pub(crate) const FONT: &str = "IBM Plex Sans";
#[cfg(target_os = "macos")]
pub(crate) const CHAT_FONT: &str = ".SystemUIFont";
#[cfg(not(target_os = "macos"))]
pub(crate) const CHAT_FONT: &str = FONT;
pub(crate) const ACCENT: u32 = 0x8eb8ff;
pub const RELEASE_VERSION: &str = match option_env!("SAIL_RELEASE_VERSION") {
    Some(version) if !version.is_empty() => version,
    _ => env!("CARGO_PKG_VERSION"),
};

actions!(preview, [NextFocus, PreviousFocus]);

fn init_app_chrome(cx: &mut App) -> gpui::Result<()> {
    // WebGL2 and WebGPU expose different subpixel blending capabilities.
    cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf")),
    ])?;
    bind_composer_keys(cx);
    bind_chat_keys(cx);
    cx.bind_keys([
        KeyBinding::new("tab", NextFocus, None),
        KeyBinding::new("shift-tab", PreviousFocus, None),
    ]);
    Ok(())
}

fn open_fixture(cx: &mut App) -> gpui::Result<gpui::WindowHandle<Fixture>> {
    init_app_chrome(cx)?;
    let bounds = Bounds::centered(None, size(px(880.), px(560.)), cx);
    let window = cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(TITLE.into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("sail-client".into()),
            ..Default::default()
        },
        |window, cx| {
            let project = cx.focus_handle().tab_index(0).tab_stop(true);
            project.focus(window, cx);
            let composer =
                cx.new(|cx| Composer::new(cx.focus_handle().tab_index(1).tab_stop(true)));
            cx.new(|_| Fixture { project, composer })
        },
    )?;
    cx.activate(true);
    Ok(window)
}

fn open_chat(
    config: ClientLaunchConfig,
    cx: &mut App,
) -> gpui::Result<gpui::WindowHandle<ChatApp>> {
    init_app_chrome(cx)?;
    let width = config.window_width.unwrap_or(1180.).max(480.);
    let height = config.window_height.unwrap_or(760.).max(400.);
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    // Match Sail's Electron custom titlebar (`DesktopWindow.ts`):
    // hiddenInset + trafficLightPosition { x: 16, y: 19 } inside a 52px topbar on macOS,
    // and client-side decorations with matching custom window controls on Linux.
    let window = cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(CHAT_TITLE.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(16.), px(19.))),
            }),
            window_decorations: Some(WindowDecorations::Client),
            app_owns_titlebar_drag: true,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("sail-client".into()),
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| ChatApp::new(config, window, cx)),
    )?;
    cx.activate(true);
    Ok(window)
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_native_launch_config() -> Option<ClientLaunchConfig> {
    let mut args = std::env::args().skip(1);
    let mut preview = false;
    let mut server_url = std::env::var("SAIL_SERVER_URL")
        .ok()
        .filter(|s| !s.is_empty());
    let mut incumbent_url = std::env::var("SAIL_INCUMBENT_URL")
        .ok()
        .filter(|s| !s.is_empty());
    let mut thread_id = std::env::var("SAIL_THREAD_ID")
        .ok()
        .filter(|s| !s.is_empty());
    let mut environment_id = std::env::var("SAIL_ENVIRONMENT_ID")
        .ok()
        .filter(|s| !s.is_empty());
    let mut token = std::env::var("SAIL_ACCESS_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());
    let mut credential = std::env::var("SAIL_PAIR_CREDENTIAL")
        .ok()
        .filter(|s| !s.is_empty());
    let mut scopes = std::env::var("SAIL_SCOPES")
        .ok()
        .map(|raw| {
            raw.split([' ', ','])
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty());
    let mut draft = std::env::var("SAIL_DRAFT").ok().filter(|s| !s.is_empty());
    let mut caret = std::env::var("SAIL_CARET")
        .ok()
        .and_then(|s| s.parse::<usize>().ok());
    let mut theme = std::env::var("SAIL_THEME").ok().filter(|s| !s.is_empty());
    let mut locale = std::env::var("SAIL_LOCALE").ok().filter(|s| !s.is_empty());
    let mut state_dir = std::env::var("SAIL_CLIENT_STATE_DIR")
        .ok()
        .filter(|s| !s.is_empty());
    let mut initial_deep_link = std::env::var("SAIL_DEEP_LINK")
        .ok()
        .filter(|s| !s.is_empty());
    let mut open_workspace = std::env::var("SAIL_OPEN_WORKSPACE")
        .ok()
        .filter(|s| !s.is_empty());
    let mut window_width = None;
    let mut window_height = None;
    let mut experimental_recorded_diff = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--preview" => preview = true,
            "--server" => server_url = args.next(),
            "--incumbent" => incumbent_url = args.next(),
            "--thread" => thread_id = args.next(),
            "--environment" => environment_id = args.next(),
            "--token" => token = args.next(),
            "--pair" | "--credential" => credential = args.next(),
            "--draft" => draft = args.next(),
            "--caret" => caret = args.next().and_then(|raw| raw.parse::<usize>().ok()),
            "--theme" => theme = args.next(),
            "--locale" => locale = args.next(),
            "--state-dir" => state_dir = args.next(),
            "--url" | "--deep-link" => initial_deep_link = args.next(),
            "--open-workspace" | "--workspace" => open_workspace = args.next(),
            "--experimental-recorded-diff" => experimental_recorded_diff = true,
            "--scopes" => {
                scopes = args.next().map(|raw| {
                    raw.split([' ', ','])
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .collect()
                });
            }
            "--window-size" => {
                if let Some(raw) = args.next()
                    && let Some((w, h)) = raw.split_once('x')
                    && let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>())
                {
                    window_width = Some(w);
                    window_height = Some(h);
                }
            }
            other if other.starts_with("sail://") || other.starts_with("t3code://") => {
                initial_deep_link = Some(other.to_owned());
            }
            _ => {}
        }
    }

    if preview {
        return None;
    }
    let server_url = server_url?;
    Some(ClientLaunchConfig {
        server_url,
        incumbent_url,
        thread_id,
        environment_id,
        token,
        credential,
        scopes,
        window_width,
        window_height,
        draft,
        caret,
        theme,
        locale,
        state_dir,
        initial_deep_link,
        open_workspace,
        experimental_recorded_diff,
        start_revoked: None,
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_native() {
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "--version" || arg == "-V")
    {
        println!("sail-client {RELEASE_VERSION}");
        return;
    }
    let launch_config = parse_native_launch_config();
    let app = gpui_platform::application()
        .with_assets(icons::SailAssets)
        .with_quit_mode(gpui::QuitMode::LastWindowClosed);

    let active_ui_tx: std::sync::Arc<
        std::sync::Mutex<Option<futures_channel::mpsc::UnboundedSender<ui::UiAction>>>,
    > = std::sync::Arc::new(std::sync::Mutex::new(None));
    let url_ui_tx = active_ui_tx.clone();
    app.on_open_urls(move |urls| {
        if let Ok(guard) = url_ui_tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            for url in urls {
                let _ = tx.unbounded_send(ui::UiAction::ApplyDeepLink(url));
            }
        }
    });

    app.run(move |cx| {
        if cx.displays().is_empty() {
            eprintln!("Sail GPUI preview needs a desktop display");
            std::process::exit(1);
        }
        match launch_config {
            Some(config) => {
                let outcome = open_chat(config, cx).and_then(|window| {
                    window.update(cx, |app, window, _| {
                        if let Ok(mut guard) = active_ui_tx.lock() {
                            *guard = Some(app.ui_sender());
                        }
                        window.on_next_frame(|window, _| {
                            println!("Sail GPUI chat ready (scale {})", window.scale_factor());
                        });
                    })
                });
                if let Err(error) = outcome {
                    eprintln!("Could not open Sail GPUI chat: {error:#}");
                    std::process::exit(1);
                }
            }
            None => {
                let outcome = open_fixture(cx).and_then(|window| {
                    window.update(cx, |_, window, _| {
                        window.on_next_frame(|window, _| {
                            println!("Sail GPUI preview ready (scale {})", window.scale_factor());
                        });
                    })
                });
                if let Err(error) = outcome {
                    eprintln!("Could not open Sail GPUI preview: {error:#}");
                    std::process::exit(1);
                }
            }
        }
    });
}

struct Fixture {
    project: FocusHandle,
    composer: Entity<Composer>,
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let composer_focus = self.composer.read(cx).focus.clone();
        let focus_composer = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            composer_focus.focus(window, cx);
        };
        div()
            .size_full()
            .flex()
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(0xe8e8eb))
            .bg(rgb(0x18181b))
            .on_action(|_: &NextFocus, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousFocus, window, cx| window.focus_prev(cx))
            .child(
                div()
                    .w(px(204.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_r_1()
                    .border_color(rgb(0x333337))
                    .bg(rgb(0x202024))
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(PROJECT),
                    )
                    .child(
                        div()
                            .id("preview-thread")
                            .role(Role::Button)
                            .aria_label(THREAD)
                            .track_focus(&self.project)
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0x323237))
                            .bg(rgb(0x323237))
                            .focus(|style| style.border_color(rgb(ACCENT)))
                            .on_click(focus_composer)
                            .child(THREAD),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("thread-heading")
                            .role(Role::Heading)
                            .aria_label(THREAD)
                            .px_5()
                            .py_3()
                            .border_b_1()
                            .border_color(rgb(0x333337))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(THREAD),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .px_5()
                            .pt_6()
                            .child(
                                div()
                                    .self_end()
                                    .max_w_full()
                                    .rounded_lg()
                                    .px_3()
                                    .py_2()
                                    .bg(rgb(0x34343b))
                                    .child("What is left before the release?"),
                            )
                            .child("Build the client, verify the fixture, and review the results."),
                    )
                    .child(div().px_5().pb_5().child(self.composer.clone())),
            )
    }
}

#[cfg(target_arch = "wasm32")]
pub mod web {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use futures_channel::{mpsc, oneshot};
    use gpui::Application;
    use gpui_web::{WebBackendPreference, WebPlatform};
    use wasm_bindgen::{JsCast, prelude::*};

    use crate::connection::RelayHostRegistration;
    use crate::i18n::Locale;
    use crate::icons::SailAssets;
    use crate::state::SettingsSection;
    use crate::theme::ThemeMode;
    use crate::transport::{ClientLaunchConfig, TransportCommand};
    use crate::ui::UiAction;

    thread_local! {
        static ACTIVE_TRANSPORT: RefCell<Option<mpsc::UnboundedSender<TransportCommand>>> =
            const { RefCell::new(None) };
        static ACTIVE_UI: RefCell<Option<mpsc::UnboundedSender<UiAction>>> =
            const { RefCell::new(None) };
    }

    fn parse_backend(backend: &str) -> Result<WebBackendPreference, JsValue> {
        match backend {
            "auto" => Ok(WebBackendPreference::Auto),
            "webgpu" => Ok(WebBackendPreference::WebGpu),
            "webgl" => Ok(WebBackendPreference::WebGl),
            _ => Err(JsValue::from_str("Unknown graphics backend")),
        }
    }

    #[wasm_bindgen]
    pub async fn start(backend: String) -> Result<(), JsValue> {
        let backend = parse_backend(&backend)?;
        gpui_platform::web_init();
        let (complete, launched) = oneshot::channel();
        let graphics_ready = Rc::new(Cell::new(false));
        let window_graphics_ready = graphics_ready.clone();
        Application::with_platform(Rc::new(WebPlatform::new_with_backend(false, backend)))
            .with_assets(SailAssets)
            .run(move |cx| {
                window_graphics_ready.set(true);
                match super::open_fixture(cx) {
                    Ok(window) => {
                        let result = window.update(cx, |_, window, _| {
                            window.on_next_frame(move |window, _| {
                                let _ = complete.send(Ok(window.scale_factor()));
                            });
                        });
                        if let Err(error) = result {
                            web_sys::console::error_1(&error.to_string().into());
                        }
                    }
                    Err(error) => {
                        let _ = complete.send(Err(error.to_string()));
                    }
                }
            });
        // GPUI drops the launch callback if neither graphics backend can start.
        let scale = launched
            .await
            .map_err(|_| {
                if !graphics_ready.get() {
                    attribute("error", "graphics");
                    JsValue::from_str("GPUI graphics initialization failed")
                } else {
                    JsValue::from_str("GPUI did not present a window")
                }
            })?
            .map_err(|error| JsValue::from_str(&error))?;
        attribute("scale", &scale.to_string());
        Ok(())
    }

    #[wasm_bindgen]
    pub async fn start_chat(backend: String, config_json: String) -> Result<(), JsValue> {
        let backend = parse_backend(&backend)?;
        let config: ClientLaunchConfig = serde_json::from_str(&config_json)
            .map_err(|err| JsValue::from_str(&format!("Invalid chat config: {err}")))?;
        gpui_platform::web_init();
        let (complete, launched) = oneshot::channel();
        let graphics_ready = Rc::new(Cell::new(false));
        let window_graphics_ready = graphics_ready.clone();
        Application::with_platform(Rc::new(WebPlatform::new_with_backend(false, backend)))
            .with_assets(SailAssets)
            .run(move |cx| {
                window_graphics_ready.set(true);
                match super::open_chat(config, cx) {
                    Ok(window) => {
                        let result = window.update(cx, |app, window, _| {
                            let tx = app.command_sender();
                            ACTIVE_TRANSPORT.with(|slot| *slot.borrow_mut() = Some(tx));
                            let ui_tx = app.ui_sender();
                            ACTIVE_UI.with(|slot| *slot.borrow_mut() = Some(ui_tx));
                            window.on_next_frame(move |window, _| {
                                let _ = complete.send(Ok(window.scale_factor()));
                            });
                        });
                        if let Err(error) = result {
                            web_sys::console::error_1(&error.to_string().into());
                        }
                    }
                    Err(error) => {
                        let _ = complete.send(Err(error.to_string()));
                    }
                }
            });
        let scale = launched
            .await
            .map_err(|_| {
                if !graphics_ready.get() {
                    attribute("error", "graphics");
                    JsValue::from_str("GPUI graphics initialization failed")
                } else {
                    JsValue::from_str("GPUI did not present a window")
                }
            })?
            .map_err(|error| JsValue::from_str(&error))?;
        attribute("scale", &scale.to_string());
        Ok(())
    }

    fn send_transport_cmd(cmd: TransportCommand) {
        ACTIVE_TRANSPORT.with(|slot| {
            if let Some(tx) = slot.borrow().as_ref() {
                let _ = tx.unbounded_send(cmd);
            }
        });
    }

    fn send_ui_action(action: UiAction) {
        ACTIVE_UI.with(|slot| {
            if let Some(tx) = slot.borrow().as_ref() {
                let _ = tx.unbounded_send(action);
            }
        });
    }

    pub fn copy_text_to_browser_clipboard(text: &str) {
        let Some(window) = web_sys::window() else {
            return;
        };
        if let Ok(func) = js_sys::Reflect::get(&window, &JsValue::from_str("__sailCopyText"))
            && let Some(func) = func.dyn_ref::<js_sys::Function>()
        {
            let _ = func.call1(&window, &JsValue::from_str(text));
        }
    }

    pub fn open_browser_file_picker(ui_tx: mpsc::UnboundedSender<UiAction>) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Ok(func) = js_sys::Reflect::get(&window, &JsValue::from_str("__sailPickFile")) else {
            return;
        };
        let Some(func) = func.dyn_ref::<js_sys::Function>() else {
            return;
        };
        let callback = Closure::once_into_js(
            move |name: String, mime_type: String, bytes: js_sys::Uint8Array| {
                let _ = ui_tx.unbounded_send(UiAction::UploadAttachment {
                    name,
                    mime_type,
                    bytes: bytes.to_vec(),
                });
            },
        );
        let _ = func.call1(&window, &callback);
    }

    #[wasm_bindgen]
    pub fn force_disconnect() {
        send_transport_cmd(TransportCommand::ForceDisconnect);
    }

    #[wasm_bindgen]
    pub fn cancel_stream() {
        send_transport_cmd(TransportCommand::CancelThreadStream);
    }

    #[wasm_bindgen]
    pub fn retry_now() {
        send_transport_cmd(TransportCommand::RetryNow);
    }

    #[wasm_bindgen]
    pub fn submit_credential(credential: String) {
        send_transport_cmd(TransportCommand::SubmitCredential { credential });
    }

    #[wasm_bindgen]
    pub fn select_thread(thread_id: String) {
        send_transport_cmd(TransportCommand::SelectThread {
            thread_id,
            after_sequence: None,
        });
    }

    #[wasm_bindgen]
    pub fn send_message_probe(thread_id: String, text: String) {
        let command_id = crate::transport::generate_id("probe-cmd");
        let message_id = crate::transport::generate_id("probe-msg");
        send_transport_cmd(TransportCommand::SendMessage {
            command_id,
            thread_id,
            message_id,
            text,
        });
    }

    #[wasm_bindgen]
    pub fn stop_active_run(
        thread_id: String,
        active_run_id: Option<String>,
        supports_thread_stop: bool,
    ) {
        let command_id = crate::transport::generate_id("stop");
        send_transport_cmd(TransportCommand::StopThread {
            command_id,
            thread_id,
            active_run_id,
            supports_thread_stop,
        });
    }

    #[wasm_bindgen]
    pub fn set_theme(theme: String) {
        if let Some(mode) = ThemeMode::parse(&theme) {
            send_ui_action(UiAction::SetTheme(mode));
        }
    }

    #[wasm_bindgen]
    pub fn set_locale(locale: String) {
        if let Some(parsed) = Locale::parse(&locale) {
            send_ui_action(UiAction::SetLocale(parsed));
        }
    }

    #[wasm_bindgen]
    pub fn set_draft(text: String, caret_utf16: usize) {
        send_ui_action(UiAction::SetDraft { text, caret_utf16 });
    }

    #[wasm_bindgen]
    pub fn submit_composer(mode: Option<String>) {
        send_ui_action(UiAction::SubmitComposer { mode });
    }

    #[wasm_bindgen]
    pub fn upload_attachment(name: String, mime_type: String, bytes: Vec<u8>) {
        send_ui_action(UiAction::UploadAttachment {
            name,
            mime_type,
            bytes,
        });
    }

    #[wasm_bindgen]
    pub fn remove_attachment(attachment_id: String) {
        send_ui_action(UiAction::RemoveAttachment(attachment_id));
    }

    #[wasm_bindgen]
    pub fn scroll_to_y(y: f32) {
        send_ui_action(UiAction::ScrollToY(y));
    }

    #[wasm_bindgen]
    pub fn scroll_to_bottom() {
        send_ui_action(UiAction::ScrollToBottom);
    }

    #[wasm_bindgen]
    pub fn select_transcript_range(start: usize, end: usize) {
        send_ui_action(UiAction::SelectTranscriptRange { start, end });
    }

    #[wasm_bindgen]
    pub fn copy_transcript_selection() {
        send_ui_action(UiAction::CopyTranscriptSelection);
    }

    #[wasm_bindgen]
    pub fn copy_first_code_block() {
        send_ui_action(UiAction::CopyFirstCodeBlock);
    }

    #[wasm_bindgen]
    pub fn toggle_wrap_first_code_block() {
        send_ui_action(UiAction::ToggleWrapFirstCodeBlock);
    }

    #[wasm_bindgen]
    pub fn expand_item(item_id: String) {
        send_ui_action(UiAction::ExpandItem(item_id));
    }

    #[wasm_bindgen]
    pub fn load_older_history() {
        send_ui_action(UiAction::LoadOlderHistory);
    }

    #[wasm_bindgen]
    pub fn respond_approval(request_id: String, decision: String) {
        send_ui_action(UiAction::RespondApproval {
            request_id,
            decision,
        });
    }

    #[wasm_bindgen]
    pub fn submit_user_input(request_id: String, answers_json: String) {
        if let Ok(answers) = serde_json::from_str(&answers_json) {
            send_ui_action(UiAction::SubmitUserInput {
                request_id,
                answers,
            });
        }
    }

    #[wasm_bindgen]
    pub fn dismiss_user_input(request_id: String) {
        send_ui_action(UiAction::DismissUserInput { request_id });
    }

    #[wasm_bindgen]
    pub fn submit_secret(turn_item_id: String, secret: String) {
        send_ui_action(UiAction::SubmitSecret {
            turn_item_id,
            secret,
        });
    }

    #[wasm_bindgen]
    pub fn decline_secret(turn_item_id: String) {
        send_ui_action(UiAction::DeclineSecret { turn_item_id });
    }

    #[wasm_bindgen]
    pub fn toggle_secret_reveal(turn_item_id: String) {
        send_ui_action(UiAction::ToggleSecretReveal { turn_item_id });
    }

    #[wasm_bindgen]
    pub fn fork_thread(run_id: Option<String>, title: Option<String>) {
        send_ui_action(UiAction::ForkThread { run_id, title });
    }

    #[wasm_bindgen]
    pub fn set_model(instance_id: String, model: String) {
        send_ui_action(UiAction::SetModel { instance_id, model });
    }

    #[wasm_bindgen]
    pub fn set_runtime_mode(mode: String) {
        send_ui_action(UiAction::SetRuntimeMode(mode));
    }

    #[wasm_bindgen]
    pub fn set_interaction_mode(mode: String) {
        send_ui_action(UiAction::SetInteractionMode(mode));
    }

    #[wasm_bindgen]
    pub fn edit_queued_run(run_id: String, new_text: String) {
        send_ui_action(UiAction::EditQueuedRun { run_id, new_text });
    }

    #[wasm_bindgen]
    pub fn cancel_queued_run(run_id: String) {
        send_ui_action(UiAction::CancelQueuedRun { run_id });
    }

    #[wasm_bindgen]
    pub fn steer_queued_run(run_id: String) {
        send_ui_action(UiAction::SteerQueuedRun { run_id });
    }

    #[wasm_bindgen]
    pub fn resume_queue() {
        send_ui_action(UiAction::ResumeQueue);
    }

    #[wasm_bindgen]
    pub fn resume_thread() {
        send_ui_action(UiAction::ResumeThread);
    }

    #[wasm_bindgen]
    pub fn force_stop_thread() {
        send_ui_action(UiAction::ForceStopThread);
    }

    #[wasm_bindgen]
    pub fn accept_mention(index: usize) {
        send_ui_action(UiAction::AcceptMention(index));
    }

    #[wasm_bindgen]
    pub fn toggle_shortcuts() {
        send_ui_action(UiAction::ToggleShortcuts);
    }

    // ── P06 WASM bindings ───────────────────────────────────────────────

    #[wasm_bindgen]
    pub fn open_command_palette() {
        send_ui_action(UiAction::OpenCommandPalette);
    }

    #[wasm_bindgen]
    pub fn close_modal() {
        send_ui_action(UiAction::CloseModal);
    }

    #[wasm_bindgen]
    pub fn set_palette_query(query: String) {
        send_ui_action(UiAction::SetPaletteQuery(query));
    }

    #[wasm_bindgen]
    pub fn move_palette_selection(delta: i32) {
        send_ui_action(UiAction::MovePaletteSelection(delta as isize));
    }

    #[wasm_bindgen]
    pub fn execute_palette_selection() {
        send_ui_action(UiAction::ExecutePaletteSelection);
    }

    #[wasm_bindgen]
    pub fn open_settings(section: String) {
        send_ui_action(UiAction::OpenSettings(SettingsSection::parse(&section)));
    }

    #[wasm_bindgen]
    pub fn open_projects() {
        send_ui_action(UiAction::OpenProjects);
    }

    #[wasm_bindgen]
    pub fn open_boats() {
        send_ui_action(UiAction::OpenBoats);
    }

    #[wasm_bindgen]
    pub fn create_project(workspace_root: String, title: String) {
        send_ui_action(UiAction::CreateProject {
            workspace_root,
            title,
        });
    }

    #[wasm_bindgen]
    pub fn create_new_thread(project_id: Option<String>, title: Option<String>) {
        send_ui_action(UiAction::NewThread { project_id, title });
    }

    #[wasm_bindgen]
    pub fn list_vcs_refs(cwd: String) {
        send_ui_action(UiAction::ListVcsRefs { cwd });
    }

    #[wasm_bindgen]
    pub fn create_worktree(cwd: String, ref_name: String, new_ref_name: Option<String>) {
        send_ui_action(UiAction::CreateWorktree {
            cwd,
            ref_name,
            new_ref_name,
        });
    }

    #[wasm_bindgen]
    pub fn remove_worktree(cwd: String, path: String, force: bool) {
        send_ui_action(UiAction::RemoveWorktree { cwd, path, force });
    }

    #[wasm_bindgen]
    pub fn set_synced_preference(key: String, value_json: String) {
        if let Ok(value) = serde_json::from_str(&value_json) {
            send_ui_action(UiAction::SetSyncedPreference { key, value });
        }
    }

    #[wasm_bindgen]
    pub fn set_sync_client_preferences(enabled: bool) {
        send_ui_action(UiAction::SetSyncClientPreferences(enabled));
    }

    #[wasm_bindgen]
    pub fn rebind_keybinding(command: String, key: String) {
        send_ui_action(UiAction::RebindKeybinding { command, key });
    }

    #[wasm_bindgen]
    pub fn reset_keybinding(command: String) {
        send_ui_action(UiAction::ResetKeybinding { command });
    }

    #[wasm_bindgen]
    pub fn pair_direct_environment(
        environment_id: String,
        label: String,
        http_base_url: String,
        token: Option<String>,
        ssh_host: Option<String>,
    ) {
        send_ui_action(UiAction::PairDirectEnvironment {
            environment_id,
            label,
            http_base_url,
            token,
            ssh_host,
        });
    }

    #[wasm_bindgen]
    pub fn switch_cloud_account(
        account_id: String,
        email: Option<String>,
        display_name: Option<String>,
        relay_hosts_json: String,
    ) {
        let relay_hosts: Vec<RelayHostRegistration> =
            serde_json::from_str(&relay_hosts_json).unwrap_or_default();
        send_ui_action(UiAction::SwitchCloudAccount {
            account_id,
            email,
            display_name,
            relay_hosts,
        });
    }

    #[wasm_bindgen]
    pub fn sign_out_cloud_account() {
        send_ui_action(UiAction::SignOutCloudAccount);
    }

    #[wasm_bindgen]
    pub fn switch_environment(environment_id: String) {
        send_ui_action(UiAction::SwitchEnvironment { environment_id });
    }

    #[wasm_bindgen]
    pub fn revoke_active_environment(reason: String) {
        send_ui_action(UiAction::RevokeActiveEnvironment { reason });
    }

    #[wasm_bindgen]
    pub fn wake_boat_machine(machine_id: String) {
        send_ui_action(UiAction::WakeBoatMachine { machine_id });
    }

    #[wasm_bindgen]
    pub fn sleep_boat_machine(machine_id: String) {
        send_ui_action(UiAction::SleepBoatMachine { machine_id });
    }

    #[wasm_bindgen]
    pub fn open_boat_thread(machine_id: String, thread_id: String) {
        send_ui_action(UiAction::OpenBoatThread {
            machine_id,
            thread_id,
        });
    }

    #[wasm_bindgen]
    pub fn apply_deep_link(url: String) {
        send_ui_action(UiAction::ApplyDeepLink(url));
    }

    #[wasm_bindgen]
    pub fn copy_thread_deep_link() {
        send_ui_action(UiAction::CopyThreadDeepLink);
    }

    #[wasm_bindgen]
    pub fn navigate_back() {
        send_ui_action(UiAction::NavigateBack);
    }

    #[wasm_bindgen]
    pub fn navigate_forward() {
        send_ui_action(UiAction::NavigateForward);
    }

    #[wasm_bindgen]
    pub fn toggle_settled_shelf() {
        send_ui_action(UiAction::ToggleSettledShelf);
    }

    #[wasm_bindgen]
    pub fn set_notification_mode(mode: String) {
        send_ui_action(UiAction::SetNotificationMode(mode));
    }

    #[wasm_bindgen]
    pub fn set_window_focused(focused: bool) {
        send_ui_action(UiAction::SetWindowFocused(focused));
    }

    #[wasm_bindgen]
    pub fn set_scheduled_task_enabled(task_id: String, enabled: bool) {
        send_ui_action(UiAction::SetScheduledTaskEnabled { task_id, enabled });
    }

    #[wasm_bindgen]
    pub fn run_scheduled_task_now(task_id: String) {
        send_ui_action(UiAction::RunScheduledTaskNow { task_id });
    }

    #[wasm_bindgen]
    pub fn delete_scheduled_task(task_id: String) {
        send_ui_action(UiAction::DeleteScheduledTask { task_id });
    }

    pub fn attribute(name: &str, value: &str) {
        if let Some(root) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.document_element())
        {
            let name = format!("data-{name}");
            if root.get_attribute(&name).as_deref() != Some(value) {
                let _ = root.set_attribute(&name, value);
            }
        }
    }
}
