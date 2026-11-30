#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    use gpui::{
        App, Bounds, Context, Entity, Role, Subscription, TitlebarOptions, Window, WindowBounds,
        WindowDecorations, WindowOptions, div, point, prelude::*, px, rgb, size,
    };
    use sail_client::icons::SailAssets;
    use sail_client::theme::DARK_PALETTE;
    use sail_client::workspace_tree::{WorkspaceEntry, WorkspaceTree};
    use sail_client::workspace_tree_view::WorkspaceTreeView;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct FixtureData {
        entries: Vec<WorkspaceEntry>,
    }
    struct Fixture {
        tree: Entity<WorkspaceTreeView>,
        _observe: Subscription,
    }
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let selected = self.tree.read(cx).selected_file().unwrap_or("(none)");
            let label = format!("Selected file: {selected}");
            let row_count = format!("Visible rows: {}", self.tree.read(cx).visible_row_count());
            let hover = self.tree.read(cx).hovered_path().unwrap_or("(none)");
            let guides = if self.tree.read(cx).guides_visible() {
                "shown"
            } else {
                "hidden"
            };
            let tree_receipt = format!("{row_count}; Hovered row: {hover}; Guides: {guides}");
            div()
                .size_full()
                .bg(rgb(0))
                .p(px(16.))
                .pt(px(48.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .w(px(280.))
                        .h(px(340.))
                        .flex_shrink_0()
                        .child(self.tree.clone()),
                )
                .child(
                    div()
                        .id("selection-receipt")
                        .role(Role::Label)
                        .aria_label(label.clone())
                        .text_color(rgb(0xf5f5f5))
                        .child(label),
                )
                .child(
                    div()
                        .id("row-count-receipt")
                        .role(Role::Label)
                        .aria_label(tree_receipt)
                        .text_color(rgb(0xf5f5f5))
                        .child(row_count),
                )
        }
    }
    let f: FixtureData = serde_json::from_str(include_str!(
        "../../../tests/migration/gpui/p07-workspace-tree.json"
    ))?;
    let mut tree = WorkspaceTree::new(f.entries)?;
    let args = std::env::args().collect::<Vec<_>>();
    if args.iter().any(|arg| arg == "--expanded") {
        tree.set_expanded("src/", true);
        tree.set_expanded("src/utils/", true);
    }
    if args.iter().any(|arg| arg == "--selected") {
        tree.reveal_file("src/math.ts");
    }
    gpui_platform::application()
        .with_assets(SailAssets)
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
            let bounds = Bounds::centered(None, size(px(312.), px(430.)), cx);
            cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some("Sail workspace tree fixture".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(16.), px(19.))),
                    }),
                    app_owns_titlebar_drag: true,
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some("sail-workspace-tree-fixture".into()),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |_, cx| {
                    let tree = cx.new(|_| WorkspaceTreeView::new(tree, DARK_PALETTE));
                    cx.new(|cx| Fixture {
                        _observe: cx.observe(&tree, |_, _, cx| cx.notify()),
                        tree,
                    })
                },
            )
            .expect("open workspace tree fixture");
            cx.activate(true);
        });
    Ok(())
}
#[cfg(target_arch = "wasm32")]
fn main() {}
