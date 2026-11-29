//! Boats workspace route (`BoatsFrame` + `ReadyBoatsView`) rendered inside the main right
//! workspace pane (`SidebarInset`) beside the persistent app sidebar, plus the forwarded
//! Boat sleeping-machine Wake banner.

use gpui::{AnyElement, Context, FontWeight, Role, Window, div, prelude::*, px, rgb};

use crate::icons::{
    ICON_PANEL_LEFT_CLOSE, ICON_PLUS, ICON_SAILBOAT, ICON_SERVER, ICON_SETTINGS_2, icon,
    sail_brand_mark,
};
use crate::state::SettingsSection;
use crate::theme::ThemePalette;
use crate::ui::ChatApp;

impl ChatApp {
    /// Inline banner rendered at the top of a forwarded Boat thread when its host machine is
    /// sleeping, waking, or stopped, allowing one-click Wake that restores live history & ready state.
    pub(crate) fn render_forwarded_boat_banner(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let machine = self.state.active_forwarded_boat()?.clone();
        let status = machine.status.to_ascii_lowercase();
        let is_waking = status == "waking"
            || self.state.boats_waking_machine_id.as_deref() == Some(machine.id.as_str());
        let is_sleeping = matches!(status.as_str(), "sleeping" | "stopped" | "paused");
        let p06 = self.state.locale.p06();

        if !is_sleeping && !is_waking {
            return Some(
                div()
                    .id("boat-ready-banner")
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(palette.success_border))
                    .bg(rgb(palette.success_bg))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_SAILBOAT, 14.0, palette.success_fg))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.success_fg))
                                    .child(format!("{} · {}", machine.name, p06.boat_ready)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg_muted))
                            .child(machine.region.clone().unwrap_or_default()),
                    )
                    .into_any_element(),
            );
        }

        let machine_id = machine.id.clone();
        Some(
            div()
                .id("boat-sleeping-banner")
                .px_4()
                .py_2p5()
                .border_b_1()
                .border_color(rgb(palette.warning_border))
                .bg(rgb(palette.warning_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon(ICON_SAILBOAT, 15.0, palette.warning_fg))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.warning_fg))
                                .child(if is_waking {
                                    format!("{} — {}", machine.name, p06.boat_waking)
                                } else {
                                    format!("{} — {}", machine.name, p06.boat_sleeping_banner)
                                }),
                        ),
                )
                .child(
                    div()
                        .id("boat-wake-banner-btn")
                        .role(Role::Button)
                        .aria_label(p06.wake_machine)
                        .px_3()
                        .py(px(5.0))
                        .rounded(px(7.0))
                        .bg(rgb(palette.primary))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.primary_fg))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.wake_boat_machine(machine_id.clone(), cx);
                        }))
                        .child(if is_waking {
                            p06.boat_waking
                        } else {
                            p06.wake_machine
                        }),
                )
                .into_any_element(),
        )
    }

    /// Exact Electron Sail `BoatsFrame` + `ReadyBoatsView` rendered inside the main right pane
    /// (`SidebarInset`) while keeping the left app sidebar visible.
    pub(crate) fn render_boats_workspace(
        &self,
        window: &Window,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let machines = self.state.boats_machines.clone();
        let awake_count = machines
            .iter()
            .filter(|m| {
                matches!(
                    m.status.to_ascii_lowercase().as_str(),
                    "running" | "working" | "idle"
                )
            })
            .count();

        let body_content: AnyElement = if machines.is_empty() {
            // Exact Electron `Empty` inside `SettingsGroup`
            div()
                .rounded(px(12.0))
                .border_1()
                .border_color(rgb(palette.border_card))
                .bg(rgb(if palette.is_dark { 0x090909 } else { palette.bg_card }))
                .px_6()
                .py_10()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .size(px(40.0))
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(rgb(palette.border_subtle))
                        .bg(rgb(palette.bg_elevated))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(ICON_SERVER, 18.0, palette.fg_muted)),
                )
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_primary))
                        .child("No machines yet"),
                )
                .child(
                    div()
                        .max_w(px(420.0))
                        .text_center()
                        .text_size(px(13.0))
                        .text_color(rgb(palette.fg_muted))
                        .child(self.state.boats_error.clone().unwrap_or_else(|| {
                            "A machine is a cloud computer your Sail agents work on. It sleeps when nobody's working, and sleeping is free.".to_owned()
                        })),
                )
                .child(
                    div()
                        .id("boats-empty-new-machine")
                        .role(Role::Button)
                        .aria_label("New machine")
                        .mt_2()
                        .h(px(32.0))
                        .px_3()
                        .rounded(px(8.0))
                        .bg(rgb(palette.primary))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.primary_fg))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _w, cx| {
                            this.state.status_toast =
                                Some("Connect a Boat host to create cloud machines.".to_owned());
                            this.publish_dom_state();
                            cx.notify();
                        }))
                        .child(icon(ICON_PLUS, 14.0, palette.primary_fg))
                        .child("New machine"),
                )
                .into_any_element()
        } else {
            let mut rows = div()
                .rounded(px(12.0))
                .border_1()
                .border_color(rgb(palette.border_card))
                .bg(rgb(if palette.is_dark {
                    0x090909
                } else {
                    palette.bg_card
                }))
                .flex()
                .flex_col()
                .overflow_hidden();

            for (idx, machine) in machines.iter().enumerate() {
                let status_lower = machine.status.to_ascii_lowercase();
                let is_running = matches!(status_lower.as_str(), "running" | "working" | "idle");
                let is_waking = status_lower == "waking"
                    || self.state.boats_waking_machine_id.as_deref() == Some(machine.id.as_str());
                let dot_color = if is_running {
                    palette.success_fg
                } else if is_waking {
                    palette.info_fg
                } else {
                    palette.warning_fg
                };
                let mid_wake = machine.id.clone();
                let mid_sleep = machine.id.clone();
                let latest_thread = machine.latest_thread_id.clone();
                let mid_open = machine.id.clone();

                let mut row = div()
                    .id(format!("boat-machine-row-{idx}"))
                    .px_4()
                    .py_3p5()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3();
                if idx > 0 {
                    row = row.border_t_1().border_color(rgb(palette.border_subtle));
                }

                rows = rows.child(
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .size(px(8.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(rgb(dot_color)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.fg_primary))
                                            .child(machine.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.0))
                                            .text_color(rgb(palette.fg_muted))
                                            .child(format!(
                                                "{} · {}{}",
                                                machine.status,
                                                machine.provider.as_deref().unwrap_or("boat"),
                                                machine
                                                    .region
                                                    .as_deref()
                                                    .map(|r| format!(" ({r})"))
                                                    .unwrap_or_default()
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(!is_running, |d| {
                                d.child(
                                    div()
                                        .id(format!("boat-wake-btn-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(p06.wake_machine)
                                        .h(px(30.0))
                                        .px_3()
                                        .rounded(px(7.0))
                                        .bg(rgb(palette.primary))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.primary_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.wake_boat_machine(mid_wake.clone(), cx);
                                        }))
                                        .child(if is_waking {
                                            p06.boat_waking
                                        } else {
                                            p06.wake_machine
                                        }),
                                )
                            })
                            .when(is_running, |d| {
                                d.child(
                                    div()
                                        .id(format!("boat-sleep-btn-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(p06.sleep_machine)
                                        .h(px(30.0))
                                        .px_3()
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(rgb(palette.border_input))
                                        .bg(rgb(palette.bg_canvas))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg_secondary))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.sleep_boat_machine(mid_sleep.clone(), cx);
                                        }))
                                        .child(p06.sleep_machine),
                                )
                            })
                            .when_some(latest_thread, |d, tid| {
                                d.child(
                                    div()
                                        .id(format!("boat-open-btn-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(p06.open_machine)
                                        .h(px(30.0))
                                        .px_3()
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(rgb(palette.border_input))
                                        .bg(rgb(palette.bg_canvas))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg_primary))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                        .on_click(cx.listener(move |this, _ev, window, cx| {
                                            this.open_boat_thread(
                                                mid_open.clone(),
                                                tid.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(p06.open_machine),
                                )
                            }),
                    ),
                );
            }

            div()
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .px_4()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg_primary))
                                                .child("Machines"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(rgb(palette.fg_muted))
                                                .child(machines.len().to_string()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(rgb(palette.fg_muted))
                                        .child("Cloud machines that sleep for free when no agent is working."),
                                ),
                        )
                        .when(awake_count > 0, |d| {
                            d.child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(format!("{awake_count} awake")),
                            )
                        }),
                )
                .child(rows)
                .into_any_element()
        };

        div()
            .id("boats-workspace")
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .bg(rgb(palette.bg_canvas))
            .child(
                // Exact Electron `WorkspacePageHeader`: h-[52px], border-b, pl-5 pr-3
                div()
                    .id("boats-workspace-header")
                    .h(px(52.0))
                    .flex_shrink_0()
                    .pl_5()
                    .pr_3()
                    .border_b_1()
                    .border_color(rgb(palette.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(self.state.sidebar_collapsed, |el| {
                                el.child(
                                    div()
                                        .id("boats-sidebar-expand-btn")
                                        .role(Role::Button)
                                        .aria_label("Expand sidebar")
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .rounded_lg()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.sidebar_collapsed = false;
                                            cx.notify();
                                        }))
                                        .child(icon(ICON_PANEL_LEFT_CLOSE, 16.0, palette.fg_muted)),
                                )
                            })
                            .child(sail_brand_mark(16.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg_primary))
                                    .child(p06.boats),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("boats-settings-btn")
                                    .role(Role::Button)
                                    .aria_label("Boat settings")
                                    .h(px(30.0))
                                    .px_2p5()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_canvas))
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg_primary))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                    .on_click(cx.listener(|this, _ev, _w, cx| {
                                        this.open_settings_section(
                                            SettingsSection::Environments,
                                            cx,
                                        );
                                    }))
                                    .child(icon(ICON_SETTINGS_2, 14.0, palette.fg_secondary))
                                    .child("Boat settings"),
                            )
                            .when(!machines.is_empty(), |bar| {
                                bar.child(
                                    div()
                                        .id("boats-new-machine-btn")
                                        .role(Role::Button)
                                        .aria_label("New machine")
                                        .h(px(30.0))
                                        .px_2p5()
                                        .rounded(px(7.0))
                                        .bg(rgb(palette.primary))
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.primary_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _ev, _w, cx| {
                                            this.state.status_toast = Some(
                                                "Ready to launch a new Boat machine.".to_owned(),
                                            );
                                            this.publish_dom_state();
                                            cx.notify();
                                        }))
                                        .child(icon(ICON_PLUS, 14.0, palette.primary_fg))
                                        .child("New machine"),
                                )
                            })
                            .when_some(
                                self.render_window_controls(window, palette),
                                |bar, controls| bar.child(controls),
                            ),
                    ),
            )
            .child(
                div()
                    .id("boats-workspace-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(768.0))
                            .mx_auto()
                            .px_6()
                            .py_6()
                            .flex()
                            .flex_col()
                            .gap_6()
                            .child(body_content),
                    ),
            )
            .into_any_element()
    }
}
