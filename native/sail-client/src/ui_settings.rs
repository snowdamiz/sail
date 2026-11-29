//! Settings modal (`AppRouteModal` + `SettingsSidebarNav`) matching Sail's incumbent settings
//! layout, synced vs device-local preferences, keybindings editor, providers, automations,
//! projects/worktrees, and multi-environment direct/cloud-relay connection manager.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, Role, div, point, prelude::*, px, rgb, rgba,
};
use serde_json::json;

use crate::connection::RouteKind;
use crate::i18n::Locale;
use crate::icons::{
    ICON_ALERT_CIRCLE, ICON_CHECK, ICON_FOLDER, ICON_GLOBE, ICON_KEYBOARD, ICON_LAPTOP,
    ICON_LIST_CHECKS, ICON_MESSAGE_SQUARE, ICON_MOON, ICON_SEARCH, ICON_SETTINGS, ICON_SHIELD,
    ICON_SPARKLES, ICON_SUN, ICON_X, icon,
};
use crate::notifications::NotificationMode;
use crate::state::SettingsSection;
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui::ChatApp;

fn section_icon(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::General => ICON_SETTINGS,
        SettingsSection::Appearance => ICON_SUN,
        SettingsSection::Chat => ICON_MESSAGE_SQUARE,
        SettingsSection::Keybindings => ICON_KEYBOARD,
        SettingsSection::Providers => ICON_SPARKLES,
        SettingsSection::Automations => ICON_LIST_CHECKS,
        SettingsSection::Projects => ICON_FOLDER,
        SettingsSection::Environments => ICON_GLOBE,
    }
}

fn route_kind_label(kind: RouteKind, locale: Locale) -> &'static str {
    let p = locale.p06();
    match kind {
        RouteKind::Loopback => p.route_local,
        RouteKind::Lan => p.route_lan,
        RouteKind::Tailnet | RouteKind::Vpn => p.route_tailscale,
        RouteKind::Public => "HTTPS",
        RouteKind::Ssh => p.route_ssh,
        RouteKind::Relay => p.route_relay,
    }
}

fn badge_pill(label: &str, bg: u32, border: u32, fg: u32) -> AnyElement {
    div()
        .px(px(6.0))
        .py(px(1.5))
        .rounded(px(5.0))
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(bg))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .child(label.to_owned())
        .into_any_element()
}

fn setting_card(
    title: impl Into<String>,
    subtitle: Option<String>,
    badge: Option<AnyElement>,
    control: AnyElement,
    palette: ThemePalette,
) -> AnyElement {
    div()
        .p_3p5()
        .rounded(px(10.0))
        .border_1()
        .border_color(rgb(palette.border_card))
        .bg(rgb(palette.bg_card))
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg_primary))
                                .child(title.into()),
                        )
                        .when_some(badge, |d, b| d.child(b)),
                )
                .when_some(subtitle, |d, sub| {
                    d.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(palette.fg_muted))
                            .child(sub),
                    )
                }),
        )
        .child(control)
        .into_any_element()
}

