//! Settings modal (`AppRouteModal` + `SettingsSidebarNav` + `SettingsBreadcrumb` + `SettingsSection`
//! + `SettingsGroup` + `EnvironmentsMap`) matching Electron Sail 1:1 in layout, controls, and copy.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, Role, div, point, prelude::*, px, rgb, rgba,
};
use serde_json::json;

use crate::connection::RouteKind;
use crate::i18n::Locale;
use crate::icons::{
    ICON_ALERT_CIRCLE, ICON_ARCHIVE, ICON_BOT, ICON_CALENDAR_CLOCK, ICON_CHECK, ICON_CHEVRON_DOWN,
    ICON_CIRCLE_HELP, ICON_FILE_DIFF, ICON_FLASK, ICON_FOLDER_TREE, ICON_GIT_BRANCH, ICON_GLOBE,
    ICON_INFO, ICON_KEYBOARD, ICON_LAPTOP, ICON_MAXIMIZE, ICON_MESSAGE_SQUARE,
    ICON_MESSAGES_SQUARE, ICON_MIC, ICON_MINUS, ICON_MOON, ICON_PALETTE, ICON_PANELS_TOP_LEFT,
    ICON_PLUS, ICON_SEARCH, ICON_SERVER, ICON_SETTINGS_2, ICON_SHIELD, ICON_SMARTPHONE,
    ICON_SNAPSHOT, ICON_SUN, ICON_WRENCH, ICON_X, icon,
};
use crate::notifications::NotificationMode;
use crate::state::{ConnectionsViewMode, SettingsSection};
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
        RouteKind::Public => "Public",
        RouteKind::Ssh => p.route_ssh,
        RouteKind::Relay => "T3 Connect",
    }
}

fn route_pill_label(kind: RouteKind) -> &'static str {
    match kind {
        RouteKind::Loopback => "This device",
        RouteKind::Lan => "LAN",
        RouteKind::Tailnet => "Tailscale",
        RouteKind::Vpn => "VPN",
        RouteKind::Public => "Public",
        RouteKind::Ssh => "SSH",
        RouteKind::Relay => "T3 Connect",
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

/// Exact Electron `SettingsSection` (`space-y-2.5` with `text-base font-semibold text-foreground`
/// header row + `SettingsGroup` rounded-xl card with internal `border-t` row dividers).
pub(crate) fn settings_section(
    title: &str,
    title_action: Option<AnyElement>,
    header_action: Option<AnyElement>,
    rows: Vec<AnyElement>,
    palette: ThemePalette,
) -> AnyElement {
    let card_bg = if palette.is_dark {
        0x070707
    } else {
        palette.bg_card
    };
    let mut group_card = div()
        .rounded(px(12.0))
        .border_1()
        .border_color(rgb(palette.border_subtle))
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

    let header = div()
        .px_4()
        .min_h(px(28.0))
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_primary))
                        .child(title.to_owned()),
                )
                .when_some(title_action, |d, act| d.child(act)),
        )
        .when_some(header_action, |d, act| {
            d.child(div().flex().items_center().justify_end().child(act))
        });

    div()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(header)
        .child(group_card)
        .into_any_element()
}

/// Single row inside an Electron `SettingsGroup` (`px-4 py-3.5 flex items-center justify-between gap-4`).
pub(crate) fn settings_row(
    title: impl Into<String>,
    description: Option<&str>,
    badge: Option<AnyElement>,
    control: AnyElement,
    palette: ThemePalette,
) -> AnyElement {
    div()
        .px_4()
        .py_3p5()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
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
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg_primary))
                                .child(title.into()),
                        )
                        .when_some(badge, |d, b| d.child(b)),
                )
                .when_some(description, |d, sub| {
                    d.child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .text_color(rgb(palette.fg_muted))
                            .child(sub.to_owned()),
                    )
                }),
        )
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

