#[cfg(not(target_arch = "wasm32"))]
mod native {
    use gpui::{
        App, Bounds, Context, Entity, FocusHandle, Role, Subscription, TitlebarOptions, Window,
        WindowBounds, WindowDecorations, WindowOptions, div, point, prelude::*, px, rgb, size,
    };
    use sail_client::file_editor::{DocumentId, DocumentVersion, EditorLease, EditorSessions};
    use sail_client::source_editor::{SourceEditor, bind_source_editor_keys};
    use sail_client::theme::DARK_PALETTE;
    use serde::Deserialize;
    use std::time::Duration;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        name: String,
        contents: String,
        external_contents: String,
    }

    struct View {
        file: Fixture,
        editor: Entity<SourceEditor>,
        sessions: EditorSessions,
        document: DocumentId,
        lease: EditorLease,
        toolbar_focus: FocusHandle,
        _subscription: Subscription,
    }

    impl View {
        fn new(file: Fixture, window: &mut Window, cx: &mut Context<Self>) -> Self {
            let document = DocumentId {
                environment: "fixture".into(),
                workspace: "fixture".into(),
                document: "math".into(),
            };
            let mut sessions = EditorSessions::default();
            let lease = sessions.acquire(
                document.clone(),
                DocumentVersion {
                    revision: "1".into(),
                    contents: file.contents.clone().into(),
                },
                true,
                Duration::ZERO,
            );
            let editor = cx.new(|cx| {
                SourceEditor::new(
                    cx.focus_handle().tab_index(0).tab_stop(true),
                    file.contents.clone(),
                    "ts".into(),
                    true,
                    DARK_PALETTE,
                )
            });
            let subscription = cx.subscribe_in(&editor, window, |this, _, event, _, cx| {
                this.sessions
                    .change(&this.lease, event.0.clone(), Duration::ZERO);
                cx.notify();
            });
            Self {
                file,
                editor,
                sessions,
                document,
                lease,
                toolbar_focus: cx.focus_handle(),
                _subscription: subscription,
            }
        }
    }

    fn button(label: &'static str) -> gpui::Stateful<gpui::Div> {
        div()
            .id(label)
            .role(Role::Button)
            .aria_label(label)
            .px_3()
            .h(px(28.))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(rgb(0x161616))
            .child(label)
    }

    impl Render for View {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let status = format!("{:?}", self.sessions.status(&self.document).unwrap());
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(rgb(0x000000))
                .text_color(rgb(0xf5f5f5))
                .child(
                    div()
                        .h(px(52.))
                        .pl(px(122.))
                        .flex()
                        .items_center()
                        .child(self.file.name.clone()),
                )
                .child(
                    div()
                        .h(px(40.))
                        .track_focus(&self.toolbar_focus)
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.))
                        .child(
                            div()
                                .id("fixture-editor-status")
                                .role(Role::Label)
                                .aria_label(status.clone())
                                .child(status),
                        )
                        .child(button("Receive external revision").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.toolbar_focus.focus(window, cx);
                                this.sessions.observe(
                                    &this.document,
                                    DocumentVersion {
                                        revision: "2".into(),
                                        contents: this.file.external_contents.clone().into(),
                                    },
                                );
                                cx.notify();
                            },
                        )))
                        .child(button("Cancel conflicting save").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.toolbar_focus.focus(window, cx);
                                this.sessions.cancel_conflicting_save(&this.lease);
                                cx.notify();
                            },
                        )))
                        .child(button("Discard local draft").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.toolbar_focus.focus(window, cx);
                                if this.sessions.discard_conflicting_draft(&this.lease) {
                                    let text =
                                        this.sessions.contents(&this.document).unwrap().to_owned();
                                    this.editor.update(cx, |editor, cx| {
                                        editor.replace_document(text, true, window, cx)
                                    });
                                    cx.notify();
                                }
                            },
                        ))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .px(px(16.))
                        .pb(px(16.))
                        .child(self.editor.clone()),
                )
        }
    }

    pub fn run() -> anyhow::Result<()> {
        let fixture: Fixture = serde_json::from_str(include_str!(
            "../../../tests/migration/gpui/p07-source-editor-fixture.json"
        ))?;
        gpui_platform::application()
            .with_quit_mode(gpui::QuitMode::LastWindowClosed)
            .run(move |cx: &mut App| {
                cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
                bind_source_editor_keys(cx);
                let bounds = Bounds::centered(None, size(px(792.), px(496.)), cx);
                cx.open_window(
                    WindowOptions {
                        titlebar: Some(TitlebarOptions {
                            title: Some("Sail source editor fixture".into()),
                            appears_transparent: true,
                            traffic_light_position: Some(point(px(16.), px(19.))),
                        }),
                        window_decorations: Some(WindowDecorations::Client),
                        app_owns_titlebar_drag: true,
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    },
                    |window, cx| cx.new(|cx| View::new(fixture, window, cx)),
                )
                .expect("open editor fixture");
                cx.activate(true);
            });
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    native::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {}
