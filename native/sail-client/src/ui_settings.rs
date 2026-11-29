//! Settings modal (`AppRouteModal` + `SettingsSidebarNav` + `SettingsBreadcrumb` + `SettingsGroup`)
//! matching Electron Sail's exact 2-column layout, 5-group sidebar navigation, right-pane-only
//! 48px breadcrumb header, and divided `SettingsGroup` cards.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, Role, div, point, prelude::*, px, rgb, rgba,
};
use serde_json::json;

use crate::connection::RouteKind;
use crate::i18n::Locale;
use crate::icons::{
    ICON_ALERT_CIRCLE, ICON_ARCHIVE, ICON_BOT, ICON_CALENDAR_CLOCK, ICON_CHECK, ICON_FILE_DIFF,
    ICON_FLASK, ICON_FOLDER_TREE, ICON_GIT_BRANCH, ICON_GLOBE, ICON_INFO, ICON_KEYBOARD,
    ICON_MESSAGE_SQUARE, ICON_MESSAGES_SQUARE, ICON_MIC, ICON_MOON, ICON_PALETTE,
    ICON_PANELS_TOP_LEFT, ICON_ROTATE_CCW, ICON_SEARCH, ICON_SERVER, ICON_SETTINGS_2, ICON_SHIELD,
    ICON_SMARTPHONE, ICON_SNAPSHOT, ICON_SUN, ICON_WRENCH, ICON_X, icon,
};
use crate::notifications::NotificationMode;
use crate::state::SettingsSection;
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui::ChatApp;

/// Exact Electron `SETTINGS_SECTION_ICONS` mapping (`SettingsSidebarNav.tsx`).
fn section_icon(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::General => ICON_SETTINGS_2,
        SettingsSection::Appearance => ICON_PALETTE,
        SettingsSection::Chat => ICON_MESSAGE_SQUARE,
        SettingsSection::Diffs => ICON_FILE_DIFF,
        SettingsSection::Keybindings => ICON_KEYBOARD,
        SettingsSection::Voice => ICON_MIC,
        SettingsSection::SnapShots => ICON_SNAPSHOT,
        SettingsSection::Providers => ICON_BOT,
        SettingsSection::Threads => ICON_MESSAGES_SQUARE,
        SettingsSection::Browser => ICON_GLOBE,
        SettingsSection::Devices => ICON_SMARTPHONE,
        SettingsSection::Automations => ICON_CALENDAR_CLOCK,
        SettingsSection::Projects => ICON_PANELS_TOP_LEFT,
        SettingsSection::SourceControl => ICON_GIT_BRANCH,
        SettingsSection::Worktrees => ICON_FOLDER_TREE,
        SettingsSection::Environments => ICON_SERVER,
        SettingsSection::Access => ICON_SHIELD,
        SettingsSection::Maintenance => ICON_WRENCH,
        SettingsSection::Labs => ICON_FLASK,
        SettingsSection::About => ICON_INFO,
        SettingsSection::Archive => ICON_ARCHIVE,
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
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .child(label.to_owned())
        .into_any_element()
}

/// Exact Electron `SettingsGroup` container (`rounded-xl border border-border/60 bg-card/40`
/// with internal `border-t border-border/50` dividers between rows).
fn settings_group(
    heading: Option<&str>,
    rows: Vec<AnyElement>,
    palette: ThemePalette,
) -> AnyElement {
    let card_bg = if palette.is_dark {
        0x090909
    } else {
        palette.bg_card
    };
    let mut group_card = div()
        .rounded(px(12.0))
        .border_1()
        .border_color(rgb(palette.border_card))
        .bg(rgb(card_bg))
        .flex()
        .flex_col()
        .overflow_hidden();

    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            group_card = group_card.child(
                div()
                    .border_t_1()
                    .border_color(rgb(palette.border_subtle))
                    .child(row),
            );
        } else {
            group_card = group_card.child(row);
        }
    }

    if let Some(title) = heading {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .px_1()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg_muted))
                    .child(title.to_owned()),
            )
            .child(group_card)
            .into_any_element()
    } else {
        group_card.into_any_element()
    }
}