impl ChatApp {
    pub(crate) fn render_settings_modal(
        &self,
        active_section: SettingsSection,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = self.state.locale;
        let p06 = locale.p06();
        let search_query = self.state.settings_search_query.to_ascii_lowercase();

        // Left SettingsSidebarNav
        let mut nav_list = div()
            .id("settings-nav-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2p5()
            .py_2()
            .flex()
            .flex_col()
            .gap(px(2.0));

        for section in SettingsSection::ALL {
            let label = section.label(locale);
            if !search_query.is_empty()
                && !label.to_ascii_lowercase().contains(&search_query)
                && !section.slug().contains(&search_query)
            {
                continue;
            }
            let is_active = *section == active_section;
            let target = *section;
            nav_list = nav_list.child(
                div()
                    .id(format!("settings-nav-{}", section.slug()))
                    .role(Role::Button)
                    .aria_label(label)
                    .w_full()
                    .px_2p5()
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .bg(rgb(if is_active {
                        palette.bg_row_selected
                    } else {
                        palette.bg_card
                    }))
                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.open_settings_section(target, cx);
                    }))
                    .child(icon(
                        section_icon(*section),
                        14.0,
                        if is_active {
                            palette.fg_primary
                        } else {
                            palette.fg_muted
                        },
                    ))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(rgb(if is_active {
                                palette.fg_primary
                            } else {
                                palette.fg_secondary
                            }))
                            .child(label),
                    ),
            );
        }

        let content = match active_section {
            SettingsSection::General => self.render_settings_general(palette, cx),
            SettingsSection::Appearance => self.render_settings_appearance(palette, cx),
            SettingsSection::Chat => self.render_settings_chat(palette, cx),
            SettingsSection::Keybindings => self.render_settings_keybindings(palette, cx),
            SettingsSection::Providers => self.render_settings_providers(palette, cx),
            SettingsSection::Automations => self.render_settings_automations(palette, cx),
            SettingsSection::Projects => self.render_projects_worktrees_body(palette, cx),
            SettingsSection::Environments => self.render_settings_environments(palette, cx),
        };

        div()
            .id("settings-modal-backdrop")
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
                    .id("settings-modal")
                    .w(px(860.0))
                    .h(px(620.0))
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
                        // AppRouteModal 48px header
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
                                    .child(icon(ICON_SETTINGS, 16.0, palette.fg_secondary))
                                    .child(
                                        div()
                                            .text_size(px(14.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg_primary))
                                            .child(format!(
                                                "{} · {}",
                                                p06.settings,
                                                active_section.label(locale)
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id("settings-modal-close")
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
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(
                                // Left SettingsSidebarNav (210px)
                                div()
                                    .w(px(210.0))
                                    .flex_shrink_0()
                                    .border_r_1()
                                    .border_color(rgb(palette.border_subtle))
                                    .bg(rgb(palette.bg_card))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div().px_2p5().pt_2p5().pb_1().child(
                                            div()
                                                .h(px(30.0))
                                                .px_2p5()
                                                .rounded(px(7.0))
                                                .border_1()
                                                .border_color(rgb(palette.border_input))
                                                .bg(rgb(palette.bg_popover))
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(icon(ICON_SEARCH, 12.0, palette.fg_muted))
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(11.5))
                                                        .text_color(rgb(palette.fg_muted))
                                                        .child(
                                                            if self
                                                                .state
                                                                .settings_search_query
                                                                .is_empty()
                                                            {
                                                                p06.search_settings.to_owned()
                                                            } else {
                                                                self.state
                                                                    .settings_search_query
                                                                    .clone()
                                                            },
                                                        ),
                                                ),
                                        ),
                                    )
                                    .child(nav_list),
                            )
                            .child(
                                // Right content body
                                div()
                                    .id("settings-content-scroll")
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .px_6()
                                    .py_5()
                                    .child(content),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_settings_general(&self, palette: ThemePalette, cx: &mut Context<Self>) -> AnyElement {
        let locale = self.state.locale;
        let p06 = locale.p06();
        let sync_enabled = self.state.persisted.sync_client_preferences;
        let ts_fmt = self.state.synced_pref_str("timestampFormat", "locale");
        let notif_mode = self.state.persisted.notification_mode;
        let in_app_notif = self.state.persisted.in_app_notifications_enabled;

        let synced_badge = || {
            badge_pill(
                p06.synced_badge,
                palette.info_bg,
                palette.info_border,
                palette.info_fg,
            )
        };
        let local_badge = || {
            badge_pill(
                p06.local_only_badge,
                palette.bg_chip,
                palette.border_input,
                palette.fg_muted,
            )
        };

        // Language selector row (all 7 locales)
        let mut lang_pills = div().flex().flex_wrap().gap_1p5().justify_end();
        for loc in Locale::ALL {
            let active = *loc == locale;
            let target = *loc;
            lang_pills = lang_pills.child(
                div()
                    .id(format!("settings-locale-{}", loc.code()))
                    .role(Role::Button)
                    .aria_label(loc.native_name())
                    .px_2p5()
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if active {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if active {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(if active {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.set_synced_locale(target, cx);
                    }))
                    .child(loc.native_name()),
            );
        }

        // Timestamp format selector
        let mut ts_pills = div().flex().items_center().gap_1p5();
        for (val, label) in [("locale", "Auto"), ("12-hour", "12h"), ("24-hour", "24h")] {
            let active = ts_fmt == val;
            let next_val = val.to_owned();
            ts_pills = ts_pills.child(
                div()
                    .id(format!("settings-ts-{val}"))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2p5()
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if active {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if active {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if active {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.set_synced_preference("timestampFormat", json!(next_val), cx);
                    }))
                    .child(label),
            );
        }

        // Sync preferences toggle (local-only)
        let sync_btn = div()
            .id("settings-sync-prefs-toggle")
            .role(Role::Button)
            .aria_label(p06.sync_preferences)
            .px_3()
            .py(px(5.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(rgb(if sync_enabled {
                palette.success_border
            } else {
                palette.border_input
            }))
            .bg(rgb(if sync_enabled {
                palette.success_bg
            } else {
                palette.bg_button_muted
            }))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if sync_enabled {
                palette.success_fg
            } else {
                palette.fg_secondary
            }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _ev, _w, cx| {
                this.state.set_sync_client_preferences(!sync_enabled);
                this.publish_dom_state();
                cx.notify();
            }))
            .child(if sync_enabled {
                p06.enabled
            } else {
                p06.disabled
            })
            .into_any_element();

        // Notification mode pills (local-only)
        let mut notif_pills = div().flex().items_center().gap_1p5();
        for (mode, label) in [
            (NotificationMode::Off, p06.notif_off),
            (NotificationMode::Unfocused, p06.notif_unfocused),
            (NotificationMode::Always, p06.notif_always),
        ] {
            let active = notif_mode == mode;
            notif_pills = notif_pills.child(
                div()
                    .id(format!("settings-notif-{}", mode.slug()))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2p5()
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if active {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if active {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if active {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.state.set_notification_mode(mode);
                        this.publish_dom_state();
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let in_app_btn = div()
            .id("settings-in-app-notif-toggle")
            .role(Role::Button)
            .aria_label(p06.in_app_toasts)
            .px_3()
            .py(px(5.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(rgb(if in_app_notif {
                palette.success_border
            } else {
                palette.border_input
            }))
            .bg(rgb(if in_app_notif {
                palette.success_bg
            } else {
                palette.bg_button_muted
            }))
            .text_size(px(11.5))
            .text_color(rgb(if in_app_notif {
                palette.success_fg
            } else {
                palette.fg_secondary
            }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _ev, _w, cx| {
                this.state.set_in_app_notifications(!in_app_notif);
                this.publish_dom_state();
                cx.notify();
            }))
            .child(if in_app_notif {
                p06.enabled
            } else {
                p06.disabled
            })
            .into_any_element();

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(setting_card(
                p06.language,
                Some(format!(
                    "Active: {} ({})",
                    locale.native_name(),
                    locale.code()
                )),
                Some(synced_badge()),
                lang_pills.into_any_element(),
                palette,
            ))
            .child(setting_card(
                p06.timestamp_format,
                None,
                Some(synced_badge()),
                ts_pills.into_any_element(),
                palette,
            ))
            .child(setting_card(
                p06.sync_preferences,
                Some(p06.sync_preferences_hint.to_owned()),
                Some(local_badge()),
                sync_btn,
                palette,
            ))
            .child(setting_card(
                p06.notifications,
                Some("Alert on background thread completion".to_owned()),
                Some(local_badge()),
                notif_pills.into_any_element(),
                palette,
            ))
            .child(setting_card(
                p06.in_app_toasts,
                None,
                Some(local_badge()),
                in_app_btn,
                palette,
            ))
            .into_any_element()
    }

    fn render_settings_appearance(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let s = self.state.locale.strings();
        let theme = self.state.theme;
        let chat_width = self.state.synced_pref_str("chatWidth", "comfortable");
        let contrast = self.state.synced_pref_str("appearanceContrast", "standard");
        let word_wrap = self.state.synced_pref_bool("wordWrap", true);

        let local_badge = badge_pill(
            p06.local_only_badge,
            palette.bg_chip,
            palette.border_input,
            palette.fg_muted,
        );
        let synced_badge = || {
            badge_pill(
                p06.synced_badge,
                palette.info_bg,
                palette.info_border,
                palette.info_fg,
            )
        };

        let theme_ctrl = div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .id("settings-theme-dark")
                    .role(Role::Button)
                    .aria_label(s.theme_dark)
                    .px_2p5()
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if theme.is_dark() {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if theme.is_dark() {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if theme.is_dark() {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.set_theme(ThemeMode::Dark, cx);
                    }))
                    .child(icon(
                        ICON_MOON,
                        12.0,
                        if theme.is_dark() {
                            palette.primary_fg
                        } else {
                            palette.fg_muted
                        },
                    ))
                    .child(s.theme_dark),
            )
            .child(
                div()
                    .id("settings-theme-light")
                    .role(Role::Button)
                    .aria_label(s.theme_light)
                    .px_2p5()
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if !theme.is_dark() {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if !theme.is_dark() {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if !theme.is_dark() {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.set_theme(ThemeMode::Light, cx);
                    }))
                    .child(icon(
                        ICON_SUN,
                        12.0,
                        if !theme.is_dark() {
                            palette.primary_fg
                        } else {
                            palette.fg_muted
                        },
                    ))
                    .child(s.theme_light),
            )
            .into_any_element();

        let mut width_ctrl = div().flex().items_center().gap_1p5();
        for (val, label) in [
            ("comfortable", "Comfortable"),
            ("wide", "Wide"),
            ("full", "Full"),
        ] {
            let active = chat_width == val;
            let next_val = val.to_owned();
            width_ctrl = width_ctrl.child(
                div()
                    .id(format!("settings-width-{val}"))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2p5()
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if active {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if active {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if active {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.set_synced_preference("chatWidth", json!(next_val), cx);
                    }))
                    .child(label),
            );
        }

        let mut contrast_ctrl = div().flex().items_center().gap_1p5();
        for (val, label) in [("standard", "Standard"), ("high", "High")] {
            let active = contrast == val;
            let next_val = val.to_owned();
            contrast_ctrl = contrast_ctrl.child(
                div()
                    .id(format!("settings-contrast-{val}"))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2p5()
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if active {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if active {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if active {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.set_synced_preference("appearanceContrast", json!(next_val), cx);
                    }))
                    .child(label),
            );
        }

        let wrap_btn = div()
            .id("settings-word-wrap-toggle")
            .role(Role::Button)
            .aria_label(p06.word_wrap)
            .px_3()
            .py(px(5.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(rgb(if word_wrap {
                palette.success_border
            } else {
                palette.border_input
            }))
            .bg(rgb(if word_wrap {
                palette.success_bg
            } else {
                palette.bg_button_muted
            }))
            .text_size(px(11.5))
            .text_color(rgb(if word_wrap {
                palette.success_fg
            } else {
                palette.fg_secondary
            }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _ev, _w, cx| {
                this.set_synced_preference("wordWrap", json!(!word_wrap), cx);
            }))
            .child(if word_wrap { p06.enabled } else { p06.disabled })
            .into_any_element();

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(setting_card(
                p06.theme,
                Some("Stays local to this device".to_owned()),
                Some(local_badge),
                theme_ctrl,
                palette,
            ))
            .child(setting_card(
                p06.chat_width,
                Some("Shared across desktop and web sessions".to_owned()),
                Some(synced_badge()),
                width_ctrl.into_any_element(),
                palette,
            ))
            .child(setting_card(
                p06.contrast,
                None,
                Some(synced_badge()),
                contrast_ctrl.into_any_element(),
                palette,
            ))
            .child(setting_card(
                p06.word_wrap,
                None,
                Some(synced_badge()),
                wrap_btn,
                palette,
            ))
            .into_any_element()
    }

    fn render_settings_chat(&self, palette: ThemePalette, cx: &mut Context<Self>) -> AnyElement {
        let p06 = self.state.locale.p06();
        let send_shortcut = self.state.synced_pref_str("sendShortcut", "enter");
        let confirm_delete = self.state.synced_pref_bool("confirmThreadDelete", true);

        let synced_badge = || {
            badge_pill(
                p06.synced_badge,
                palette.info_bg,
                palette.info_border,
                palette.info_fg,
            )
        };

        let mut send_ctrl = div().flex().items_center().gap_1p5();
        for (val, label) in [("enter", "Enter"), ("mod-enter", "⌘/Ctrl+Enter")] {
            let active = send_shortcut == val;
            let next_val = val.to_owned();
            send_ctrl = send_ctrl.child(
                div()
                    .id(format!("settings-send-{val}"))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2p5()
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if active {
                        palette.primary
                    } else {
                        palette.border_input
                    }))
                    .bg(rgb(if active {
                        palette.primary
                    } else {
                        palette.bg_button_muted
                    }))
                    .text_size(px(11.5))
                    .text_color(rgb(if active {
                        palette.primary_fg
                    } else {
                        palette.fg_primary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.set_synced_preference("sendShortcut", json!(next_val), cx);
                    }))
                    .child(label),
            );
        }

        let confirm_btn = div()
            .id("settings-confirm-delete-toggle")
            .role(Role::Button)
            .aria_label(p06.confirm_delete)
            .px_3()
            .py(px(5.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(rgb(if confirm_delete {
                palette.success_border
            } else {
                palette.border_input
            }))
            .bg(rgb(if confirm_delete {
                palette.success_bg
            } else {
                palette.bg_button_muted
            }))
            .text_size(px(11.5))
            .text_color(rgb(if confirm_delete {
                palette.success_fg
            } else {
                palette.fg_secondary
            }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _ev, _w, cx| {
                this.set_synced_preference("confirmThreadDelete", json!(!confirm_delete), cx);
            }))
            .child(if confirm_delete {
                p06.enabled
            } else {
                p06.disabled
            })
            .into_any_element();

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(setting_card(
                p06.send_shortcut,
                None,
                Some(synced_badge()),
                send_ctrl.into_any_element(),
                palette,
            ))
            .child(setting_card(
                p06.confirm_delete,
                None,
                Some(synced_badge()),
                confirm_btn,
                palette,
            ))
            .into_any_element()
    }

    fn render_settings_keybindings(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let is_mac = cfg!(target_os = "macos");
        let mut container = div().flex().flex_col().gap_2();

        if let Some(conflict) = &self.state.rebind_conflict {
            container = container.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(palette.warning_border))
                    .bg(rgb(palette.warning_bg))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.warning_fg))
                    .child(conflict.clone()),
            );
        }

        for (idx, desc) in self.state.keymap.descriptors.iter().enumerate() {
            let command = desc.command.clone();
            let command_reset = desc.command.clone();
            let is_capturing = self.state.rebinding_command.as_deref() == Some(command.as_str());
            let is_custom = self.state.keymap.is_customized(&command);
            let display_key = self.state.keymap.display_shortcut(&command, is_mac);

            container = container.child(
                div()
                    .id(format!("keybinding-row-{idx}"))
                    .px_3p5()
                    .py_2p5()
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(rgb(if is_capturing {
                        palette.accent_ring
                    } else {
                        palette.border_card
                    }))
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
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg_primary))
                                    .child(desc.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(desc.command.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .px_2p5()
                                    .py(px(3.5))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(rgb(if is_capturing {
                                        palette.primary
                                    } else {
                                        palette.border_input
                                    }))
                                    .bg(rgb(palette.bg_chip))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if is_capturing {
                                        palette.info_fg
                                    } else {
                                        palette.fg_primary
                                    }))
                                    .child(if is_capturing {
                                        p06.press_shortcut.to_owned()
                                    } else {
                                        display_key
                                    }),
                            )
                            .child(
                                div()
                                    .id(format!("keybinding-rebind-{idx}"))
                                    .role(Role::Button)
                                    .aria_label(p06.rebind)
                                    .px_2p5()
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_button_muted))
                                    .text_size(px(11.0))
                                    .text_color(rgb(palette.fg_primary))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        this.state.rebinding_command = Some(command.clone());
                                        this.state.rebind_conflict = None;
                                        this.publish_dom_state();
                                        cx.notify();
                                    }))
                                    .child(p06.rebind),
                            )
                            .when(is_custom, |d| {
                                d.child(
                                    div()
                                        .id(format!("keybinding-reset-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(p06.reset)
                                        .px_2()
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg_muted))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.reset_keybinding_command(&command_reset, cx);
                                        }))
                                        .child(p06.reset),
                                )
                            }),
                    ),
            );
        }

        container.into_any_element()
    }

    fn render_settings_providers(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let providers = self.state.environment.providers.clone();

        let mut list = div().flex().flex_col().gap_2p5().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_secondary))
                        .child(format!("{} ({})", p06.providers, providers.len())),
                )
                .child(
                    div()
                        .id("providers-refresh-btn")
                        .role(Role::Button)
                        .aria_label(p06.refresh_providers)
                        .px_2p5()
                        .py(px(5.0))
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(rgb(palette.border_input))
                        .bg(rgb(palette.bg_button_muted))
                        .text_size(px(11.5))
                        .text_color(rgb(palette.fg_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _w, cx| {
                            this.refresh_providers(cx);
                        }))
                        .child(p06.refresh_providers),
                ),
        );

        if providers.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(palette.bg_card))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg_muted))
                    .child("No providers reported by this Sail host."),
            );
        } else {
            for (idx, prov) in providers.iter().enumerate() {
                let iid_in = prov.instance_id.clone();
                let iid_out = prov.instance_id.clone();
                let is_connected = prov.enabled;
                list = list.child(
                    div()
                        .id(format!("provider-row-{idx}"))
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
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg_primary))
                                                .child(prov.display_name.clone()),
                                        )
                                        .child(badge_pill(
                                            if is_connected {
                                                p06.connected
                                            } else {
                                                p06.disconnected
                                            },
                                            if is_connected {
                                                palette.success_bg
                                            } else {
                                                palette.bg_chip
                                            },
                                            if is_connected {
                                                palette.success_border
                                            } else {
                                                palette.border_input
                                            },
                                            if is_connected {
                                                palette.success_fg
                                            } else {
                                                palette.fg_muted
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg_muted))
                                        .child(format!(
                                            "{} · {} models",
                                            prov.instance_id,
                                            prov.models.len()
                                        )),
                                ),
                        )
                        .child(
                            div().flex().items_center().gap_2().child(
                                div()
                                    .id(format!("provider-auth-btn-{idx}"))
                                    .role(Role::Button)
                                    .aria_label(if is_connected {
                                        p06.sign_out
                                    } else {
                                        p06.sign_in
                                    })
                                    .px_2p5()
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_button_muted))
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg_primary))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        if is_connected {
                                            this.provider_auth_logout(iid_out.clone(), cx);
                                        } else {
                                            this.provider_auth_start(iid_in.clone(), cx);
                                        }
                                    }))
                                    .child(if is_connected {
                                        p06.sign_out
                                    } else {
                                        p06.sign_in
                                    }),
                            ),
                        ),
                );
            }
        }

        list.into_any_element()
    }

    fn render_settings_automations(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let tasks = self.state.scheduled_tasks.clone();

        let mut list = div().flex().flex_col().gap_2p5().child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg_secondary))
                .child(format!("{} ({})", p06.scheduled_tasks, tasks.len())),
        );

        if tasks.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(palette.bg_card))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg_muted))
                    .child(p06.no_automations),
            );
        } else {
            for (idx, task) in tasks.iter().enumerate() {
                let tid_toggle = task.id.clone();
                let tid_run = task.id.clone();
                let tid_del = task.id.clone();
                let enabled = task.enabled;

                list = list.child(
                    div()
                        .id(format!("scheduled-task-row-{idx}"))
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
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg_primary))
                                        .child(task.title.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg_muted))
                                        .child(format!(
                                            "{} · {}",
                                            task.schedule_label,
                                            task.prompt.chars().take(60).collect::<String>()
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id(format!("task-toggle-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(if enabled {
                                            p06.enabled
                                        } else {
                                            p06.disabled
                                        })
                                        .px_2p5()
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(rgb(if enabled {
                                            palette.success_border
                                        } else {
                                            palette.border_input
                                        }))
                                        .bg(rgb(if enabled {
                                            palette.success_bg
                                        } else {
                                            palette.bg_button_muted
                                        }))
                                        .text_size(px(11.0))
                                        .text_color(rgb(if enabled {
                                            palette.success_fg
                                        } else {
                                            palette.fg_muted
                                        }))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.set_scheduled_task_enabled(
                                                tid_toggle.clone(),
                                                !enabled,
                                                cx,
                                            );
                                        }))
                                        .child(if enabled { p06.enabled } else { p06.disabled }),
                                )
                                .child(
                                    div()
                                        .id(format!("task-run-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(p06.run_now)
                                        .px_2p5()
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(palette.primary))
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.primary_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.run_scheduled_task_now(tid_run.clone(), cx);
                                        }))
                                        .child(p06.run_now),
                                )
                                .child(
                                    div()
                                        .id(format!("task-delete-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(self.state.locale.strings().remove)
                                        .px_2()
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(rgb(palette.error_border))
                                        .bg(rgb(palette.error_bg))
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.error_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.delete_scheduled_task(tid_del.clone(), cx);
                                        }))
                                        .child(self.state.locale.strings().remove),
                                ),
                        ),
                );
            }
        }

        list.into_any_element()
    }

    fn render_settings_environments(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = self.state.locale;
        let p06 = locale.p06();
        let active_env_id = self.state.catalog.active_environment_id.clone();
        let entries = self.state.catalog.entries.clone();
        let cloud = self.state.catalog.cloud_account.clone();

        let mut root = div().flex().flex_col().gap_4();

        if let Some(err) = &self.state.route_verification_error {
            root = root.child(
                div()
                    .p_3()
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(rgb(palette.error_border))
                    .bg(rgb(palette.error_bg))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(ICON_ALERT_CIRCLE, 15.0, palette.error_fg))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(palette.error_fg))
                            .child(err.clone()),
                    ),
            );
        }

        // Direct & Paired Hosts section
        let mut hosts_box = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(icon(ICON_LAPTOP, 14.0, palette.fg_secondary))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg_secondary))
                                .child(format!("{} ({})", p06.direct_hosts, entries.len())),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg_muted))
                        .child("Local · LAN · Tailscale · SSH · Relay"),
                ),
        );

        for (idx, entry) in entries.iter().enumerate() {
            let is_active = active_env_id.as_deref() == Some(entry.environment_id.as_str());
            let env_id_switch = entry.environment_id.clone();
            let env_id_revoke = entry.environment_id.clone();
            let env_id_repair = entry.environment_id.clone();

            let mut route_badges = div().flex().flex_wrap().items_center().gap_1();
            for route in &entry.routes {
                let kind = route.kind();
                route_badges = route_badges.child(badge_pill(
                    route_kind_label(kind, locale),
                    if kind.is_direct() {
                        palette.bg_chip
                    } else {
                        palette.info_bg
                    },
                    if kind.is_direct() {
                        palette.border_input
                    } else {
                        palette.info_border
                    },
                    if kind.is_direct() {
                        palette.fg_secondary
                    } else {
                        palette.info_fg
                    },
                ));
            }

            let primary_url = entry
                .primary_route()
                .and_then(|r| r.http_base_url())
                .unwrap_or("ssh/relay")
                .to_owned();

            hosts_box = hosts_box.child(
                div()
                    .id(format!("env-row-{idx}"))
                    .p_3()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(if entry.revoked {
                        palette.error_border
                    } else if is_active {
                        palette.accent_ring
                    } else {
                        palette.border_card
                    }))
                    .bg(rgb(if is_active {
                        palette.bg_row_selected
                    } else {
                        palette.bg_card
                    }))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg_primary))
                                            .child(entry.label.clone()),
                                    )
                                    .when(is_active && !entry.revoked, |d| {
                                        d.child(icon(ICON_CHECK, 12.0, palette.success_fg))
                                    })
                                    .child(route_badges),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(rgb(if entry.revoked {
                                        palette.error_fg
                                    } else {
                                        palette.fg_muted
                                    }))
                                    .child(if entry.revoked {
                                        entry
                                            .revoked_reason
                                            .clone()
                                            .unwrap_or_else(|| p06.revoked_banner.to_owned())
                                    } else {
                                        format!("{} · {primary_url}", entry.environment_id)
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when(entry.revoked, |d| {
                                d.child(
                                    div()
                                        .id(format!("env-repair-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(p06.re_pair)
                                        .px_2p5()
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(rgb(palette.primary))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.primary_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.begin_repair_environment(&env_id_repair, cx);
                                        }))
                                        .child(p06.re_pair),
                                )
                            })
                            .when(!entry.revoked && !is_active, |d| {
                                d.child(
                                    div()
                                        .id(format!("env-switch-{idx}"))
                                        .role(Role::Button)
                                        .aria_label("Switch")
                                        .px_2p5()
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(rgb(palette.border_input))
                                        .bg(rgb(palette.bg_button_muted))
                                        .text_size(px(11.5))
                                        .text_color(rgb(palette.fg_primary))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.switch_to_environment(&env_id_switch, cx);
                                        }))
                                        .child(p06.open_machine),
                                )
                            })
                            .when(!entry.revoked, |d| {
                                d.child(
                                    div()
                                        .id(format!("env-revoke-{idx}"))
                                        .role(Role::Button)
                                        .aria_label(p06.revoke_session)
                                        .px_2p5()
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(rgb(palette.error_border))
                                        .bg(rgb(palette.error_bg))
                                        .text_size(px(11.5))
                                        .text_color(rgb(palette.error_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.revoke_environment_session(&env_id_revoke, cx);
                                        }))
                                        .child(p06.revoke_session),
                                )
                            }),
                    ),
            );
        }

        // T3 Connect Cloud Relay card
        let cloud_card = div()
            .p_3p5()
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(palette.border_card))
            .bg(rgb(palette.bg_card))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_SHIELD, 14.0, palette.info_fg))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg_primary))
                                    .child(format!("{} · {}", p06.t3_connect, p06.cloud_relay)),
                            ),
                    )
                    .child(if cloud.is_signed_in() {
                        div()
                            .id("cloud-sign-out-btn")
                            .role(Role::Button)
                            .aria_label(p06.sign_out_cloud)
                            .px_2p5()
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(rgb(palette.border_input))
                            .bg(rgb(palette.bg_button_muted))
                            .text_size(px(11.5))
                            .text_color(rgb(palette.fg_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _ev, _w, cx| {
                                this.sign_out_cloud_account(cx);
                            }))
                            .child(p06.sign_out_cloud)
                            .into_any_element()
                    } else {
                        badge_pill(
                            p06.disconnected,
                            palette.bg_chip,
                            palette.border_input,
                            palette.fg_muted,
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg_secondary))
                    .child(if let Some(acct) = &cloud.account_id {
                        format!(
                            "Signed in: {} ({acct})",
                            cloud
                                .email
                                .as_deref()
                                .or(cloud.display_name.as_deref())
                                .unwrap_or("T3 Connect")
                        )
                    } else {
                        "Not signed in to T3 Connect cloud relay.".to_owned()
                    }),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(palette.fg_muted))
                    .child(p06.direct_intact_hint),
            );

        root.child(hosts_box).child(cloud_card).into_any_element()
    }
}
