pub mod composer;
pub mod state;
pub mod transport;
pub mod ui;
pub mod wire;

use std::borrow::Cow;

use composer::{Composer, bind_composer_keys};
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, FontWeight, KeyBinding, Role, TitlebarOptions,
    Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use transport::ClientLaunchConfig;
use ui::ChatApp;

const TITLE: &str = "Sail GPUI preview";
const CHAT_TITLE: &str = "Sail";
const PROJECT: &str = "Sail";
const THREAD: &str = "Release checklist";
pub(crate) const FONT: &str = "IBM Plex Sans";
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
    let width = config.window_width.unwrap_or(960.).max(480.);
    let height = config.window_height.unwrap_or(680.).max(400.);
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    let window = cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(CHAT_TITLE.into()),
                ..Default::default()
            }),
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
    let mut window_width = None;
    let mut window_height = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--preview" => preview = true,
            "--server" => server_url = args.next(),
            "--incumbent" => incumbent_url = args.next(),
            "--thread" => thread_id = args.next(),
            "--environment" => environment_id = args.next(),
            "--token" => token = args.next(),
            "--pair" | "--credential" => credential = args.next(),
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
    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            if cx.displays().is_empty() {
                eprintln!("Sail GPUI preview needs a desktop display");
                std::process::exit(1);
            }
            match launch_config {
                Some(config) => {
                    let outcome = open_chat(config, cx).and_then(|window| {
                        window.update(cx, |_, window, _| {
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
                                println!(
                                    "Sail GPUI preview ready (scale {})",
                                    window.scale_factor()
                                );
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
    use wasm_bindgen::prelude::*;

    use crate::transport::{ClientLaunchConfig, TransportCommand};

    thread_local! {
        static ACTIVE_TRANSPORT: RefCell<Option<mpsc::UnboundedSender<TransportCommand>>> =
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
        Application::with_platform(Rc::new(WebPlatform::new_with_backend(false, backend))).run(
            move |cx| {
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
            },
        );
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
        Application::with_platform(Rc::new(WebPlatform::new_with_backend(false, backend))).run(
            move |cx| {
                window_graphics_ready.set(true);
                match super::open_chat(config, cx) {
                    Ok(window) => {
                        let result = window.update(cx, |app, window, _| {
                            let tx = app.command_sender();
                            ACTIVE_TRANSPORT.with(|slot| *slot.borrow_mut() = Some(tx));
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
            },
        );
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