/// Exact Electron `<Switch>` pill (`w-[30px] h-[18px] rounded-full p-[2px]`).
pub(crate) fn settings_switch(
    id: impl Into<gpui::ElementId>,
    aria_label: &'static str,
    checked: bool,
    palette: ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let track_bg = if checked {
        palette.primary
    } else if palette.is_dark {
        0x222222
    } else {
        0xd4d4d8
    };
    let thumb_bg = if checked {
        palette.primary_fg
    } else if palette.is_dark {
        0xa1a1aa
    } else {
        0xffffff
    };

    div()
        .id(id)
        .role(Role::Button)
        .aria_label(aria_label)
        .w(px(30.0))
        .h(px(18.0))
        .p(px(2.0))
        .rounded_full()
        .bg(rgb(track_bg))
        .flex()
        .items_center()
        .when(checked, |d| d.justify_end())
        .when(!checked, |d| d.justify_start())
        .cursor_pointer()
        .on_click(on_click)
        .child(div().size(px(14.0)).rounded_full().bg(rgb(thumb_bg)))
        .into_any_element()
}

/// Exact Electron `<SelectTrigger size="sm">` (`h-8 rounded-lg border border-input bg-input/32`).
pub(crate) fn settings_select(
    id: impl Into<gpui::ElementId>,
    aria_label: &'static str,
    width_px: f32,
    value_label: impl Into<String>,
    palette: ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let input_bg = if palette.is_dark {
        0x101010
    } else {
        palette.bg_canvas
    };
    let input_border = if palette.is_dark {
        0x373737
    } else {
        palette.border_input
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(aria_label)
        .w(px(width_px))
        .h(px(28.0))
        .px_2p5()
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(input_border))
        .bg(rgb(input_bg))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
        .on_click(on_click)
        .child(
            div()
                .truncate()
                .text_size(px(13.0))
                .text_color(rgb(palette.fg_primary))
                .child(value_label.into()),
        )
        .child(icon(ICON_CHEVRON_DOWN, 14.0, palette.fg_muted))
        .into_any_element()
}

/// Exact Electron `<Input>` display field used in Settings rows (`h-8 rounded-lg border border-input`).
pub(crate) fn settings_input_box(
    id: impl Into<gpui::ElementId>,
    aria_label: &'static str,
    width_px: f32,
    text: impl Into<String>,
    is_placeholder: bool,
    palette: ThemePalette,
) -> AnyElement {
    let input_bg = if palette.is_dark {
        0x101010
    } else {
        palette.bg_canvas
    };
    let input_border = if palette.is_dark {
        0x373737
    } else {
        palette.border_input
    };
    div()
        .id(id)
        .aria_label(aria_label)
        .w(px(width_px))
        .h(px(28.0))
        .px_2p5()
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(input_border))
        .bg(rgb(input_bg))
        .flex()
        .items_center()
        .child(
            div()
                .truncate()
                .text_size(px(13.0))
                .text_color(rgb(if is_placeholder {
                    palette.fg_muted
                } else {
                    palette.fg_primary
                }))
                .child(text.into()),
        )
        .into_any_element()
}