/// Single row inside an Electron `SettingsGroup` (`px-4 py-3 flex items-center justify-between gap-4`).
fn settings_row(
    title: impl Into<String>,
    subtitle: Option<String>,
    badge: Option<AnyElement>,
    control: AnyElement,
    palette: ThemePalette,
) -> AnyElement {
    div()
        .px_4()
        .py_3()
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
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg_primary))
                                .child(title.into()),
                        )
                        .when_some(badge, |d, b| d.child(b)),
                )
                .when_some(subtitle, |d, sub| {
                    d.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(palette.fg_muted))
                            .child(sub),
                    )
                }),
        )
        .child(control)
        .into_any_element()
}

fn info_placeholder_section(
    title: &str,
    description: &str,
    detail: &str,
    palette: ThemePalette,
) -> AnyElement {
    settings_group(
        Some(title),
        vec![settings_row(
            title,
            Some(description.to_owned()),
            None,
            div()
                .text_size(px(12.0))
                .text_color(rgb(palette.fg_muted))
                .child(detail.to_owned())
                .into_any_element(),
            palette,
        )],
        palette,
    )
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
        let is_searching = !search_query.trim().is_empty();

        // Exact Electron `DIALOG_BACKDROP_CLASS` (`bg-background/64` dark, `bg-background/60` light)
        let backdrop_bg = if palette.is_dark {
            rgba(0x000000a3)
        } else {
            rgba(0xfcfcfc99)
        };
        let kbd_bg = if palette.is_dark {
            rgba(0xffffff12)
        } else {
            rgba(0x18181b12)
        };

        // Left SettingsSidebarNav (w-60 = 240px, full modal height, bg-sidebar, border-e)
        let mut nav_groups_col = div().flex().flex_col().gap_4();

        for group in SettingsSection::NAV_GROUPS {
            let matching: Vec<SettingsSection> = group
                .sections
                .iter()
                .copied()
                .filter(|sec| {
                    if !is_searching {
                        return true;
                    }
                    sec.label(locale)
                        .to_ascii_lowercase()
                        .contains(&search_query)
                        || sec.slug().contains(&search_query)
                })
                .collect();
            if matching.is_empty() {
                continue;
            }

            let mut group_el = div().flex().flex_col().gap(px(2.0));
            if let Some(heading) = group.heading {
                group_el = group_el.child(
                    div()
                        .px_2()
                        .pb(px(3.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg_muted))
                        .child(heading),
                );
            }

            for sec in matching {
                let label = sec.label(locale);
                let is_active = sec == active_section;
                group_el = group_el.child(
                    div()
                        .id(format!("settings-nav-{}", sec.slug()))
                        .role(Role::Button)
                        .aria_label(label)
                        .w_full()
                        .h(px(32.0))
                        .px_2()
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .when(is_active, |d| d.bg(rgb(palette.bg_row_selected)))
                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.open_settings_section(sec, cx);
                        }))
                        .child(icon(
                            section_icon(sec),
                            16.0,
                            if is_active {
                                palette.fg_primary
                            } else {
                                palette.fg_sidebar_icon
                            },
                        ))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.5))
                                .font_weight(if is_active {
                                    FontWeight::MEDIUM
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
            nav_groups_col = nav_groups_col.child(group_el);
        }

        // Bottom `SidebarFooter` matching Electron's T3 Connect sign-in / avatar footer
        let cloud = &self.state.catalog.cloud_account;
        let sidebar_footer = div()
            .p_2()
            .border_t_1()
            .border_color(rgb(palette.border_sidebar))
            .child(
                div()
                    .id("settings-sidebar-cloud-btn")
                    .role(Role::Button)
                    .aria_label(p06.t3_connect)
                    .w_full()
                    .h(px(34.0))
                    .px_2()
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.open_settings_section(SettingsSection::Environments, cx);
                    }))
                    .child(icon(
                        ICON_SHIELD,
                        15.0,
                        if cloud.is_signed_in() {
                            palette.info_fg
                        } else {
                            palette.fg_sidebar_icon
                        },
                    ))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg_secondary))
                            .child(if cloud.is_signed_in() {
                                cloud
                                    .email
                                    .clone()
                                    .or_else(|| cloud.display_name.clone())
                                    .unwrap_or_else(|| p06.t3_connect.to_owned())
                            } else {
                                "Sign in to T3 Connect".to_owned()
                            }),
                    ),
            );

        let content = match active_section {
            SettingsSection::General => self.render_settings_general(palette, cx),
            SettingsSection::Appearance => self.render_settings_appearance(palette, cx),
            SettingsSection::Chat => self.render_settings_chat(palette, cx),
            SettingsSection::Diffs => info_placeholder_section(
                "Diffs & pull requests",
                "Diff layout and pull request review defaults sync with your host.",
                "Unified · Word wrap on",
                palette,
            ),
            SettingsSection::Keybindings => self.render_settings_keybindings(palette, cx),
            SettingsSection::Voice => info_placeholder_section(
                "Voice",
                "Push-to-talk dictation and microphone input preferences.",
                "System default",
                palette,
            ),
            SettingsSection::SnapShots => info_placeholder_section(
                "SnapShots",
                "Capture annotated workspace screenshots directly into a thread.",
                "Ready",
                palette,
            ),
            SettingsSection::Providers => self.render_settings_providers(palette, cx),
            SettingsSection::Threads => info_placeholder_section(
                "Threads",
                "Auto-settlement and sidebar thread grouping preferences.",
                "Managed by host",
                palette,
            ),
            SettingsSection::Browser => info_placeholder_section(
                "Browser",
                "Collaborative browser preview profiles and automation defaults.",
                "Default profile",
                palette,
            ),
            SettingsSection::Devices => info_placeholder_section(
                "Devices",
                "Mobile simulators and paired hardware devices.",
                "Managed by host",
                palette,
            ),
            SettingsSection::Automations => self.render_settings_automations(palette, cx),
            SettingsSection::Projects => self.render_settings_projects(palette, cx),
            SettingsSection::SourceControl => info_placeholder_section(
                "Source control & issues",
                "Git integration and connected issue trackers.",
                "Git · GitHub",
                palette,
            ),
            SettingsSection::Worktrees => self.render_settings_worktrees(palette, cx),
            SettingsSection::Environments => self.render_settings_environments(palette, cx),
            SettingsSection::Access => info_placeholder_section(
                "Sharing & access",
                "Guest share links and active pairing sessions for this host.",
                "Owner session",
                palette,
            ),
            SettingsSection::Maintenance => info_placeholder_section(
                "Maintenance",
                "Diagnostics, state caches, and local storage health.",
                "Healthy",
                palette,
            ),
            SettingsSection::Labs => info_placeholder_section(
                "Labs",
                "Experimental Sail features and GPUI native shell toggles.",
                "GPUI native active",
                palette,
            ),
            SettingsSection::About => info_placeholder_section(
                "About",
                "Sail native GPUI client connected to Orchestration v2.",
                env!("CARGO_PKG_VERSION"),
                palette,
            ),
            SettingsSection::Archive => info_placeholder_section(
                "Archive",
                "Settled and archived threads across connected projects.",
                &format!("{} settled", self.state.shell.settled_thread_count()),
                palette,
            ),
        };

        let settings_sidebar_bg = if palette.is_dark {
            0x111111
        } else {
            palette.bg_sidebar
        };

        // Exact Electron `AppRouteModal`: `lg:p-10` (40px) viewport inset
        div()
            .id("settings-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(backdrop_bg)
            .flex()
            .items_center()
            .justify_center()
            .p(px(40.0))
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.close_modal_and_restore_focus(window, cx);
            }))
            .child(
                // Exact Electron `AppRouteModal`: size-full max-w-[80rem] (1280px) max-h-[60rem] (960px)
                // rounded-2xl border bg-background, 2-column flex row (SettingsSidebarNav | Right Pane)
                div()
                    .id("settings-modal")
                    .size_full()
                    .max_w(px(1280.0))
                    .max_h(px(960.0))
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(palette.bg_canvas))
                    .shadow(vec![BoxShadow {
                        color: rgba(0x00000066).into(),
                        offset: point(px(0.0), px(16.0)),
                        blur_radius: px(40.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    .flex()
                    .overflow_hidden()
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        // Left Column: full-height `SettingsSidebarNav` (w-60 = 240px, bg-sidebar, border-e)
                        div()
                            .w(px(240.0))
                            .flex_shrink_0()
                            .h_full()
                            .border_r_1()
                            .border_color(rgb(palette.border_sidebar))
                            .bg(rgb(settings_sidebar_bg))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("settings-nav-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .p_2()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        // Top Search row: h-8 px-2 rounded-md gap-2 SearchIcon + "Search" + <Kbd>/</Kbd>
                                        div()
                                            .h(px(32.0))
                                            .px_2()
                                            .rounded(px(6.0))
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                            .child(icon(ICON_SEARCH, 16.0, palette.fg_sidebar_icon))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(13.5))
                                                    .text_color(rgb(if is_searching {
                                                        palette.fg_primary
                                                    } else {
                                                        palette.fg_muted
                                                    }))
                                                    .child(if is_searching {
                                                        self.state.settings_search_query.clone()
                                                    } else {
                                                        "Search".to_owned()
                                                    }),
                                            )
                                            .child(if is_searching {
                                                div()
                                                    .id("settings-search-clear")
                                                    .role(Role::Button)
                                                    .aria_label("Clear settings search")
                                                    .size(px(20.0))
                                                    .rounded(px(4.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                                    .on_click(cx.listener(|this, _ev, _w, cx| {
                                                        this.state.settings_search_query.clear();
                                                        this.publish_dom_state();
                                                        cx.notify();
                                                    }))
                                                    .child(icon(ICON_X, 12.0, palette.fg_muted))
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .h(px(20.0))
                                                    .min_w(px(20.0))
                                                    .px(px(5.0))
                                                    .rounded(px(4.0))
                                                    .bg(kbd_bg)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.fg_muted))
                                                    .child("/")
                                                    .into_any_element()
                                            }),
                                    )
                                    .child(nav_groups_col),
                            )
                            .child(sidebar_footer),
                    )
                    .child(
                        // Right Column: 48px right-pane-only header + scrollable SettingsPageContainer
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(rgb(palette.bg_canvas))
                            .flex()
                            .flex_col()
                            .child(
                                // Exact Electron right-pane `<header class="flex h-12 shrink-0 items-center gap-3 border-b ps-5 pe-2">`
                                div()
                                    .h(px(48.0))
                                    .flex_shrink_0()
                                    .pl_5()
                                    .pr_2()
                                    .border_b_1()
                                    .border_color(rgb(palette.border_subtle))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        // Exact `SettingsBreadcrumb`: Settings / <Current Section>
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_size(px(14.0))
                                            .child(
                                                div()
                                                    .text_color(rgb(palette.fg_muted))
                                                    .child(p06.settings),
                                            )
                                            .child(
                                                div().text_color(rgb(palette.fg_muted)).child("/"),
                                            )
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.fg_primary))
                                                    .child(active_section.label(locale)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .when(active_section == SettingsSection::General, |d| {
                                                d.child(
                                                    div()
                                                        .id("settings-restore-defaults")
                                                        .role(Role::Button)
                                                        .aria_label("Restore device defaults")
                                                        .h(px(28.0))
                                                        .px_2()
                                                        .rounded(px(6.0))
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .text_size(px(12.0))
                                                        .text_color(rgb(palette.fg_muted))
                                                        .cursor_pointer()
                                                        .hover(move |s| {
                                                            s.bg(rgb(palette.bg_row_hover))
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _ev, _w, cx| {
                                                                this.set_theme(ThemeMode::Dark, cx);
                                                                this.state.set_notification_mode(
                                                                    NotificationMode::Unfocused,
                                                                );
                                                                this.state
                                                                    .set_in_app_notifications(true);
                                                                this.state.status_toast = Some(
                                                                    "Restored device defaults"
                                                                        .to_owned(),
                                                                );
                                                                this.publish_dom_state();
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(icon(
                                                            ICON_ROTATE_CCW,
                                                            13.5,
                                                            palette.fg_muted,
                                                        ))
                                                        .child("Restore device defaults"),
                                                )
                                            })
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
                                                    .on_click(cx.listener(
                                                        |this, _ev, window, cx| {
                                                            this.close_modal_and_restore_focus(
                                                                window, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(icon(ICON_X, 15.0, palette.fg_muted)),
                                            ),
                                    ),
                            )
                            .child(
                                // Scrollable `SettingsPageContainer` (`max-w-3xl mx-auto px-6 py-6`)
                                div()
                                    .id("settings-content-scroll")
                                    .flex_1()
                                    .min_w_0()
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
                                            .child(content),
                                    ),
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

        // Language selector pills (all 7 locales)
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
                    .font_weight(if active {
                        FontWeight::MEDIUM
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

        // Timestamp format segmented pills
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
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
                palette.bg_canvas
            }))
            .text_size(px(12.0))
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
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
                palette.bg_canvas
            }))
            .text_size(px(12.0))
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
            .gap_5()
            .child(settings_group(
                Some("Region & display"),
                vec![
                    settings_row(
                        p06.language,
                        Some(format!(
                            "Active: {} ({})",
                            locale.native_name(),
                            locale.code()
                        )),
                        Some(synced_badge()),
                        lang_pills.into_any_element(),
                        palette,
                    ),
                    settings_row(
                        p06.timestamp_format,
                        None,
                        Some(synced_badge()),
                        ts_pills.into_any_element(),
                        palette,
                    ),
                ],
                palette,
            ))
            .child(settings_group(
                Some("Sync & notifications"),
                vec![
                    settings_row(
                        p06.sync_preferences,
                        Some(p06.sync_preferences_hint.to_owned()),
                        Some(local_badge()),
                        sync_btn,
                        palette,
                    ),
                    settings_row(
                        p06.notifications,
                        Some("Alert on background thread completion".to_owned()),
                        Some(local_badge()),
                        notif_pills.into_any_element(),
                        palette,
                    ),
                    settings_row(
                        p06.in_app_toasts,
                        None,
                        Some(local_badge()),
                        in_app_btn,
                        palette,
                    ),
                ],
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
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
                palette.bg_canvas
            }))
            .text_size(px(12.0))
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

        settings_group(
            Some("Theme & layout"),
            vec![
                settings_row(
                    p06.theme,
                    Some("Stays local to this device".to_owned()),
                    Some(local_badge),
                    theme_ctrl,
                    palette,
                ),
                settings_row(
                    p06.chat_width,
                    Some("Shared across desktop and web sessions".to_owned()),
                    Some(synced_badge()),
                    width_ctrl.into_any_element(),
                    palette,
                ),
                settings_row(
                    p06.contrast,
                    None,
                    Some(synced_badge()),
                    contrast_ctrl.into_any_element(),
                    palette,
                ),
                settings_row(p06.word_wrap, None, Some(synced_badge()), wrap_btn, palette),
            ],
            palette,
        )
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
                        palette.bg_canvas
                    }))
                    .text_size(px(12.0))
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
                palette.bg_canvas
            }))
            .text_size(px(12.0))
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

        settings_group(
            Some("Composer & threads"),
            vec![
                settings_row(
                    p06.send_shortcut,
                    None,
                    Some(synced_badge()),
                    send_ctrl.into_any_element(),
                    palette,
                ),
                settings_row(
                    p06.confirm_delete,
                    None,
                    Some(synced_badge()),
                    confirm_btn,
                    palette,
                ),
            ],
            palette,
        )
    }

    fn render_settings_keybindings(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let is_mac = cfg!(target_os = "macos");
        let mut root = div().flex().flex_col().gap_4();

        if let Some(conflict) = &self.state.rebind_conflict {
            root = root.child(
                div()
                    .px_3p5()
                    .py_2p5()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(palette.warning_border))
                    .bg(rgb(palette.warning_bg))
                    .text_size(px(12.5))
                    .text_color(rgb(palette.warning_fg))
                    .child(conflict.clone()),
            );
        }

        let mut rows = Vec::new();
        for (idx, desc) in self.state.keymap.descriptors.iter().enumerate() {
            let command = desc.command.clone();
            let command_reset = desc.command.clone();
            let is_capturing = self.state.rebinding_command.as_deref() == Some(command.as_str());
            let is_custom = self.state.keymap.is_customized(&command);
            let display_key = self.state.keymap.display_shortcut(&command, is_mac);

            let control = div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .h(px(26.0))
                        .px_2p5()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(rgb(if is_capturing {
                            palette.primary
                        } else {
                            palette.border_input
                        }))
                        .bg(rgb(palette.bg_chip))
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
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
                        .h(px(26.0))
                        .px_2p5()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(rgb(palette.border_input))
                        .bg(rgb(palette.bg_canvas))
                        .flex()
                        .items_center()
                        .text_size(px(11.5))
                        .text_color(rgb(palette.fg_primary))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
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
                            .h(px(26.0))
                            .px_2()
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .text_size(px(11.5))
                            .text_color(rgb(palette.fg_muted))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                            .on_click(cx.listener(move |this, _ev, _w, cx| {
                                this.reset_keybinding_command(&command_reset, cx);
                            }))
                            .child(p06.reset),
                    )
                })
                .into_any_element();

            rows.push(
                div()
                    .id(format!("keybinding-row-{idx}"))
                    .child(settings_row(
                        desc.label.clone(),
                        Some(desc.command.clone()),
                        None,
                        control,
                        palette,
                    ))
                    .into_any_element(),
            );
        }

        root.child(settings_group(Some("Keyboard shortcuts"), rows, palette))
            .into_any_element()
    }

    fn render_settings_providers(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let providers = self.state.environment.providers.clone();

        let header = div()
            .px_1()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg_muted))
                    .child(format!("{} ({})", p06.providers, providers.len())),
            )
            .child(
                div()
                    .id("providers-refresh-btn")
                    .role(Role::Button)
                    .aria_label(p06.refresh_providers)
                    .h(px(28.0))
                    .px_2p5()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_canvas))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg_primary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.refresh_providers(cx);
                    }))
                    .child(p06.refresh_providers),
            );

        let rows = if providers.is_empty() {
            vec![
                div()
                    .px_4()
                    .py_5()
                    .text_size(px(13.0))
                    .text_color(rgb(palette.fg_muted))
                    .child("No providers reported by this Sail host.")
                    .into_any_element(),
            ]
        } else {
            providers
                .iter()
                .enumerate()
                .map(|(idx, prov)| {
                    let iid_in = prov.instance_id.clone();
                    let iid_out = prov.instance_id.clone();
                    let is_connected = prov.enabled;
                    let badge = badge_pill(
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
                    );
                    let action_btn = div()
                        .id(format!("provider-auth-btn-{idx}"))
                        .role(Role::Button)
                        .aria_label(if is_connected {
                            p06.sign_out
                        } else {
                            p06.sign_in
                        })
                        .h(px(28.0))
                        .px_2p5()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(rgb(palette.border_input))
                        .bg(rgb(palette.bg_canvas))
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
                        .text_color(rgb(palette.fg_primary))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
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
                        })
                        .into_any_element();

                    div()
                        .id(format!("provider-row-{idx}"))
                        .child(settings_row(
                            prov.display_name.clone(),
                            Some(format!(
                                "{} · {} models",
                                prov.instance_id,
                                prov.models.len()
                            )),
                            Some(badge),
                            action_btn,
                            palette,
                        ))
                        .into_any_element()
                })
                .collect()
        };

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(header)
            .child(settings_group(None, rows, palette))
            .into_any_element()
    }

    fn render_settings_automations(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let tasks = self.state.scheduled_tasks.clone();

        let rows = if tasks.is_empty() {
            vec![
                div()
                    .px_4()
                    .py_5()
                    .text_size(px(13.0))
                    .text_color(rgb(palette.fg_muted))
                    .child(p06.no_automations)
                    .into_any_element(),
            ]
        } else {
            tasks
                .iter()
                .enumerate()
                .map(|(idx, task)| {
                    let tid_toggle = task.id.clone();
                    let tid_run = task.id.clone();
                    let tid_del = task.id.clone();
                    let enabled = task.enabled;

                    let controls = div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id(format!("task-toggle-{idx}"))
                                .role(Role::Button)
                                .aria_label(if enabled { p06.enabled } else { p06.disabled })
                                .h(px(26.0))
                                .px_2p5()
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
                                    palette.bg_canvas
                                }))
                                .flex()
                                .items_center()
                                .text_size(px(11.5))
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
                                .h(px(26.0))
                                .px_2p5()
                                .rounded(px(6.0))
                                .bg(rgb(palette.primary))
                                .flex()
                                .items_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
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
                                .h(px(26.0))
                                .px_2()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(rgb(palette.error_border))
                                .bg(rgb(palette.error_bg))
                                .flex()
                                .items_center()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.error_fg))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _ev, _w, cx| {
                                    this.delete_scheduled_task(tid_del.clone(), cx);
                                }))
                                .child(self.state.locale.strings().remove),
                        )
                        .into_any_element();

                    div()
                        .id(format!("scheduled-task-row-{idx}"))
                        .child(settings_row(
                            task.title.clone(),
                            Some(format!(
                                "{} · {}",
                                task.schedule_label,
                                task.prompt.chars().take(60).collect::<String>()
                            )),
                            None,
                            controls,
                            palette,
                        ))
                        .into_any_element()
                })
                .collect()
        };

        settings_group(
            Some(&format!("{} ({})", p06.scheduled_tasks, tasks.len())),
            rows,
            palette,
        )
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

        let mut root = div().flex().flex_col().gap_5();

        if let Some(err) = &self.state.route_verification_error {
            root = root.child(
                div()
                    .px_3p5()
                    .py_2p5()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(palette.error_border))
                    .bg(rgb(palette.error_bg))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(ICON_ALERT_CIRCLE, 15.0, palette.error_fg))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(palette.error_fg))
                            .child(err.clone()),
                    ),
            );
        }

        let host_rows: Vec<AnyElement> = entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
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

                div()
                    .id(format!("env-row-{idx}"))
                    .px_4()
                    .py_3()
                    .when(is_active, |d| d.bg(rgb(palette.bg_row_selected)))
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
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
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
                                    .text_size(px(12.0))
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
                                        .h(px(28.0))
                                        .px_2p5()
                                        .rounded(px(7.0))
                                        .bg(rgb(palette.primary))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.0))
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
                                        .h(px(28.0))
                                        .px_2p5()
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(rgb(palette.border_input))
                                        .bg(rgb(palette.bg_canvas))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.0))
                                        .text_color(rgb(palette.fg_primary))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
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
                                        .h(px(28.0))
                                        .px_2p5()
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(rgb(palette.error_border))
                                        .bg(rgb(palette.error_bg))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.0))
                                        .text_color(rgb(palette.error_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.revoke_environment_session(&env_id_revoke, cx);
                                        }))
                                        .child(p06.revoke_session),
                                )
                            }),
                    )
                    .into_any_element()
            })
            .collect();

        let cloud_row = settings_row(
            format!("{} · {}", p06.t3_connect, p06.cloud_relay),
            Some(if let Some(acct) = &cloud.account_id {
                format!(
                    "Signed in: {} ({acct}) · {}",
                    cloud
                        .email
                        .as_deref()
                        .or(cloud.display_name.as_deref())
                        .unwrap_or("T3 Connect"),
                    p06.direct_intact_hint
                )
            } else {
                format!(
                    "Not signed in to T3 Connect cloud relay. {}",
                    p06.direct_intact_hint
                )
            }),
            None,
            if cloud.is_signed_in() {
                div()
                    .id("cloud-sign-out-btn")
                    .role(Role::Button)
                    .aria_label(p06.sign_out_cloud)
                    .h(px(28.0))
                    .px_2p5()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_canvas))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg_primary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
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
            },
            palette,
        );

        root.child(settings_group(
            Some(&format!(
                "{} ({}) · Local · LAN · Tailscale · SSH · Relay",
                p06.direct_hosts,
                entries.len()
            )),
            host_rows,
            palette,
        ))
        .child(settings_group(
            Some(p06.t3_connect),
            vec![cloud_row],
            palette,
        ))
        .into_any_element()
    }
}
