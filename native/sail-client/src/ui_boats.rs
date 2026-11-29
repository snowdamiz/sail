//! Boats panel modal and forwarded Boat sleeping-machine Wake banner.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, Role, div, point, prelude::*, px, rgb, rgba,
};

use crate::icons::{ICON_SAILBOAT, ICON_X, icon};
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
            // Machine is running/ready: render subtle connected Boat pill banner so parity checks can observe ready state.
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

    pub(crate) fn render_boats_modal(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let machines = self.state.boats_machines.clone();

        let mut list = div().flex().flex_col().gap_2p5();
        if machines.is_empty() {
            list = list.child(
                div()
                    .p_5()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(palette.bg_card))
                    .text_size(px(12.5))
                    .text_color(rgb(palette.fg_muted))
                    .child(self.state.boats_error.clone().unwrap_or_else(|| {
                        format!("{} (phase: {})", p06.no_boats, self.state.boats_phase)
                    })),
            );
        } else {
            for (idx, machine) in machines.iter().enumerate() {
                let status_lower = machine.status.to_ascii_lowercase();
                let is_running = status_lower == "running";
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

                list = list.child(
                    div()
                        .id(format!("boat-machine-row-{idx}"))
                        .p_3()
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(rgb(palette.border_card))
                        .bg(rgb(palette.bg_card))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2p5()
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
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg_primary))
                                                .child(machine.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.0))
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
                                            .px_2p5()
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .bg(rgb(palette.primary))
                                            .text_size(px(11.5))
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
                                            .px_2p5()
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .border_1()
                                            .border_color(rgb(palette.border_input))
                                            .bg(rgb(palette.bg_button_muted))
                                            .text_size(px(11.5))
                                            .text_color(rgb(palette.fg_secondary))
                                            .cursor_pointer()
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
                                            .px_2p5()
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .border_1()
                                            .border_color(rgb(palette.border_input))
                                            .bg(rgb(palette.bg_button_muted))
                                            .text_size(px(11.5))
                                            .text_color(rgb(palette.fg_primary))
                                            .cursor_pointer()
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
        }

        div()
            .id("boats-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x0000008c))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.close_modal_and_restore_focus(window, cx);
            }))
            .child(
                div()
                    .id("boats-modal")
                    .w(px(680.0))
                    .h(px(480.0))
                    .max_w_full()
                    .max_h_full()
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(palette.bg_popover))
                    .shadow(vec![BoxShadow {
                        color: rgba(0x00000066).into(),
                        offset: point(px(0.0), px(16.0)),
                        blur_radius: px(40.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .h(px(48.0))
                            .px_5()
                            .border_b_1()
                            .border_color(rgb(palette.border_subtle))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon(ICON_SAILBOAT, 16.0, palette.fg_secondary))
                                    .child(
                                        div()
                                            .text_size(px(14.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg_primary))
                                            .child(p06.boats),
                                    ),
                            )
                            .child(
                                div()
                                    .id("boats-modal-close")
                                    .role(Role::Button)
                                    .aria_label(p06.close)
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        this.close_modal_and_restore_focus(window, cx);
                                    }))
                                    .child(icon(ICON_X, 15.0, palette.fg_muted)),
                            ),
                    )
                    .child(
                        div()
                            .id("boats-modal-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_5()
                            .child(list),
                    ),
            )
            .into_any_element()
    }
}