fn info_placeholder_section(
    title: &str,
    description: &str,
    detail: &str,
    palette: ThemePalette,
) -> AnyElement {
    settings_section(
        title,
        None,
        None,
        vec![settings_row(
            title,
            Some(description),
            None,
            div()
                .text_size(px(12.5))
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

        // Dark dimmed backdrop matching Electron's `.dialog-backdrop` (`rgba(0,0,0,0.64) + blur(4px)`)
        let backdrop_bg = if palette.is_dark {
            rgba(0x000000d9)
        } else {
            rgba(0xfcfcfcd4)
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
                        .when(is_active, |d| {
                            d.bg(rgb(if palette.is_dark {
                                0x181818
                            } else {
                                palette.bg_row_selected
                            }))
                        })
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

        // Exact Electron `T3ConnectSidebarSignIn`: only rendered when cloud config / account is active
        let cloud = &self.state.catalog.cloud_account;
        let sidebar_footer = cloud.is_signed_in().then(|| {
            div()
                .flex_shrink_0()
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
                        .child(icon(ICON_SHIELD, 15.0, palette.info_fg))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg_secondary))
                                .child(
                                    cloud
                                        .email
                                        .clone()
                                        .or_else(|| cloud.display_name.clone())
                                        .unwrap_or_else(|| p06.t3_connect.to_owned()),
                                ),
                        ),
                )
        });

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
                // Exact Electron `AppRouteModal`: size-full max-w-[80rem] max-h-[60rem]
                // rounded-2xl border bg-background, 2-column flex row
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
                        color: rgba(0x0000007a).into(),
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
                            .overflow_hidden()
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
                            .when_some(sidebar_footer, |d, f| d.child(f)),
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
                                            .max_w(px(878.0))
                                            .mx_auto()
                                            .px(px(30.0))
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

    /// Exact Electron `GeneralSettingsPanel` (`Notifications`, `Sidebar`, `Confirmations`, `Display`).
    fn render_settings_general(&self, palette: ThemePalette, cx: &mut Context<Self>) -> AnyElement {
        let locale = self.state.locale;
        let notif_mode = self.state.persisted.notification_mode;
        let in_app_notif = self.state.persisted.in_app_notifications_enabled;
        let sync_enabled = self.state.persisted.sync_client_preferences;

        let project_grouping = self
            .state
            .synced_pref_str("sidebarProjectGroupingMode", "repository")
            != "separate";
        let project_order = self
            .state
            .synced_pref_str("sidebarProjectSortOrder", "updated_at");
        let working_shelf = self
            .state
            .synced_pref_bool("sidebarWorkingShelfEnabled", true);

        let confirm_unpin = self.state.synced_pref_bool("confirmThreadUnpin", false);
        let confirm_archive = self.state.synced_pref_bool("confirmThreadArchive", false);
        let confirm_delete = self.state.synced_pref_bool("confirmThreadDelete", true);
        let confirm_terminal = self.state.synced_pref_bool("confirmTerminalClose", false);

        let ts_fmt = self.state.synced_pref_str("timestampFormat", "locale");
        let lang_pref = self.state.synced_pref_str("language", "system");

        let notif_label = match notif_mode {
            NotificationMode::Off => "Off",
            NotificationMode::Unfocused => "Notifications and sound",
            NotificationMode::Always => "Notifications",
        };
        let next_notif_mode = match notif_mode {
            NotificationMode::Off => NotificationMode::Unfocused,
            NotificationMode::Unfocused => NotificationMode::Always,
            NotificationMode::Always => NotificationMode::Off,
        };

        let project_order_label = match project_order.as_str() {
            "created_at" => "Created at",
            "manual" => "Manual",
            _ => "Last user message",
        };
        let next_project_order = match project_order.as_str() {
            "updated_at" => "created_at",
            "created_at" => "manual",
            _ => "updated_at",
        };

        let lang_label = if lang_pref == "system" && locale == Locale::En {
            "System default".to_owned()
        } else {
            locale.native_name().to_owned()
        };
        let next_locale = {
            let idx = Locale::ALL.iter().position(|l| *l == locale).unwrap_or(0);
            Locale::ALL[(idx + 1) % Locale::ALL.len()]
        };

        let ts_label = match ts_fmt.as_str() {
            "12-hour" => "12-hour",
            "24-hour" => "24-hour",
            _ => "System default",
        };
        let next_ts = match ts_fmt.as_str() {
            "locale" => "12-hour",
            "12-hour" => "24-hour",
            _ => "locale",
        };

        div()
            .flex()
            .flex_col()
            .gap_6()
            // 1. Notifications
            .child(settings_section(
                "Notifications",
                None,
                None,
                vec![
                    settings_row(
                        "Thread notifications",
                        Some("System alerts when a thread finishes, fails, or needs input or approval. Applies to this device while T3 Code is open."),
                        None,
                        settings_select(
                            "settings-notif-select",
                            "Thread notifications",
                            224.0,
                            notif_label,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.state.set_notification_mode(next_notif_mode);
                                this.publish_dom_state();
                                cx.notify();
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "In-app notifications",
                        Some("Show a toast when another thread finishes, fails, or needs input or approval while this app has focus."),
                        None,
                        settings_switch(
                            "settings-in-app-notif-toggle",
                            "In-app notifications",
                            in_app_notif,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.state.set_in_app_notifications(!in_app_notif);
                                this.publish_dom_state();
                                cx.notify();
                            }),
                        ),
                        palette,
                    ),
                ],
                palette,
            ))
            // 2. Sidebar
            .child(settings_section(
                "Sidebar",
                None,
                None,
                vec![
                    settings_row(
                        "Project grouping",
                        Some("Combine matching repositories across environments."),
                        None,
                        settings_switch(
                            "settings-project-grouping-toggle",
                            "Project grouping",
                            project_grouping,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                let next = if project_grouping {
                                    "separate"
                                } else {
                                    "repository"
                                };
                                this.set_synced_preference(
                                    "sidebarProjectGroupingMode",
                                    json!(next),
                                    cx,
                                );
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "Project order",
                        Some("Order of projects in the sidebar project picker and command palette."),
                        None,
                        settings_select(
                            "settings-project-order-select",
                            "Project order",
                            176.0,
                            project_order_label,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference(
                                    "sidebarProjectSortOrder",
                                    json!(next_project_order),
                                    cx,
                                );
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "Working section",
                        Some("Fold working and monitoring threads into a Working section. They return to the top of the inbox when they need you. The boring sidebar in Labs has no Working section."),
                        None,
                        settings_switch(
                            "settings-working-shelf-toggle",
                            "Working section",
                            working_shelf,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference(
                                    "sidebarWorkingShelfEnabled",
                                    json!(!working_shelf),
                                    cx,
                                );
                            }),
                        ),
                        palette,
                    ),
                ],
                palette,
            ))
            // 3. Confirmations
            .child(settings_section(
                "Confirmations",
                None,
                None,
                vec![
                    settings_row(
                        "Unpin confirmation",
                        Some("Ask before unpinning a thread from the pinned section."),
                        None,
                        settings_switch(
                            "settings-confirm-unpin-toggle",
                            "Confirm thread unpinning",
                            confirm_unpin,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference(
                                    "confirmThreadUnpin",
                                    json!(!confirm_unpin),
                                    cx,
                                );
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "Archive confirmation",
                        Some("Require a second click on the inline archive action before a thread is archived."),
                        None,
                        settings_switch(
                            "settings-confirm-archive-toggle",
                            "Confirm thread archiving",
                            confirm_archive,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference(
                                    "confirmThreadArchive",
                                    json!(!confirm_archive),
                                    cx,
                                );
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "Delete confirmation",
                        Some("Ask before deleting a thread and its chat history."),
                        None,
                        settings_switch(
                            "settings-confirm-delete-toggle",
                            "Confirm thread deletion",
                            confirm_delete,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference(
                                    "confirmThreadDelete",
                                    json!(!confirm_delete),
                                    cx,
                                );
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "Terminal close confirmation",
                        Some("Ask before closing terminals and stopping their running processes."),
                        None,
                        settings_switch(
                            "settings-confirm-terminal-toggle",
                            "Confirm terminal closing",
                            confirm_terminal,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference(
                                    "confirmTerminalClose",
                                    json!(!confirm_terminal),
                                    cx,
                                );
                            }),
                        ),
                        palette,
                    ),
                ],
                palette,
            ))
            // 4. Display
            .child(settings_section(
                "Display",
                None,
                None,
                vec![
                    settings_row(
                        "Use the same preferences on every device",
                        None,
                        None,
                        settings_switch(
                            "settings-sync-prefs-toggle",
                            "Use the same preferences on every device",
                            sync_enabled,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.state.set_sync_client_preferences(!sync_enabled);
                                this.publish_dom_state();
                                cx.notify();
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "Language",
                        Some("System default follows your browser or OS language."),
                        None,
                        settings_select(
                            "settings-language-select",
                            "Language",
                            160.0,
                            lang_label,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_locale(next_locale, cx);
                            }),
                        ),
                        palette,
                    ),
                    settings_row(
                        "Time format",
                        Some("System default follows your browser or OS clock preference."),
                        None,
                        settings_select(
                            "settings-time-format-select",
                            "Timestamp format",
                            160.0,
                            ts_label,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference("timestampFormat", json!(next_ts), cx);
                            }),
                        ),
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

        settings_section(
            "Appearance",
            None,
            None,
            vec![
                settings_row(
                    p06.theme,
                    Some("Applies to this device."),
                    None,
                    theme_ctrl,
                    palette,
                ),
                settings_row(
                    p06.chat_width,
                    Some("Shared across desktop and web sessions."),
                    None,
                    width_ctrl.into_any_element(),
                    palette,
                ),
                settings_row(
                    p06.contrast,
                    None,
                    None,
                    contrast_ctrl.into_any_element(),
                    palette,
                ),
                settings_row(
                    p06.word_wrap,
                    None,
                    None,
                    settings_switch(
                        "settings-word-wrap-toggle",
                        p06.word_wrap,
                        word_wrap,
                        palette,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.set_synced_preference("wordWrap", json!(!word_wrap), cx);
                        }),
                    ),
                    palette,
                ),
            ],
            palette,
        )
    }

    fn render_settings_chat(&self, palette: ThemePalette, cx: &mut Context<Self>) -> AnyElement {
        let p06 = self.state.locale.p06();
        let send_shortcut = self.state.synced_pref_str("sendShortcut", "enter");
        let confirm_delete = self.state.synced_pref_bool("confirmThreadDelete", true);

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

        settings_section(
            "Chat",
            None,
            None,
            vec![
                settings_row(
                    p06.send_shortcut,
                    None,
                    None,
                    send_ctrl.into_any_element(),
                    palette,
                ),
                settings_row(
                    p06.confirm_delete,
                    None,
                    None,
                    settings_switch(
                        "settings-chat-confirm-delete-toggle",
                        p06.confirm_delete,
                        confirm_delete,
                        palette,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.set_synced_preference(
                                "confirmThreadDelete",
                                json!(!confirm_delete),
                                cx,
                            );
                        }),
                    ),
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
                        Some(desc.command.as_str()),
                        None,
                        control,
                        palette,
                    ))
                    .into_any_element(),
            );
        }

        root.child(settings_section(
            "Keyboard shortcuts",
            None,
            None,
            rows,
            palette,
        ))
        .into_any_element()
    }

    fn render_settings_providers(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let providers = self.state.environment.providers.clone();

        let refresh_btn = div()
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
            .child(p06.refresh_providers)
            .into_any_element();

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

                    let subtitle = format!("{} · {} models", prov.instance_id, prov.models.len());
                    div()
                        .id(format!("provider-row-{idx}"))
                        .child(settings_row(
                            prov.display_name.clone(),
                            Some(subtitle.as_str()),
                            Some(badge),
                            action_btn,
                            palette,
                        ))
                        .into_any_element()
                })
                .collect()
        };

        settings_section(p06.providers, None, Some(refresh_btn), rows, palette)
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

                    let subtitle = format!(
                        "{} · {}",
                        task.schedule_label,
                        task.prompt.chars().take(60).collect::<String>()
                    );
                    div()
                        .id(format!("scheduled-task-row-{idx}"))
                        .child(settings_row(
                            task.title.clone(),
                            Some(subtitle.as_str()),
                            None,
                            controls,
                            palette,
                        ))
                        .into_any_element()
                })
                .collect()
        };

        settings_section(p06.scheduled_tasks, None, None, rows, palette)
    }

    /// Exact Electron `ConnectionsSettings` (`Environments` + `Map | List` ToggleGroup +
    /// `+ Add environment` + `EnvironmentsMap` topology diagram or `SavedBackendListRow` list).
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
        let view_mode = self.state.connections_view_mode;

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

        // Exact Electron `ToggleGroup`: Map | List
        let toggle_bg = if palette.is_dark { 0x141414 } else { 0xf4f4f5 };
        let toggle_active_bg = if palette.is_dark { 0x262626 } else { 0xffffff };
        let view_toggle = div()
            .p(px(2.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(palette.border_subtle))
            .bg(rgb(toggle_bg))
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(
                div()
                    .id("env-view-map")
                    .role(Role::Button)
                    .aria_label("Map")
                    .h(px(24.0))
                    .px_2p5()
                    .rounded(px(6.0))
                    .when(view_mode == ConnectionsViewMode::Map, |d| {
                        d.bg(rgb(toggle_active_bg))
                    })
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .font_weight(if view_mode == ConnectionsViewMode::Map {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(if view_mode == ConnectionsViewMode::Map {
                        palette.fg_primary
                    } else {
                        palette.fg_muted
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.state.connections_view_mode = ConnectionsViewMode::Map;
                        cx.notify();
                    }))
                    .child("Map"),
            )
            .child(
                div()
                    .id("env-view-list")
                    .role(Role::Button)
                    .aria_label("List")
                    .h(px(24.0))
                    .px_2p5()
                    .rounded(px(6.0))
                    .when(view_mode == ConnectionsViewMode::List, |d| {
                        d.bg(rgb(toggle_active_bg))
                    })
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .font_weight(if view_mode == ConnectionsViewMode::List {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(if view_mode == ConnectionsViewMode::List {
                        palette.fg_primary
                    } else {
                        palette.fg_muted
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.state.connections_view_mode = ConnectionsViewMode::List;
                        cx.notify();
                    }))
                    .child("List"),
            )
            .into_any_element();

        // Exact Electron `+ Add environment` headerAction button
        let add_env_btn = div()
            .id("env-add-btn")
            .role(Role::Button)
            .aria_label("Add environment")
            .h(px(28.0))
            .px_2p5()
            .rounded(px(7.0))
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg_secondary))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.state.connections_view_mode = ConnectionsViewMode::List;
                this.state.status_toast =
                    Some("Paste a pairing URL or host token to add an environment.".to_owned());
                this.publish_dom_state();
                cx.notify();
            }))
            .child(icon(ICON_PLUS, 13.0, palette.fg_muted))
            .child("Add environment")
            .into_any_element();

        // Reusable row builder for List mode and selected-node details footer
        let build_env_row = |idx: usize,
                             entry: &crate::connection::ConnectionCatalogEntry,
                             cx: &mut Context<Self>|
         -> AnyElement {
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
                                    .aria_label("Open")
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
                                    .child("Open"),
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
        };

        let section_body: Vec<AnyElement> = if view_mode == ConnectionsViewMode::Map {
            let canvas_bg = if palette.is_dark { 0x040404 } else { 0xfafafa };
            let bar_bg = if palette.is_dark { 0x040404 } else { 0xfafafa };
            let node_bg = if palette.is_dark { 0x111111 } else { 0xffffff };
            let dot_color = if palette.is_dark {
                rgba(0xffffff16)
            } else {
                rgba(0x18181b18)
            };
            let client_label = if cfg!(target_arch = "wasm32") {
                "This browser"
            } else {
                "This device"
            };
            let success_wire = 0x00bc7d_u32;
            let standby_wire = if palette.is_dark { 0x52525b } else { 0xa1a1aa };
            let success_pill_border = if palette.is_dark { 0x008050 } else { 0x00bc7d };

            // Top bar: `Find a machine` input + `?` help button
            let toolbar = div()
                .px_3()
                .py_2()
                .bg(rgb(bar_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .w(px(192.0))
                        .h(px(28.0))
                        .px_2p5()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(rgb(palette.border_input))
                        .bg(rgb(node_bg))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon(ICON_SEARCH, 13.0, palette.fg_muted))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(palette.fg_muted))
                                .child("Find a machine"),
                        ),
                )
                .child(
                    div()
                        .id("env-map-help-btn")
                        .role(Role::Button)
                        .aria_label("How to use the map")
                        .size(px(24.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                        .child(icon(ICON_CIRCLE_HELP, 14.0, palette.fg_muted)),
                );

            // Sparse dotted background matching `radial-gradient(circle, var(--border) 1px, transparent 1.5px)` (24px grid)
            let mut dot_grid = div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .justify_between()
                .py_3()
                .px_4();
            for _row in 0..8 {
                let mut dot_row = div().w_full().flex().items_center().justify_between();
                for _col in 0..28 {
                    dot_row = dot_row.child(div().size(px(1.5)).rounded_full().bg(dot_color));
                }
                dot_grid = dot_grid.child(dot_row);
            }

            // Build route connectors & environment node cards
            let mut env_rows_col = div().flex_1().flex().flex_col().gap_3();
            if entries.is_empty() {
                env_rows_col = env_rows_col.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(palette.fg_muted))
                        .child("No environments paired yet."),
                );
            } else {
                for (idx, entry) in entries.iter().enumerate() {
                    let is_active = active_env_id.as_deref() == Some(entry.environment_id.as_str());
                    let is_selected = self.state.selected_env_node.as_deref()
                        == Some(entry.environment_id.as_str());
                    let route_kind = entry
                        .primary_route()
                        .map(|r| r.kind())
                        .unwrap_or(RouteKind::Loopback);
                    let route_text = route_pill_label(route_kind);
                    let wire_color = if entry.revoked {
                        palette.error_fg
                    } else if is_active {
                        success_wire
                    } else {
                        standby_wire
                    };
                    let pill_border = if entry.revoked {
                        palette.error_border
                    } else if is_active {
                        success_pill_border
                    } else {
                        palette.border_card
                    };
                    let dot_col = if entry.revoked {
                        palette.error_fg
                    } else if is_active {
                        success_wire
                    } else {
                        standby_wire
                    };
                    let status_sub = if entry.revoked {
                        "Sign-in refused"
                    } else if is_active {
                        "Linked environments..."
                    } else {
                        "Standby"
                    };
                    let toggle_id = entry.environment_id.clone();

                    env_rows_col = env_rows_col.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .child(
                                // Connector wire with centered pill badge
                                div()
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .flex()
                                    .items_center()
                                    .child(div().flex_1().h(px(1.75)).bg(rgb(wire_color)))
                                    .child(
                                        div()
                                            .px_2p5()
                                            .py(px(3.5))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgb(pill_border))
                                            .bg(rgb(canvas_bg))
                                            .text_size(px(11.0))
                                            .font_weight(if is_active {
                                                FontWeight::MEDIUM
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(rgb(if is_active {
                                                palette.fg_primary
                                            } else {
                                                palette.fg_muted
                                            }))
                                            .child(route_text),
                                    )
                                    .child(div().w(px(28.0)).h(px(1.75)).bg(rgb(wire_color))),
                            )
                            .child(
                                // Environment machine card
                                div()
                                    .id(format!("env-map-node-{idx}"))
                                    .role(Role::Button)
                                    .aria_label(entry.label.clone())
                                    .w(px(206.0))
                                    .flex_shrink_0()
                                    .px_3()
                                    .py_2p5()
                                    .rounded(px(12.0))
                                    .border_1()
                                    .border_color(rgb(if is_selected {
                                        palette.primary
                                    } else {
                                        palette.border_card
                                    }))
                                    .bg(rgb(node_bg))
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .cursor_pointer()
                                    .hover(move |s| s.border_color(rgb(palette.border_strong)))
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        if this.state.selected_env_node.as_deref()
                                            == Some(toggle_id.as_str())
                                        {
                                            this.state.selected_env_node = None;
                                        } else {
                                            this.state.selected_env_node = Some(toggle_id.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(ICON_LAPTOP, 16.0, palette.fg_muted))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .line_height(px(16.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.fg_primary))
                                                    .child(entry.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .size(px(6.0))
                                                            .rounded_full()
                                                            .flex_shrink_0()
                                                            .bg(rgb(dot_col)),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(11.0))
                                                            .text_color(rgb(palette.fg_muted))
                                                            .child(status_sub),
                                                    ),
                                            ),
                                    ),
                            ),
                    );
                }
            }

            // Dotted Map Canvas with `This app` & `Environments` column headings
            let map_canvas = div()
                .relative()
                .min_h(px(196.0))
                .bg(rgb(canvas_bg))
                .px_10()
                .py_6()
                .flex()
                .flex_col()
                .justify_center()
                .child(dot_grid)
                .child(
                    div()
                        .relative()
                        .w_full()
                        .max_w(px(616.0))
                        .mx_auto()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            // Column headings aligned above the client pill and environment card
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .w(px(158.0))
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg_muted))
                                        .child("This app"),
                                )
                                .child(
                                    div()
                                        .w(px(206.0))
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg_muted))
                                        .child("Environments"),
                                ),
                        )
                        .child(
                            // Main graph row: Client pill on left, route wire + env card(s) on right
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .w(px(171.0))
                                        .h(px(50.0))
                                        .px_4()
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgb(palette.border_strong))
                                        .bg(rgb(node_bg))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .child(icon(ICON_GLOBE, 14.0, palette.fg_muted))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(palette.fg_primary))
                                                .child(client_label),
                                        ),
                                )
                                .child(env_rows_col),
                        ),
                );

            // Bottom legend + zoom controls strip
            let legend_strip = div()
                .px_3()
                .py_1p5()
                .bg(rgb(canvas_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg_muted))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(div().w(px(14.0)).h(px(2.0)).bg(rgb(success_wire)))
                                .child("In use"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(div().w(px(14.0)).h(px(1.5)).bg(rgb(standby_wire)))
                                .child("Standby"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .child(div().w(px(3.5)).h(px(1.2)).bg(rgb(standby_wire)))
                                        .child(div().w(px(3.5)).h(px(1.2)).bg(rgb(standby_wire)))
                                        .child(div().w(px(3.5)).h(px(1.2)).bg(rgb(standby_wire))),
                                )
                                .child("Offline"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .child(div().w(px(10.0)).h(px(1.5)).bg(rgb(0xa1a1aa)))
                                        .child(
                                            div()
                                                .w(px(5.0))
                                                .h(px(3.5))
                                                .rounded_r(px(1.0))
                                                .bg(rgb(0xa1a1aa)),
                                        ),
                                )
                                .child("Link"),
                        ),
                )
                .child(
                    div()
                        .px_1()
                        .py(px(2.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(rgb(palette.border_subtle))
                        .bg(rgb(node_bg))
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .child(
                            div()
                                .size(px(22.0))
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                .child(icon(ICON_MINUS, 12.0, palette.fg_muted)),
                        )
                        .child(
                            div()
                                .size(px(22.0))
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                .child(icon(ICON_PLUS, 12.0, palette.fg_muted)),
                        )
                        .child(
                            div()
                                .size(px(22.0))
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                .child(icon(ICON_MAXIMIZE, 12.0, palette.fg_muted)),
                        ),
                );

            // Footer: either selected machine details or `{N} machine` summary
            let selected_entry = self.state.selected_env_node.as_deref().and_then(|sel| {
                entries
                    .iter()
                    .enumerate()
                    .find(|(_, e)| e.environment_id == sel)
            });

            let footer = if let Some((idx, entry)) = selected_entry {
                build_env_row(idx, entry, cx)
            } else {
                let count = entries.len();
                let summary_text = if count == 1 {
                    "1 machine".to_owned()
                } else {
                    format!("{count} machines")
                };
                div()
                    .px_4()
                    .py_3p5()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg_primary))
                    .child(summary_text)
                    .into_any_element()
            };

            vec![
                toolbar.into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .child(map_canvas)
                    .child(legend_strip)
                    .into_any_element(),
                footer,
            ]
        } else {
            let mut list_rows: Vec<AnyElement> = entries
                .iter()
                .enumerate()
                .map(|(idx, entry)| build_env_row(idx, entry, cx))
                .collect();

            if list_rows.is_empty() {
                list_rows.push(
                    div()
                        .px_4()
                        .py_5()
                        .text_size(px(13.0))
                        .text_color(rgb(palette.fg_muted))
                        .child("No environments paired yet.")
                        .into_any_element(),
                );
            }
            list_rows
        };

        root = root.child(settings_section(
            p06.environments,
            Some(view_toggle),
            Some(add_env_btn),
            section_body,
            palette,
        ));

        // Only show T3 Connect cloud card when signed into a cloud account (matches Electron `hasCloudPublicConfig()`)
        if cloud.is_signed_in() {
            let cloud_control = div()
                .id("cloud-sign-out-btn")
                .role(Role::Button)
                .aria_label(p06.sign_out)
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
                .child(p06.sign_out)
                .into_any_element();

            let cloud_subtitle = format!(
                "{} · {} relay hosts synced · direct hosts stay paired independently",
                cloud
                    .email
                    .as_deref()
                    .or(cloud.account_id.as_deref())
                    .unwrap_or("signed in"),
                self.state
                    .catalog
                    .entries
                    .iter()
                    .filter(|e| e.cloud_account_id.is_some())
                    .count()
            );

            root = root.child(settings_section(
                p06.t3_connect,
                None,
                None,
                vec![settings_row(
                    format!(
                        "{} ({})",
                        p06.t3_connect,
                        cloud
                            .display_name
                            .as_deref()
                            .or(cloud.email.as_deref())
                            .unwrap_or("Account")
                    ),
                    Some(cloud_subtitle.as_str()),
                    None,
                    cloud_control,
                    palette,
                )],
                palette,
            ));
        }

        root.into_any_element()
    }
}
