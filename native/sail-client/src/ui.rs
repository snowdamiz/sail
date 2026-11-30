//! Shared GPUI chat workflow view rendered identically on native desktop and browser WASM.
//!
//! Visual hierarchy and tokens mirror Sail's Electron/React app (`apps/web/src/components/ChatView.tsx`
//! and `apps/web/src/index.css`) across both Dark and Light themes.

use std::collections::HashMap;

use futures_channel::mpsc;
use futures_util::StreamExt;
use gpui::{
    AnyElement, App, BoxShadow, Context, Decorations, Entity, FocusHandle, FontWeight, KeyBinding,
    MouseButton, Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
    WindowControlArea, actions, div, point, prelude::*, px, rgb, rgba,
};
use serde_json::{Value, json};
use url::Url;

use crate::composer::{Composer, ComposerColors, ComposerEvent, byte_offset};
use crate::connection::RelayHostRegistration;
use crate::deeplink::{DeepLinkAction, parse_deep_link};
use crate::i18n::Locale;
use crate::icons::{
    ICON_ACP_REGISTRY, ICON_ALERT_CIRCLE, ICON_ARROW_DOWN, ICON_ARROW_LEFT, ICON_ARROW_RIGHT,
    ICON_CHART_NO_AXES_COLUMN, ICON_CHECK, ICON_CHECK_CIRCLE, ICON_CHEVRON_RIGHT,
    ICON_CIRCLE_ARROW_UP, ICON_CIRCLE_DOT, ICON_COMPASS, ICON_CORNER_UP_RIGHT, ICON_CROWN,
    ICON_EXTERNAL_LINK, ICON_FOLDER, ICON_GIT_FORK, ICON_GIT_PULL_REQUEST_ARROW, ICON_GLOBE,
    ICON_KEYBOARD, ICON_LAPTOP, ICON_LOCK, ICON_MIC, ICON_MOON, ICON_PANEL_BOTTOM, ICON_PANEL_LEFT,
    ICON_PANEL_LEFT_CLOSE, ICON_PANEL_RIGHT, ICON_PAPERCLIP, ICON_PENCIL, ICON_SAILBOAT,
    ICON_SEARCH, ICON_SETTINGS, ICON_SHIELD, ICON_SQUARE_FILL, ICON_SQUARE_MENU, ICON_SQUARE_PEN,
    ICON_SUBMIT_ARROW, ICON_SUN, ICON_X, icon, sail_brand_mark,
};
use crate::notifications::NotificationMode;
use crate::state::{
    ActiveModal, ActivePopover, AttachmentUploadStatus, ChatState, ConnectionPhase,
    PendingAttachment, PendingMessageDispatch, SettingsSection, TranscriptSelection, WorkspaceView,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::transport::{
    ClientLaunchConfig, TransportCommand, TransportEvent, TransportHandle, generate_id,
    open_incumbent_url,
};
use crate::ui_cards::{
    estimate_item_height, is_work_log_item, render_project_monogram, render_timeline_item,
    render_work_group_row, write_clipboard_text,
};
use crate::wire::{
    DispatchMode, ModelSelection, SecretAnswer, TurnItem, build_queue_resume_command,
    build_queued_promote_to_steer_command, build_queued_run_cancel_command,
    build_queued_run_edit_command, build_queued_run_start_command,
    build_runtime_request_respond_command, build_thread_fork_command,
    build_thread_interaction_mode_set_command, build_thread_model_selection_set_command,
    build_thread_runtime_mode_set_command, build_user_input_dismiss_command,
    incumbent_fallback_url,
};
use crate::{CHAT_FONT, NextFocus, PreviousFocus};

/// Matches `--workspace-topbar-height: 52px` in `apps/web/src/index.css`
/// and `MACOS_WORKSPACE_TOPBAR_HEIGHT = 52` in `apps/desktop/src/window/DesktopWindow.ts`.
const WORKSPACE_TOPBAR_HEIGHT: f32 = 52.0;
const SIDEBAR_TRIGGER_SIZE: f32 = 28.0;

fn sidebar_control_inset(macos: bool, fullscreen: bool) -> f32 {
    if macos && !fullscreen { 90. } else { 12. }
}

fn sidebar_titlebar_positions(macos: bool, fullscreen: bool) -> (f32, f32) {
    let inset = sidebar_control_inset(macos, fullscreen);
    (inset + 1., inset + SIDEBAR_TRIGGER_SIZE + 12.)
}

fn sidebar_control_contains(
    position: gpui::Point<gpui::Pixels>,
    macos: bool,
    fullscreen: bool,
) -> bool {
    let (left, _) = sidebar_titlebar_positions(macos, fullscreen);
    let top = (WORKSPACE_TOPBAR_HEIGHT - SIDEBAR_TRIGGER_SIZE) / 2.;
    position.x >= px(left)
        && position.x < px(left + SIDEBAR_TRIGGER_SIZE)
        && position.y >= px(top)
        && position.y < px(top + SIDEBAR_TRIGGER_SIZE)
}

pub(crate) fn workspace_header_left(window: &Window, sidebar_collapsed: bool) -> gpui::Pixels {
    if sidebar_collapsed {
        px(sidebar_titlebar_positions(cfg!(target_os = "macos"), window.is_fullscreen()).1)
    } else {
        px(20.)
    }
}

/// Mirrors `providerInstanceInitials` in `@t3tools/client-runtime/state/provider-instance-display`:
/// first letter of up to two words (e.g. "Replay Demo" -> "RD"), or first two letters of a single word.
fn provider_instance_initials(display_name: &str) -> String {
    let words: Vec<&str> = display_name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 2 {
        let mut out = String::new();
        for w in words.iter().take(2) {
            if let Some(ch) = w.chars().next() {
                out.extend(ch.to_uppercase());
            }
        }
        return out;
    }
    if let Some(word) = words.first() {
        let mut out = String::new();
        for ch in word.chars().take(2) {
            out.extend(ch.to_uppercase());
        }
        if !out.is_empty() {
            return out;
        }
    }
    "AI".to_owned()
}

/// Mirrors `ProviderInstanceIcon.tsx` (`acpRegistry` + circular `providerInstanceInitials` badge).
fn render_provider_instance_icon(
    initials: &str,
    compact: bool,
    indicator_bg: u32,
    palette: ThemePalette,
) -> AnyElement {
    let icon_px = if compact { 14.0 } else { 16.0 };
    let badge_px = if compact { 12.0 } else { 14.0 };
    let font_px = if compact { 6.5 } else { 7.5 };
    div()
        .relative()
        .w(px(icon_px))
        .h(px(icon_px))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icon(ICON_ACP_REGISTRY, icon_px, palette.fg_muted))
        .child(
            div()
                .absolute()
                .right(px(-2.0))
                .bottom(px(-2.0))
                .h(px(badge_px))
                .min_w(px(badge_px))
                .px(px(1.5))
                .rounded_full()
                .border_1()
                .border_color(rgb(palette.border_card))
                .bg(rgb(indicator_bg))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(font_px))
                .line_height(px(font_px))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg_muted))
                .child(initials.to_owned()),
        )
        .into_any_element()
}

pub(crate) fn handle_titlebar_mouse_down(
    event: &gpui::MouseDownEvent,
    window: &mut Window,
    has_sidebar_control: bool,
) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    if has_sidebar_control
        && sidebar_control_contains(
            event.position,
            cfg!(target_os = "macos"),
            window.is_fullscreen(),
        )
    {
        return;
    }
    if cfg!(target_os = "macos") {
        if event.click_count == 2 {
            window.titlebar_double_click();
        } else if event.click_count == 1 {
            window.start_window_move();
        }
    } else if matches!(window.window_decorations(), Decorations::Client { .. }) {
        if event.click_count == 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    }
}

actions!(
    chat_app,
    [
        ToggleTheme,
        ToggleShortcuts,
        ToggleCommandPalette,
        OpenSettings,
        OpenProjects,
        NavigateBackAction,
        NavigateForwardAction,
        CopyTranscriptSelection,
        ClosePopover,
        QuickOption1,
        QuickOption2,
        QuickOption3,
        QuickOption4,
        QuickOption5,
        QuickOption6,
        QuickOption7,
        QuickOption8,
        QuickOption9,
    ]
);

pub fn bind_chat_keys(cx: &mut App) {
    let [
        toggle_theme,
        toggle_palette,
        open_settings,
        open_projects,
        nav_back,
        nav_fwd,
        copy_sel,
    ] = if cx.platform_info().is_mac() {
        [
            "cmd-shift-l",
            "cmd-k",
            "cmd-,",
            "cmd-shift-p",
            "cmd-[",
            "cmd-]",
            "cmd-c",
        ]
    } else {
        [
            "ctrl-shift-l",
            "ctrl-k",
            "ctrl-,",
            "ctrl-shift-p",
            "ctrl-[",
            "ctrl-]",
            "ctrl-c",
        ]
    };
    cx.bind_keys([
        KeyBinding::new(toggle_theme, ToggleTheme, None),
        KeyBinding::new(toggle_palette, ToggleCommandPalette, None),
        KeyBinding::new(open_settings, OpenSettings, None),
        KeyBinding::new(open_projects, OpenProjects, None),
        KeyBinding::new(nav_back, NavigateBackAction, None),
        KeyBinding::new(nav_fwd, NavigateForwardAction, None),
        KeyBinding::new(copy_sel, CopyTranscriptSelection, Some("ChatRoot")),
        KeyBinding::new("escape", ClosePopover, Some("ChatRoot")),
        KeyBinding::new("1", QuickOption1, Some("UserInputQuickPick")),
        KeyBinding::new("2", QuickOption2, Some("UserInputQuickPick")),
        KeyBinding::new("3", QuickOption3, Some("UserInputQuickPick")),
        KeyBinding::new("4", QuickOption4, Some("UserInputQuickPick")),
        KeyBinding::new("5", QuickOption5, Some("UserInputQuickPick")),
        KeyBinding::new("6", QuickOption6, Some("UserInputQuickPick")),
        KeyBinding::new("7", QuickOption7, Some("UserInputQuickPick")),
        KeyBinding::new("8", QuickOption8, Some("UserInputQuickPick")),
        KeyBinding::new("9", QuickOption9, Some("UserInputQuickPick")),
    ]);
}

/// Programmatic UI actions exposed to the WASM loopback test harness and browser file picker.
#[derive(Clone)]
pub enum UiAction {
    SetTheme(ThemeMode),
    SetLocale(Locale),
    SetDraft {
        text: String,
        caret_utf16: usize,
    },
    SubmitComposer {
        mode: Option<String>,
    },
    UploadAttachment {
        name: String,
        mime_type: String,
        bytes: Vec<u8>,
    },
    RemoveAttachment(String),
    ScrollToY(f32),
    ScrollToBottom,
    SelectTranscriptRange {
        start: usize,
        end: usize,
    },
    CopyTranscriptSelection,
    CopyFirstCodeBlock,
    ToggleWrapFirstCodeBlock,
    ExpandItem(String),
    LoadOlderHistory,
    RespondApproval {
        request_id: String,
        decision: String,
    },
    SubmitUserInput {
        request_id: String,
        answers: Value,
    },
    DismissUserInput {
        request_id: String,
    },
    SubmitSecret {
        turn_item_id: String,
        secret: String,
    },
    DeclineSecret {
        turn_item_id: String,
    },
    ToggleSecretReveal {
        turn_item_id: String,
    },
    ForkThread {
        run_id: Option<String>,
        title: Option<String>,
    },
    SetModel {
        instance_id: String,
        model: String,
    },
    SetRuntimeMode(String),
    SetInteractionMode(String),
    EditQueuedRun {
        run_id: String,
        new_text: String,
    },
    CancelQueuedRun {
        run_id: String,
    },
    SteerQueuedRun {
        run_id: String,
    },
    ResumeQueue,
    ResumeThread,
    ForceStopThread,
    AcceptMention(usize),
    ToggleShortcuts,
    // P06 actions
    OpenCommandPalette,
    CloseModal,
    SetPaletteQuery(String),
    MovePaletteSelection(isize),
    ExecutePaletteSelection,
    OpenSettings(SettingsSection),
    OpenProjects,
    OpenBoats,
    CreateProject {
        workspace_root: String,
        title: String,
    },
    NewThread {
        project_id: Option<String>,
        title: Option<String>,
    },
    ListVcsRefs {
        cwd: String,
    },
    CreateWorktree {
        cwd: String,
        ref_name: String,
        new_ref_name: Option<String>,
    },
    RemoveWorktree {
        cwd: String,
        path: String,
        force: bool,
    },
    SetSyncedPreference {
        key: String,
        value: Value,
    },
    SetSyncClientPreferences(bool),
    RebindKeybinding {
        command: String,
        key: String,
    },
    ResetKeybinding {
        command: String,
    },
    PairDirectEnvironment {
        environment_id: String,
        label: String,
        http_base_url: String,
        token: Option<String>,
        ssh_host: Option<String>,
    },
    SwitchCloudAccount {
        account_id: String,
        email: Option<String>,
        display_name: Option<String>,
        relay_hosts: Vec<RelayHostRegistration>,
    },
    SignOutCloudAccount,
    SwitchEnvironment {
        environment_id: String,
    },
    RevokeActiveEnvironment {
        reason: String,
    },
    WakeBoatMachine {
        machine_id: String,
    },
    SleepBoatMachine {
        machine_id: String,
    },
    OpenBoatThread {
        machine_id: String,
        thread_id: String,
    },
    ApplyDeepLink(String),
    CopyThreadDeepLink,
    NavigateBack,
    NavigateForward,
    ToggleSettledShelf,
    SetNotificationMode(String),
    SetWindowFocused(bool),
    SetScheduledTaskEnabled {
        task_id: String,
        enabled: bool,
    },
    RunScheduledTaskNow {
        task_id: String,
    },
    DeleteScheduledTask {
        task_id: String,
    },
}

impl std::fmt::Debug for UiAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SetTheme(mode) => f.debug_tuple("SetTheme").field(mode).finish(),
            Self::SetLocale(locale) => f.debug_tuple("SetLocale").field(locale).finish(),
            Self::SetDraft { caret_utf16, .. } => f
                .debug_struct("SetDraft")
                .field("caret_utf16", caret_utf16)
                .finish(),
            Self::SubmitComposer { mode } => f
                .debug_struct("SubmitComposer")
                .field("mode", mode)
                .finish(),
            Self::UploadAttachment {
                name,
                mime_type,
                bytes,
            } => f
                .debug_struct("UploadAttachment")
                .field("name", name)
                .field("mime_type", mime_type)
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::RemoveAttachment(id) => f.debug_tuple("RemoveAttachment").field(id).finish(),
            Self::ScrollToY(y) => f.debug_tuple("ScrollToY").field(y).finish(),
            Self::ScrollToBottom => f.write_str("ScrollToBottom"),
            Self::SelectTranscriptRange { start, end } => f
                .debug_struct("SelectTranscriptRange")
                .field("start", start)
                .field("end", end)
                .finish(),
            Self::CopyTranscriptSelection => f.write_str("CopyTranscriptSelection"),
            Self::CopyFirstCodeBlock => f.write_str("CopyFirstCodeBlock"),
            Self::ToggleWrapFirstCodeBlock => f.write_str("ToggleWrapFirstCodeBlock"),
            Self::ExpandItem(id) => f.debug_tuple("ExpandItem").field(id).finish(),
            Self::LoadOlderHistory => f.write_str("LoadOlderHistory"),
            Self::RespondApproval {
                request_id,
                decision,
            } => f
                .debug_struct("RespondApproval")
                .field("request_id", request_id)
                .field("decision", decision)
                .finish(),
            Self::SubmitUserInput { request_id, .. } => f
                .debug_struct("SubmitUserInput")
                .field("request_id", request_id)
                .finish(),
            Self::DismissUserInput { request_id } => f
                .debug_struct("DismissUserInput")
                .field("request_id", request_id)
                .finish(),
            Self::SubmitSecret { turn_item_id, .. } => f
                .debug_struct("SubmitSecret")
                .field("turn_item_id", turn_item_id)
                .field("secret", &"<redacted>")
                .finish(),
            Self::DeclineSecret { turn_item_id } => f
                .debug_struct("DeclineSecret")
                .field("turn_item_id", turn_item_id)
                .finish(),
            Self::ToggleSecretReveal { turn_item_id } => f
                .debug_struct("ToggleSecretReveal")
                .field("turn_item_id", turn_item_id)
                .finish(),
            Self::ForkThread { run_id, title } => f
                .debug_struct("ForkThread")
                .field("run_id", run_id)
                .field("title", title)
                .finish(),
            Self::SetModel { instance_id, model } => f
                .debug_struct("SetModel")
                .field("instance_id", instance_id)
                .field("model", model)
                .finish(),
            Self::SetRuntimeMode(mode) => f.debug_tuple("SetRuntimeMode").field(mode).finish(),
            Self::SetInteractionMode(mode) => {
                f.debug_tuple("SetInteractionMode").field(mode).finish()
            }
            Self::EditQueuedRun { run_id, .. } => f
                .debug_struct("EditQueuedRun")
                .field("run_id", run_id)
                .finish(),
            Self::CancelQueuedRun { run_id } => f
                .debug_struct("CancelQueuedRun")
                .field("run_id", run_id)
                .finish(),
            Self::SteerQueuedRun { run_id } => f
                .debug_struct("SteerQueuedRun")
                .field("run_id", run_id)
                .finish(),
            Self::ResumeQueue => f.write_str("ResumeQueue"),
            Self::ResumeThread => f.write_str("ResumeThread"),
            Self::ForceStopThread => f.write_str("ForceStopThread"),
            Self::AcceptMention(idx) => f.debug_tuple("AcceptMention").field(idx).finish(),
            Self::ToggleShortcuts => f.write_str("ToggleShortcuts"),
            Self::OpenCommandPalette => f.write_str("OpenCommandPalette"),
            Self::CloseModal => f.write_str("CloseModal"),
            Self::SetPaletteQuery(q) => f.debug_tuple("SetPaletteQuery").field(q).finish(),
            Self::MovePaletteSelection(d) => {
                f.debug_tuple("MovePaletteSelection").field(d).finish()
            }
            Self::ExecutePaletteSelection => f.write_str("ExecutePaletteSelection"),
            Self::OpenSettings(s) => f.debug_tuple("OpenSettings").field(s).finish(),
            Self::OpenProjects => f.write_str("OpenProjects"),
            Self::OpenBoats => f.write_str("OpenBoats"),
            Self::CreateProject { title, .. } => f
                .debug_struct("CreateProject")
                .field("title", title)
                .finish(),
            Self::NewThread { project_id, .. } => f
                .debug_struct("NewThread")
                .field("project_id", project_id)
                .finish(),
            Self::ListVcsRefs { cwd } => f.debug_struct("ListVcsRefs").field("cwd", cwd).finish(),
            Self::CreateWorktree { cwd, ref_name, .. } => f
                .debug_struct("CreateWorktree")
                .field("cwd", cwd)
                .field("ref_name", ref_name)
                .finish(),
            Self::RemoveWorktree { cwd, path, .. } => f
                .debug_struct("RemoveWorktree")
                .field("cwd", cwd)
                .field("path", path)
                .finish(),
            Self::SetSyncedPreference { key, .. } => f
                .debug_struct("SetSyncedPreference")
                .field("key", key)
                .finish(),
            Self::SetSyncClientPreferences(b) => {
                f.debug_tuple("SetSyncClientPreferences").field(b).finish()
            }
            Self::RebindKeybinding { command, key } => f
                .debug_struct("RebindKeybinding")
                .field("command", command)
                .field("key", key)
                .finish(),
            Self::ResetKeybinding { command } => f
                .debug_struct("ResetKeybinding")
                .field("command", command)
                .finish(),
            Self::PairDirectEnvironment {
                environment_id,
                label,
                ..
            } => f
                .debug_struct("PairDirectEnvironment")
                .field("environment_id", environment_id)
                .field("label", label)
                .field("token", &"<redacted>")
                .finish(),
            Self::SwitchCloudAccount { account_id, .. } => f
                .debug_struct("SwitchCloudAccount")
                .field("account_id", account_id)
                .finish(),
            Self::SignOutCloudAccount => f.write_str("SignOutCloudAccount"),
            Self::SwitchEnvironment { environment_id } => f
                .debug_struct("SwitchEnvironment")
                .field("environment_id", environment_id)
                .finish(),
            Self::RevokeActiveEnvironment { reason } => f
                .debug_struct("RevokeActiveEnvironment")
                .field("reason", reason)
                .finish(),
            Self::WakeBoatMachine { machine_id } => f
                .debug_struct("WakeBoatMachine")
                .field("machine_id", machine_id)
                .finish(),
            Self::SleepBoatMachine { machine_id } => f
                .debug_struct("SleepBoatMachine")
                .field("machine_id", machine_id)
                .finish(),
            Self::OpenBoatThread {
                machine_id,
                thread_id,
            } => f
                .debug_struct("OpenBoatThread")
                .field("machine_id", machine_id)
                .field("thread_id", thread_id)
                .finish(),
            Self::ApplyDeepLink(_) => f.write_str("ApplyDeepLink(<scrubbed>)"),
            Self::CopyThreadDeepLink => f.write_str("CopyThreadDeepLink"),
            Self::NavigateBack => f.write_str("NavigateBack"),
            Self::NavigateForward => f.write_str("NavigateForward"),
            Self::ToggleSettledShelf => f.write_str("ToggleSettledShelf"),
            Self::SetNotificationMode(m) => f.debug_tuple("SetNotificationMode").field(m).finish(),
            Self::SetWindowFocused(b) => f.debug_tuple("SetWindowFocused").field(b).finish(),
            Self::SetScheduledTaskEnabled { task_id, enabled } => f
                .debug_struct("SetScheduledTaskEnabled")
                .field("task_id", task_id)
                .field("enabled", enabled)
                .finish(),
            Self::RunScheduledTaskNow { task_id } => f
                .debug_struct("RunScheduledTaskNow")
                .field("task_id", task_id)
                .finish(),
            Self::DeleteScheduledTask { task_id } => f
                .debug_struct("DeleteScheduledTask")
                .field("task_id", task_id)
                .finish(),
        }
    }
}

pub struct ChatApp {
    config: ClientLaunchConfig,
    incumbent_base: Option<Url>,
    pub state: ChatState,
    pub(crate) transport_tx: mpsc::UnboundedSender<TransportCommand>,
    ui_tx: mpsc::UnboundedSender<UiAction>,
    pub(crate) composer: Entity<Composer>,
    credential_input: Entity<Composer>,
    custom_answer_input: Entity<Composer>,
    pub(crate) secret_input: Entity<Composer>,
    root_focus: FocusHandle,
    sidebar_focus: FocusHandle,
    transcript_scroll: ScrollHandle,
    pending_scroll_to_bottom: bool,
    pub(crate) last_item_count: usize,
    pub(crate) last_text_len: usize,
    pub(crate) active_secret_field_index: usize,
    pub(crate) boats_subscribed: bool,
    pub(crate) scheduled_tasks_subscribed: bool,
    pub(crate) recorded_diff_target: Option<crate::diff_panel::RecordedDiffTarget>,
    pub(crate) recorded_diff_expanded: std::collections::HashSet<usize>,
    pub(crate) recorded_diff_selection: crate::diff_selection::RecordedDiffSelection,
    pub(crate) recorded_diff_copied_path: Option<(String, web_time::Instant)>,
    pub(crate) recorded_diff_syntax: std::cell::RefCell<crate::diff_panel::RecordedDiffSyntaxCache>,
    pub(crate) recorded_diff_error: Option<String>,
    pub(crate) recorded_diff_layout: crate::diff_panel::RecordedDiffLayout,
    pub(crate) recorded_diff_wrap: bool,
    pub(crate) recorded_diff_ignore_whitespace: bool,
    pub(crate) recorded_diff_file_tree: bool,
    pub(crate) recorded_diff_tree_cache:
        std::cell::RefCell<Option<crate::ui_diff::RecordedFileTreeCache>>,
    pub(crate) recorded_diff_maximized: bool,
    pub(crate) recorded_diff_scope_menu: bool,
    pub(crate) recorded_diff_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl ChatApp {
    pub(crate) fn experimental_recorded_diff_enabled(&self) -> bool {
        self.config.experimental_recorded_diff
    }

    pub fn new(config: ClientLaunchConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let incumbent_base = config.parsed_incumbent_url();
        let initial_thread = config.thread_id.clone();
        let theme_override = config.theme.as_deref().and_then(ThemeMode::parse);
        let system_theme = ThemeMode::from_window_appearance(window.appearance());
        let locale_override = config.locale.as_deref().and_then(Locale::parse);
        let mut state = ChatState::with_options(
            config.server_label(),
            initial_thread.clone(),
            theme_override,
            system_theme,
            locale_override,
            config.state_dir.clone(),
        );
        if let Some(env_id) = config.environment_id.clone() {
            state.environment.environment_id = Some(env_id);
        }
        state.ensure_active_catalog_entry(&config.server_url, config.environment_id.as_deref());
        if let Some(raw_link) = config.initial_deep_link.as_deref()
            && let Some(action) = parse_deep_link(raw_link)
        {
            state.pending_deep_link = Some(action);
        } else if let Some(workspace) = config.open_workspace.as_deref() {
            state.pending_deep_link = Some(DeepLinkAction::OpenWorkspace {
                path: workspace.to_owned(),
            });
        }

        let palette = state.theme.palette();
        let colors = ComposerColors::from_palette(palette);
        let s = state.locale.strings();

        let mut launch_config = config.clone();
        if launch_config.credential.is_none()
            && launch_config.token.is_none()
            && let Some(active_entry) = state.catalog.active_entry()
            && active_entry.revoked
        {
            let reason = active_entry
                .revoked_reason
                .clone()
                .unwrap_or_else(|| "Session revoked — sign in again.".to_owned());
            state.mark_revoked(reason.clone());
            launch_config.start_revoked = Some(reason);
        }
        let TransportHandle { tx, mut rx } = crate::transport::spawn(launch_config);
        let (ui_tx, mut ui_rx) = mpsc::unbounded::<UiAction>();

        let root_focus = cx.focus_handle();
        let sidebar_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let composer = cx.new(|cx| {
            Composer::new(cx.focus_handle().tab_index(1).tab_stop(true))
                .with_metadata(
                    s.composer_placeholder,
                    "Message Sail",
                    "sail.composer",
                    true,
                )
                .with_multiline(true)
                .with_borderless(true)
                .with_colors(colors)
        });
        let mut cred_colors = colors;
        cred_colors.bg = if palette.is_dark {
            0x090909
        } else {
            palette.bg_canvas
        };
        let credential_input = cx.new(|cx| {
            Composer::new(cx.focus_handle().tab_index(2).tab_stop(true))
                .with_metadata(
                    "Paste pairing credential or token…",
                    "Pairing credential",
                    "sail.pairing.credential",
                    false,
                )
                .with_secret(true)
                .with_colors(cred_colors)
        });
        let custom_answer_input = cx.new(|cx| {
            Composer::new(cx.focus_handle().tab_index(3).tab_stop(true))
                .with_metadata(
                    s.custom_answer_placeholder,
                    "Custom answer",
                    "sail.user-input.custom",
                    false,
                )
                .with_colors(colors)
        });
        let secret_input = cx.new(|cx| {
            Composer::new(cx.focus_handle().tab_index(4).tab_stop(true))
                .with_metadata(
                    "Enter secret value…",
                    "Secret value",
                    "sail.secret.input",
                    false,
                )
                .with_secret(true)
                .with_colors(colors)
        });

        // Apply deep-link draft or persisted draft for the initial thread.
        if let Some(draft_text) = config.draft.clone() {
            let caret = config
                .caret
                .unwrap_or_else(|| draft_text.encode_utf16().count());
            composer.update(cx, |c, cx| {
                c.set_text_and_caret(draft_text.clone(), caret, window, cx);
            });
            if let Some(tid) = initial_thread.as_deref() {
                state.save_draft(tid, draft_text, caret);
            }
        } else if let Some(tid) = initial_thread.as_deref()
            && let Some(stored) = state.persisted.draft_for(tid).cloned()
        {
            composer.update(cx, |c, cx| {
                c.set_text_and_caret(stored.text, stored.caret_utf16, window, cx);
            });
        }

        let composer_focus = composer.read(cx).focus.clone();
        composer_focus.focus(window, cx);

        let sub_composer =
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event, window, cx| match event.clone() {
                    ComposerEvent::Submit(text) => {
                        if this.state.mention_query.is_some()
                            && !this.state.mention_results.is_empty()
                        {
                            let idx = this.state.mention_selected_index;
                            this.accept_mention(idx, window, cx);
                        } else {
                            this.submit_message(text, None, window, cx);
                        }
                    }
                    ComposerEvent::SubmitAlternate(text) => {
                        let mode = if this.state.active_run_id().is_some() {
                            Some("steer")
                        } else {
                            None
                        };
                        this.submit_message(text, mode, window, cx);
                    }
                    ComposerEvent::Changed { text, caret_utf16 } => {
                        this.on_composer_changed(text, caret_utf16, cx);
                    }
                    ComposerEvent::NavigateUp => {
                        if !this.state.mention_results.is_empty() {
                            this.state.mention_selected_index =
                                this.state.mention_selected_index.saturating_sub(1);
                            cx.notify();
                        }
                    }
                    ComposerEvent::NavigateDown => {
                        if !this.state.mention_results.is_empty() {
                            this.state.mention_selected_index = (this.state.mention_selected_index
                                + 1)
                            .min(this.state.mention_results.len() - 1);
                            cx.notify();
                        }
                    }
                    ComposerEvent::AcceptCompletion => {
                        if this.state.mention_query.is_some()
                            && !this.state.mention_results.is_empty()
                        {
                            let idx = this.state.mention_selected_index;
                            this.accept_mention(idx, window, cx);
                        }
                    }
                    ComposerEvent::Escape => {
                        this.close_overlays(cx);
                    }
                },
            );

        let sub_credential =
            cx.subscribe_in(&credential_input, window, |this, _, event, window, cx| {
                if let ComposerEvent::Submit(_) = event {
                    let credential = this.credential_input.read(cx).text().to_owned();
                    this.submit_credential(credential, window, cx);
                }
            });

        let sub_custom = cx.subscribe_in(
            &custom_answer_input,
            window,
            |this, _, event, window, cx| {
                if let ComposerEvent::Submit(text) = event {
                    this.submit_current_custom_answer(text.clone(), window, cx);
                }
            },
        );

        let sub_secret = cx.subscribe_in(&secret_input, window, |this, _, event, window, cx| {
            if let ComposerEvent::Submit(_) = event {
                this.submit_active_secret(window, cx);
            }
        });

        let has_theme_override = theme_override.is_some();
        let sub_appearance = cx.observe_window_appearance(window, move |this, window, cx| {
            if has_theme_override {
                return;
            }
            let next = ThemeMode::from_window_appearance(window.appearance());
            if this.state.apply_system_theme(next) {
                let colors = ComposerColors::from_palette(this.state.theme.palette());
                this.composer.update(cx, |c, cx| c.set_colors(colors, cx));
                this.credential_input
                    .update(cx, |c, cx| c.set_colors(colors, cx));
                this.custom_answer_input
                    .update(cx, |c, cx| c.set_colors(colors, cx));
                this.secret_input
                    .update(cx, |c, cx| c.set_colors(colors, cx));
                this.publish_dom_state();
                cx.notify();
            }
        });

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            while let Some(event) = rx.next().await {
                let updated = this.update(cx, |app, cx| {
                    app.handle_transport_event(event, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        let window_handle = window.window_handle();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            while let Some(action) = ui_rx.next().await {
                let updated = window_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |app, cx| {
                        app.handle_ui_action(action, window, cx);
                    });
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        let app = Self {
            config,
            incumbent_base,
            state,
            transport_tx: tx,
            ui_tx,
            composer,
            credential_input,
            custom_answer_input,
            secret_input,
            root_focus,
            sidebar_focus,
            transcript_scroll: ScrollHandle::new(),
            pending_scroll_to_bottom: false,
            last_item_count: 0,
            last_text_len: 0,
            active_secret_field_index: 0,
            boats_subscribed: false,
            scheduled_tasks_subscribed: false,
            recorded_diff_target: None,
            recorded_diff_expanded: Default::default(),
            recorded_diff_selection: Default::default(),
            recorded_diff_copied_path: None,
            recorded_diff_syntax: Default::default(),
            recorded_diff_error: None,
            recorded_diff_layout: Default::default(),
            recorded_diff_wrap: true,
            recorded_diff_ignore_whitespace: true,
            recorded_diff_file_tree: false,
            recorded_diff_tree_cache: Default::default(),
            recorded_diff_maximized: false,
            recorded_diff_scope_menu: false,
            recorded_diff_scroll: ScrollHandle::new(),
            _subscriptions: vec![
                sub_composer,
                sub_credential,
                sub_custom,
                sub_secret,
                sub_appearance,
            ],
        };
        let mut app = app;
        if let Some(pending) = app.state.pending_deep_link.clone()
            && matches!(
                pending,
                DeepLinkAction::OpenSettings { .. }
                    | DeepLinkAction::OpenBoats { .. }
                    | DeepLinkAction::PairHost { .. }
            )
            && app.apply_deep_link_action(pending, Some(window), cx)
        {
            app.state.pending_deep_link = None;
        }
        app.publish_dom_state();
        app
    }

    pub fn command_sender(&self) -> mpsc::UnboundedSender<TransportCommand> {
        self.transport_tx.clone()
    }

    pub fn ui_sender(&self) -> mpsc::UnboundedSender<UiAction> {
        self.ui_tx.clone()
    }

    pub(crate) fn sync_composer_theme_and_labels(&self, cx: &mut Context<Self>) {
        let palette = self.state.theme.palette();
        let colors = ComposerColors::from_palette(palette);
        let s = self.state.locale.strings();
        let title = self.state.active_thread_title();
        let placeholder = if self.state.is_read_only() {
            s.read_only_placeholder.to_owned()
        } else {
            s.composer_placeholder.to_owned()
        };
        let aria_label = if self.state.is_read_only() {
            s.read_only_placeholder.to_owned()
        } else {
            format!("{} {title}", s.message_placeholder_prefix)
        };
        self.composer.update(cx, |c, cx| {
            c.set_colors(colors, cx);
            c.set_placeholder_and_label(placeholder, aria_label, cx);
        });
        let mut cred_colors = colors;
        cred_colors.bg = if palette.is_dark {
            0x090909
        } else {
            palette.bg_canvas
        };
        self.credential_input.update(cx, |c, cx| {
            c.set_colors(cred_colors, cx);
        });
        self.custom_answer_input.update(cx, |c, cx| {
            c.set_colors(colors, cx);
            c.set_placeholder_and_label(s.custom_answer_placeholder, "Custom answer", cx);
        });
        self.secret_input.update(cx, |c, cx| {
            c.set_colors(colors, cx);
        });
    }

    fn on_composer_changed(&mut self, text: String, caret_utf16: usize, cx: &mut Context<Self>) {
        if self.state.editing_queued_run_id.is_none()
            && let Some(tid) = self.state.selected_thread_id.clone()
        {
            self.state.save_draft(&tid, text.clone(), caret_utf16);
        }

        if let Some((at_idx, query)) = detect_mention_query(&text, caret_utf16) {
            let changed = self
                .state
                .mention_query
                .as_ref()
                .is_none_or(|(prev_i, prev_q)| *prev_i != at_idx || *prev_q != query);
            self.state.mention_query = Some((at_idx, query.clone()));
            if changed {
                self.state.mention_query_id = self.state.mention_query_id.saturating_add(1);
                let qid = self.state.mention_query_id;
                if let Some(cwd) = self.state.active_project_cwd() {
                    let _ =
                        self.transport_tx
                            .unbounded_send(TransportCommand::SearchProjectEntries {
                                query_id: qid,
                                cwd,
                                query,
                                limit: 12,
                            });
                }
            }
        } else if self.state.mention_query.is_some() {
            self.state.mention_query = None;
            self.state.mention_results.clear();
            self.state.mention_selected_index = 0;
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn accept_mention(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let Some((at_byte, _)) = self.state.mention_query.take() else {
            return;
        };
        let Some(entry) = self.state.mention_results.get(index).cloned() else {
            self.state.mention_results.clear();
            return;
        };
        let current_text = self.composer.read(cx).text().to_owned();
        let current_caret_u16 = self.composer.read(cx).caret_utf16();
        let caret_byte = byte_offset(&current_text, current_caret_u16);
        let replace_start = at_byte.min(current_text.len());
        let replace_end = caret_byte.max(replace_start).min(current_text.len());
        let insertion = format!("@{} ", entry.path);
        let mut updated = String::with_capacity(current_text.len() + insertion.len());
        updated.push_str(&current_text[..replace_start]);
        updated.push_str(&insertion);
        updated.push_str(&current_text[replace_end..]);
        let next_caret_u16 = (updated[..replace_start + insertion.len()])
            .encode_utf16()
            .count();

        self.state.mention_results.clear();
        self.state.mention_selected_index = 0;
        self.composer.update(cx, |c, cx| {
            c.set_text_and_caret(updated.clone(), next_caret_u16, window, cx);
        });
        if let Some(tid) = self.state.selected_thread_id.clone() {
            self.state.save_draft(&tid, updated, next_caret_u16);
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn handle_ui_action(&mut self, action: UiAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            UiAction::SetTheme(theme) => {
                self.set_theme(theme, cx);
            }
            UiAction::SetLocale(locale) => {
                self.set_locale(locale, cx);
            }
            UiAction::SetDraft { text, caret_utf16 } => {
                self.composer.update(cx, |c, cx| {
                    c.set_text_and_caret(text.clone(), caret_utf16, window, cx);
                });
                self.on_composer_changed(text, caret_utf16, cx);
            }
            UiAction::SubmitComposer { mode } => {
                let text = self.composer.read(cx).text().to_owned();
                self.submit_message(text, mode.as_deref(), window, cx);
            }
            UiAction::UploadAttachment {
                name,
                mime_type,
                bytes,
            } => {
                self.start_attachment_upload(name, mime_type, bytes, cx);
            }
            UiAction::RemoveAttachment(local_id) => {
                self.remove_attachment(&local_id, cx);
            }
            UiAction::ScrollToY(y) => {
                let max_y = f32::from(self.transcript_scroll.max_offset().y).max(0.0);
                let (target, next_anchored) = if max_y > 4.0 {
                    let clamped = y.clamp(0.0, max_y);
                    (clamped, clamped >= max_y - 32.0)
                } else {
                    let target = y.max(0.0);
                    (target, target <= 0.5)
                };
                self.pending_scroll_to_bottom = false;
                self.transcript_scroll
                    .set_offset(point(px(0.), px(-target)));
                self.state.scroll_anchored_to_bottom = next_anchored;
                self.publish_scroll_dom_state();
                cx.notify();
            }
            UiAction::ScrollToBottom => {
                self.jump_to_latest(cx);
            }
            UiAction::SelectTranscriptRange { start, end } => {
                self.state.transcript_selection = Some(TranscriptSelection {
                    anchor_index: start,
                    focus_index: end,
                });
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::CopyTranscriptSelection => {
                self.copy_selected_transcript(cx);
            }
            UiAction::CopyFirstCodeBlock => {
                if let Some((key, code)) = self.find_first_code_block() {
                    self.copy_text_to_clipboard(code, Some(key), cx);
                }
            }
            UiAction::ToggleWrapFirstCodeBlock => {
                if let Some((key, _)) = self.find_first_code_block() {
                    self.toggle_code_wrap(key, cx);
                }
            }
            UiAction::ExpandItem(item_id) => {
                let needs_load = self
                    .state
                    .thread
                    .as_ref()
                    .map(|t| t.visible_timeline_items())
                    .unwrap_or_default()
                    .iter()
                    .find(|i| i.id == item_id)
                    .is_some_and(|i| i.output_omitted && i.output.is_none());
                self.state.expanded_items.insert(item_id.clone());
                if needs_load {
                    self.request_turn_item_load(item_id, cx);
                } else {
                    self.publish_dom_state();
                    cx.notify();
                }
            }
            UiAction::LoadOlderHistory => {
                self.load_older_history(cx);
            }
            UiAction::RespondApproval {
                request_id,
                decision,
            } => {
                self.respond_approval(request_id, &decision, cx);
            }
            UiAction::SubmitUserInput {
                request_id,
                answers,
            } => {
                self.dispatch_user_input_response(request_id, answers, cx);
            }
            UiAction::DismissUserInput { request_id } => {
                self.dismiss_user_input(request_id, cx);
            }
            UiAction::SubmitSecret {
                turn_item_id,
                secret,
            } => {
                self.submit_secret_value(turn_item_id, secret, window, cx);
            }
            UiAction::DeclineSecret { turn_item_id } => {
                self.decline_secret(turn_item_id, window, cx);
            }
            UiAction::ToggleSecretReveal { turn_item_id } => {
                self.toggle_secret_reveal(&turn_item_id, cx);
            }
            UiAction::ForkThread { run_id, title } => {
                self.fork_thread_with_title(run_id, title, cx);
            }
            UiAction::SetModel { instance_id, model } => {
                self.set_model_selection(
                    ModelSelection {
                        instance_id,
                        model,
                        options: None,
                    },
                    cx,
                );
            }
            UiAction::SetRuntimeMode(mode) => {
                self.set_runtime_mode(mode, cx);
            }
            UiAction::SetInteractionMode(mode) => {
                self.set_interaction_mode(mode, cx);
            }
            UiAction::EditQueuedRun { run_id, new_text } => {
                self.dispatch_queued_run_edit(run_id, new_text, cx);
            }
            UiAction::CancelQueuedRun { run_id } => {
                self.cancel_queued_run(run_id, cx);
            }
            UiAction::SteerQueuedRun { run_id } => {
                self.steer_queued_run(run_id, cx);
            }
            UiAction::ResumeQueue => {
                self.resume_queue(cx);
            }
            UiAction::ResumeThread => {
                self.resume_interrupted_thread(cx);
            }
            UiAction::ForceStopThread => {
                self.force_stop_thread(cx);
            }
            UiAction::AcceptMention(idx) => {
                self.accept_mention(idx, window, cx);
            }
            UiAction::ToggleShortcuts => {
                self.toggle_popover(ActivePopover::ShortcutsHelp, cx);
            }
            UiAction::OpenCommandPalette => {
                self.open_command_palette(cx);
            }
            UiAction::CloseModal => {
                self.close_modal_and_restore_focus(window, cx);
            }
            UiAction::SetPaletteQuery(query) => {
                self.state.set_palette_query(query);
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::MovePaletteSelection(delta) => {
                self.state.move_palette_selection(delta);
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::ExecutePaletteSelection => {
                if let Some(item) = self
                    .state
                    .palette_results
                    .get(self.state.palette_selected_index)
                    .cloned()
                {
                    self.execute_palette_action(item.candidate.action, window, cx);
                }
            }
            UiAction::OpenSettings(section) => {
                self.open_settings_section(section, cx);
            }
            UiAction::OpenProjects => {
                self.open_projects_modal(cx);
            }
            UiAction::OpenBoats => {
                self.open_boats_modal(cx);
            }
            UiAction::CreateProject {
                workspace_root,
                title,
            } => {
                self.create_project_workspace(workspace_root, title, cx);
            }
            UiAction::NewThread { project_id, title } => {
                self.create_new_thread(project_id, title, window, cx);
            }
            UiAction::ListVcsRefs { cwd } => {
                self.request_vcs_refs(cwd, cx);
            }
            UiAction::CreateWorktree {
                cwd,
                ref_name,
                new_ref_name,
            } => {
                self.create_worktree(cwd, ref_name, new_ref_name, cx);
            }
            UiAction::RemoveWorktree { cwd, path, force } => {
                self.remove_worktree(cwd, path, force, cx);
            }
            UiAction::SetSyncedPreference { key, value } => {
                self.set_synced_preference(&key, value, cx);
            }
            UiAction::SetSyncClientPreferences(enabled) => {
                self.state.set_sync_client_preferences(enabled);
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::RebindKeybinding { command, key } => {
                self.rebind_keybinding_command(&command, &key, cx);
            }
            UiAction::ResetKeybinding { command } => {
                self.reset_keybinding_command(&command, cx);
            }
            UiAction::PairDirectEnvironment {
                environment_id,
                label,
                http_base_url,
                token,
                ssh_host,
            } => {
                self.pair_direct_environment_action(
                    environment_id,
                    label,
                    http_base_url,
                    token,
                    ssh_host,
                    cx,
                );
            }
            UiAction::SwitchCloudAccount {
                account_id,
                email,
                display_name,
                relay_hosts,
            } => {
                self.switch_cloud_account_action(account_id, email, display_name, relay_hosts, cx);
            }
            UiAction::SignOutCloudAccount => {
                self.sign_out_cloud_account(cx);
            }
            UiAction::SwitchEnvironment { environment_id } => {
                self.switch_to_environment(&environment_id, cx);
            }
            UiAction::RevokeActiveEnvironment { reason } => {
                let env_id = self
                    .state
                    .catalog
                    .active_environment_id
                    .clone()
                    .or_else(|| self.state.environment.environment_id.clone());
                self.state.revoke_active_environment(reason.clone());
                self.state.close_modal();
                let _ = env_id;
                let _ = self
                    .transport_tx
                    .unbounded_send(TransportCommand::RevokeSession { reason });
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::WakeBoatMachine { machine_id } => {
                self.wake_boat_machine(machine_id, cx);
            }
            UiAction::SleepBoatMachine { machine_id } => {
                self.sleep_boat_machine(machine_id, cx);
            }
            UiAction::OpenBoatThread {
                machine_id,
                thread_id,
            } => {
                self.open_boat_thread(machine_id, thread_id, window, cx);
            }
            UiAction::ApplyDeepLink(url) => {
                self.apply_deep_link_url(&url, window, cx);
            }
            UiAction::CopyThreadDeepLink => {
                self.copy_thread_deep_link(cx);
            }
            UiAction::NavigateBack => {
                self.navigate_back(window, cx);
            }
            UiAction::NavigateForward => {
                self.navigate_forward(window, cx);
            }
            UiAction::ToggleSettledShelf => {
                self.state.show_settled_threads = !self.state.show_settled_threads;
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::SetNotificationMode(mode) => {
                self.state
                    .set_notification_mode(NotificationMode::parse(&mode));
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::SetWindowFocused(focused) => {
                self.state.window_focused = focused;
                self.publish_dom_state();
                cx.notify();
            }
            UiAction::SetScheduledTaskEnabled { task_id, enabled } => {
                self.set_scheduled_task_enabled(task_id, enabled, cx);
            }
            UiAction::RunScheduledTaskNow { task_id } => {
                self.run_scheduled_task_now(task_id, cx);
            }
            UiAction::DeleteScheduledTask { task_id } => {
                self.delete_scheduled_task(task_id, cx);
            }
        }
    }

    fn find_first_code_block(&self) -> Option<(String, String)> {
        let items = self
            .state
            .thread
            .as_ref()
            .map(|t| t.visible_timeline_items())
            .unwrap_or_default();
        for (idx, item) in items.iter().enumerate() {
            if item.item_type != "assistant_message" {
                continue;
            }
            let text = item.text.as_deref().unwrap_or("");
            for block in crate::markdown::parse_markdown(text) {
                if let crate::markdown::MarkdownBlock::CodeBlock { code, index, .. } = block {
                    return Some((format!("a-{idx}-code-{index}"), code));
                }
            }
        }
        None
    }

    fn handle_transport_event(&mut self, event: TransportEvent, cx: &mut Context<Self>) {
        match event {
            TransportEvent::Connecting => {
                self.boats_subscribed = false;
                self.scheduled_tasks_subscribed = false;
                if !self.state.connection.is_reconnecting() {
                    self.state.connection = ConnectionPhase::Connecting;
                }
            }
            TransportEvent::Pairing => {
                self.state.connection = ConnectionPhase::Pairing;
                self.state.error_banner = None;
            }
            TransportEvent::SessionUpdated(session) => {
                self.state.apply_session(session);
            }
            TransportEvent::EnvironmentInfo(info) => {
                let env_id = info.environment_id.clone();
                self.state.apply_environment(info);
                let active_url = self.state.active_server_url.clone();
                self.state
                    .ensure_active_catalog_entry(&active_url, env_id.as_deref());
            }
            TransportEvent::ServerConfigLoaded(snapshot) => {
                let env_id = snapshot.environment.environment_id.clone();
                self.state.apply_server_config_snapshot(*snapshot);
                let active_url = self.state.active_server_url.clone();
                self.state
                    .ensure_active_catalog_entry(&active_url, env_id.as_deref());
                if self.state.active_modal == ActiveModal::CommandPalette {
                    self.state.refresh_palette_results();
                }
            }
            TransportEvent::ServerConfigEvent(item) => {
                self.state.apply_server_config_event(item);
                if self.state.active_modal == ActiveModal::CommandPalette {
                    self.state.refresh_palette_results();
                }
            }
            TransportEvent::Live => {
                self.state.mark_live();
                self.state.route_verification_error = None;
                if self.state.workspace_view == WorkspaceView::Boats {
                    self.ensure_boats_subscribed();
                }
                if self.state.active_modal == ActiveModal::Settings(SettingsSection::Automations) {
                    self.ensure_scheduled_tasks_subscribed();
                }
            }
            TransportEvent::Disconnected {
                attempt,
                reason,
                offline,
            } => {
                self.state.mark_disconnected(attempt, reason, offline);
            }
            TransportEvent::Revoked { reason } => {
                self.state.mark_revoked(reason);
            }
            TransportEvent::IncompatibleProtocol {
                message,
                required_version,
            } => {
                self.state
                    .mark_incompatible_protocol(message, required_version);
            }
            TransportEvent::ShellItem(item) => {
                if let Some(auto_select_id) = self.state.apply_shell_item(item) {
                    let after = self.state.selected_thread_cursor();
                    let _ = self
                        .transport_tx
                        .unbounded_send(TransportCommand::SelectThread {
                            thread_id: auto_select_id,
                            after_sequence: after,
                        });
                }
                let thread_snapshots: Vec<(String, String, bool)> = self
                    .state
                    .shell
                    .threads
                    .iter()
                    .filter(|t| t.deleted_at.is_none())
                    .map(|t| {
                        let running = self
                            .state
                            .thread_cache
                            .get(&t.id)
                            .and_then(|ts| ts.active_run())
                            .is_some();
                        (t.id.clone(), t.title.clone(), running)
                    })
                    .collect();
                for (tid, title, running) in thread_snapshots {
                    self.state
                        .observe_background_thread_update(&tid, &title, running);
                }
                self.try_consume_pending_deep_link(cx);
                if self.state.active_modal == ActiveModal::CommandPalette {
                    self.state.refresh_palette_results();
                }
            }
            TransportEvent::ThreadSelected(thread_id) => {
                if self.state.select_thread(thread_id) {
                    self.last_item_count = 0;
                    self.last_text_len = 0;
                }
            }
            TransportEvent::ThreadItem { thread_id, item } => {
                self.state.apply_thread_item(&thread_id, item);
                let items = self
                    .state
                    .thread
                    .as_ref()
                    .map(|t| t.visible_timeline_items())
                    .unwrap_or_default();
                let total_len: usize = items
                    .iter()
                    .map(|m| m.text.as_deref().map_or(0, str::len))
                    .sum();
                if items.len() != self.last_item_count || total_len != self.last_text_len {
                    self.last_item_count = items.len();
                    self.last_text_len = total_len;
                    if self.state.scroll_anchored_to_bottom {
                        self.pending_scroll_to_bottom = true;
                    }
                }
            }
            TransportEvent::TurnItemLoaded { thread_id, item } => {
                self.state.apply_loaded_turn_item(&thread_id, *item);
            }
            TransportEvent::TurnItemLoadFailed {
                thread_id,
                item_id,
                message,
            } => {
                if self.state.selected_thread_id.as_deref() == Some(thread_id.as_str()) {
                    self.state.loading_turn_items.remove(&item_id);
                    if self.recorded_diff_target.as_ref().is_some_and(|target| {
                        target.scope.thread_id == thread_id && target.item_id == item_id
                    }) {
                        self.recorded_diff_error = Some(message);
                    }
                }
            }
            TransportEvent::OlderHistoryLoaded {
                thread_id,
                projection,
                history_cursor,
                has_more_history,
            } => {
                self.state.apply_older_history(
                    &thread_id,
                    *projection,
                    history_cursor,
                    has_more_history,
                );
            }
            TransportEvent::ProjectSearchResults { query_id, entries } => {
                self.state.apply_project_search_results(query_id, entries);
            }
            TransportEvent::AttachmentUploadUrlReady { .. } => {}
            TransportEvent::AttachmentUploaded {
                local_id,
                attachment,
            } => {
                self.state.apply_attachment_uploaded(&local_id, attachment);
            }
            TransportEvent::AttachmentUploadFailed { local_id, message } => {
                self.state.apply_attachment_failed(&local_id, message);
            }
            TransportEvent::AttachmentDeleted { .. } => {}
            TransportEvent::SecretRequestAnswered {
                thread_id,
                turn_item_id,
                saved,
            } => {
                self.state
                    .apply_secret_answered(&thread_id, &turn_item_id, saved);
            }
            TransportEvent::SecretRequestFailed {
                turn_item_id,
                message,
                ..
            } => {
                self.state.apply_secret_failed(&turn_item_id, message);
            }
            TransportEvent::CommandAccepted {
                command_id,
                receipt,
            } => {
                self.state.record_command_accepted(&command_id, &receipt);
            }
            TransportEvent::CommandFailed {
                command_id,
                failure,
            } => {
                self.state.record_command_failed(&command_id, &failure);
            }
            TransportEvent::PairingFailed { message } => {
                self.state.error_banner = Some(message);
            }
            TransportEvent::RouteVerificationFailed { message } => {
                self.state.route_verification_error = Some(message.clone());
                self.state.error_banner = Some(message);
            }
            TransportEvent::KeybindingsUpdated(rules) => {
                self.state.keymap.apply_server_rules(&rules);
                self.state.persist_preferences();
            }
            TransportEvent::ClientPreferencesSynced { revision, values } => {
                self.state.apply_server_preferences(revision, &values);
            }
            TransportEvent::VcsRefsLoaded {
                cwd,
                refs,
                worktrees,
            } => {
                self.state.apply_vcs_refs(cwd, refs, worktrees);
                if self.state.active_modal == ActiveModal::CommandPalette {
                    self.state.refresh_palette_results();
                }
            }
            TransportEvent::WorktreeCreated { cwd, worktree } => {
                self.state.apply_worktree_created(cwd, worktree);
            }
            TransportEvent::WorktreeRemoved { cwd, path } => {
                self.state.apply_worktree_removed(cwd, path);
            }
            TransportEvent::WorktreeError { cwd, message } => {
                self.state.apply_worktree_error(cwd, message);
            }
            TransportEvent::BoatEvent(ev) => {
                self.state.apply_boat_event(ev);
            }
            TransportEvent::BoatInvokeResult { command, .. } => {
                self.state.status_toast = Some(format!("Boat {command} completed"));
            }
            TransportEvent::BoatInvokeFailed { message, .. } => {
                self.state.boats_waking_machine_id = None;
                self.state.boats_error = Some(message.clone());
                self.state.error_banner = Some(message);
            }
            TransportEvent::ScheduledTaskEvent(ev) => {
                self.state.apply_scheduled_task_event(ev);
            }
            TransportEvent::ProviderAuthUpdated { message, .. } => {
                self.state.status_toast = Some(message);
            }
        }

        self.sync_composer_theme_and_labels(cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        self.state.set_theme(theme);
        self.sync_composer_theme_and_labels(cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub fn set_locale(&mut self, locale: Locale, cx: &mut Context<Self>) {
        self.state.set_locale(locale);
        self.state.active_popover = ActivePopover::None;
        self.sync_composer_theme_and_labels(cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub fn toggle_popover(&mut self, target: ActivePopover, cx: &mut Context<Self>) {
        self.state.active_popover = if self.state.active_popover == target {
            ActivePopover::None
        } else {
            target
        };
        self.publish_dom_state();
        cx.notify();
    }

    pub fn close_overlays(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.state.active_modal != ActiveModal::None {
            self.state.close_modal();
            changed = true;
        }
        if self.state.active_popover != ActivePopover::None {
            self.state.active_popover = ActivePopover::None;
            changed = true;
        }
        if self.state.mention_query.is_some() {
            self.state.mention_query = None;
            self.state.mention_results.clear();
            changed = true;
        }
        if self.state.editing_queued_run_id.is_some() {
            self.state.editing_queued_run_id = None;
            changed = true;
        }
        if self.state.transcript_selection.is_some() {
            self.state.transcript_selection = None;
            changed = true;
        }
        if changed {
            self.publish_dom_state();
            cx.notify();
        }
    }

    pub(crate) fn select_thread(
        &mut self,
        thread_id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.select_thread(thread_id.clone()) {
            self.last_item_count = 0;
            self.last_text_len = 0;
            self.active_secret_field_index = 0;
            self.secret_input.update(cx, |s, cx| s.clear(window, cx));
            // Restore persisted draft & caret for the newly selected thread.
            if let Some(stored) = self.state.persisted.draft_for(&thread_id).cloned() {
                self.composer.update(cx, |c, cx| {
                    c.set_text_and_caret(stored.text, stored.caret_utf16, window, cx);
                });
            } else {
                self.composer.update(cx, |c, cx| c.clear(window, cx));
            }
            let after_sequence = self.state.selected_thread_cursor();
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::SelectThread {
                    thread_id,
                    after_sequence,
                });
            self.sync_composer_theme_and_labels(cx);
            self.publish_dom_state();
            cx.notify();
        }
    }

    fn submit_message(
        &mut self,
        raw_text: String,
        explicit_mode: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = raw_text.trim();
        let ready_attachments = self.state.ready_attachments();
        if trimmed.is_empty() && ready_attachments.is_empty() {
            return;
        }
        if !self.state.can_send() {
            if self.state.is_read_only() {
                self.state.error_banner =
                    Some(self.state.locale.strings().read_only_error.to_owned());
                self.publish_dom_state();
                cx.notify();
            }
            return;
        }
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };

        // If editing a queued run, dispatch `queued-run.edit` instead of sending a new turn.
        if let Some(edit_run_id) = self.state.editing_queued_run_id.take() {
            let text = trimmed.to_owned();
            self.composer.update(cx, |c, cx| c.clear(window, cx));
            self.dispatch_queued_run_edit(edit_run_id, text, cx);
            return;
        }

        let dispatch_mode = match (explicit_mode, self.state.active_run_id()) {
            (Some("steer"), Some(active_id)) => DispatchMode::SteerActive {
                target_run_id: active_id.to_owned(),
            },
            (Some("queue"), _) => DispatchMode::QueueAfterActive,
            (None, Some(_)) => DispatchMode::QueueAfterActive,
            _ => DispatchMode::StartImmediately,
        };

        let command_id = generate_id("cmd");
        let message_id = generate_id("msg");
        let text = trimmed.to_owned();
        let model_selection = self.state.active_model_selection();

        self.state.pending_dispatch = Some(PendingMessageDispatch {
            command_id: command_id.clone(),
            thread_id: thread_id.clone(),
            message_id: message_id.clone(),
            text: text.clone(),
            sent_on_wire: true,
        });
        self.state.error_banner = None;
        self.state.pending_attachments.clear();
        self.state.mention_query = None;
        self.state.mention_results.clear();
        self.state.scroll_anchored_to_bottom = true;
        self.state.clear_draft(&thread_id);
        self.composer.update(cx, |composer, cx| {
            composer.clear(window, cx);
        });
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::SendMessageFull {
                command_id,
                thread_id,
                message_id,
                text,
                attachments: ready_attachments,
                model_selection,
                dispatch_mode,
                manual_continuation_of_run_id: None,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn dispatch_queued_run_edit(&mut self, run_id: String, text: String, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let command_id = generate_id("qedit");
        let payload = build_queued_run_edit_command(&command_id, &thread_id, &run_id, &text, None);
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn cancel_queued_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        if self.state.editing_queued_run_id.as_deref() == Some(run_id.as_str()) {
            self.state.editing_queued_run_id = None;
        }
        let command_id = generate_id("qcancel");
        let payload = build_queued_run_cancel_command(&command_id, &thread_id, &run_id);
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn steer_queued_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let command_id = generate_id("qsteer");
        let payload = if let Some(active_id) = self.state.active_run_id() {
            build_queued_promote_to_steer_command(&command_id, &thread_id, &run_id, active_id)
        } else {
            build_queued_run_start_command(&command_id, &thread_id, &run_id)
        };
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn resume_queue(&mut self, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let command_id = generate_id("qresume");
        let payload = build_queue_resume_command(&command_id, &thread_id);
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn resume_interrupted_thread(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_send() {
            return;
        }
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        if self
            .state
            .thread
            .as_ref()
            .is_some_and(|t| t.is_queue_held())
        {
            self.resume_queue(cx);
            return;
        }
        let Some(resumable_id) = self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.resumable_run())
            .map(|r| r.id.clone())
        else {
            return;
        };
        let command_id = generate_id("resume");
        let message_id = generate_id("msg");
        let model_selection = self.state.active_model_selection();
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::SendMessageFull {
                command_id,
                thread_id,
                message_id,
                text: "Continue from where you stopped.".to_owned(),
                attachments: Vec::new(),
                model_selection,
                dispatch_mode: DispatchMode::StartImmediately,
                manual_continuation_of_run_id: Some(resumable_id),
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn stop_active_run(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_operate() || !self.state.connection.is_live() {
            return;
        }
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let active_run_id = self.state.active_run_id().map(ToOwned::to_owned);
        if active_run_id.is_none() {
            return;
        }
        self.state.stop_in_flight = true;
        let command_id = generate_id("stop");
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::StopThread {
                command_id,
                thread_id,
                active_run_id,
                supports_thread_stop: self.state.environment.supports_thread_stop,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn force_stop_thread(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_operate() || !self.state.connection.is_live() {
            return;
        }
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let run_id = self.state.active_run_id().map(ToOwned::to_owned);
        self.state.stop_in_flight = true;
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::ForceStopThread { thread_id, run_id });
        self.publish_dom_state();
        cx.notify();
    }

    pub fn fork_thread(&mut self, source_run_id: Option<String>, cx: &mut Context<Self>) {
        self.fork_thread_with_title(source_run_id, None, cx);
    }

    fn fork_thread_with_title(
        &mut self,
        source_run_id: Option<String>,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.state.can_operate() || !self.state.connection.is_live() {
            return;
        }
        let Some(source_thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let target_thread_id = generate_id("thread");
        let command_id = generate_id("fork");
        let default_title = title.or_else(|| {
            let base = self.state.active_thread_title();
            Some(format!("{base} (fork)"))
        });
        let payload = build_thread_fork_command(
            &command_id,
            &source_thread_id,
            &target_thread_id,
            source_run_id.as_deref(),
            default_title.as_deref(),
            "web",
        );
        self.state.pending_fork_target_id = Some(target_thread_id);
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn set_model_selection(&mut self, selection: ModelSelection, cx: &mut Context<Self>) {
        self.state.persisted.selected_model = Some(selection.clone());
        self.state.persist_preferences();
        self.state.active_popover = ActivePopover::None;
        if self.state.can_operate()
            && self.state.connection.is_live()
            && let Some(thread_id) = self.state.selected_thread_id.clone()
        {
            let command_id = generate_id("model");
            let payload =
                build_thread_model_selection_set_command(&command_id, &thread_id, &selection);
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::DispatchCommand {
                    command_id,
                    payload,
                });
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn set_runtime_mode(&mut self, mode: String, cx: &mut Context<Self>) {
        self.state.persisted.runtime_mode = Some(mode.clone());
        self.state.persist_preferences();
        self.state.active_popover = ActivePopover::None;
        if self.state.can_operate()
            && self.state.connection.is_live()
            && let Some(thread_id) = self.state.selected_thread_id.clone()
        {
            let command_id = generate_id("rtmode");
            let payload = build_thread_runtime_mode_set_command(&command_id, &thread_id, &mode);
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::DispatchCommand {
                    command_id,
                    payload,
                });
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn set_interaction_mode(&mut self, mode: String, cx: &mut Context<Self>) {
        self.state.persisted.interaction_mode = Some(mode.clone());
        self.state.persist_preferences();
        if self.state.can_operate()
            && self.state.connection.is_live()
            && let Some(thread_id) = self.state.selected_thread_id.clone()
        {
            let command_id = generate_id("imode");
            let payload = build_thread_interaction_mode_set_command(&command_id, &thread_id, &mode);
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::DispatchCommand {
                    command_id,
                    payload,
                });
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn start_attachment_upload(
        &mut self,
        name: String,
        mime_type: String,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        let local_id = generate_id("att");
        let size_bytes = bytes.len() as u64;
        self.state.pending_attachments.push(PendingAttachment {
            local_id: local_id.clone(),
            name: name.clone(),
            mime_type: mime_type.clone(),
            size_bytes,
            status: AttachmentUploadStatus::Uploading,
        });
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::UploadAttachment {
                local_id,
                name,
                mime_type,
                bytes,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn remove_attachment(&mut self, local_id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self
            .state
            .pending_attachments
            .iter()
            .position(|a| a.local_id == local_id)
        {
            let removed = self.state.pending_attachments.remove(pos);
            if let AttachmentUploadStatus::Ready(att) = removed.status {
                let _ = self
                    .transport_tx
                    .unbounded_send(TransportCommand::DeleteAttachment {
                        attachment_id: att.id,
                    });
            }
            self.publish_dom_state();
            cx.notify();
        }
    }

    fn pick_attachment(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_operate() || !self.state.connection.is_live() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Ok(path) = std::env::var("SAIL_ATTACH_FILE_PATH")
                && !path.is_empty()
                && let Ok(bytes) = std::fs::read(&path)
            {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("attachment.bin")
                    .to_owned();
                let mime = guess_mime_type(&name);
                self.start_attachment_upload(name, mime, bytes, cx);
                return;
            }
            let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Select a file to attach".into()),
            });
            cx.spawn(async move |this: WeakEntity<Self>, cx| {
                if let Ok(Ok(Some(paths))) = receiver.await
                    && let Some(path) = paths.into_iter().next()
                    && let Ok(bytes) = std::fs::read(&path)
                {
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("attachment.bin")
                        .to_owned();
                    let mime = guess_mime_type(&name);
                    let _ = this.update(cx, |app, cx| {
                        app.start_attachment_upload(name, mime, bytes, cx);
                    });
                }
            })
            .detach();
        }
        #[cfg(target_arch = "wasm32")]
        {
            let ui_tx = self.ui_tx.clone();
            crate::web::open_browser_file_picker(ui_tx);
            let _ = cx;
        }
    }

    pub fn toggle_work_group(&mut self, group_key: String, cx: &mut Context<Self>) {
        if !self.state.expanded_work_groups.remove(&group_key) {
            self.state.expanded_work_groups.insert(group_key);
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub fn toggle_item_expanded(
        &mut self,
        item_id: String,
        needs_load: bool,
        cx: &mut Context<Self>,
    ) {
        if self.state.expanded_items.contains(&item_id) {
            self.state.expanded_items.remove(&item_id);
        } else {
            self.state.expanded_items.insert(item_id.clone());
            if needs_load {
                self.request_turn_item_load(item_id, cx);
                return;
            }
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub fn request_turn_item_load(&mut self, item_id: String, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        if self.state.loading_turn_items.insert(item_id.clone()) {
            if self
                .transport_tx
                .unbounded_send(TransportCommand::LoadTurnItem {
                    thread_id,
                    item_id: item_id.clone(),
                })
                .is_err()
            {
                self.state.loading_turn_items.remove(&item_id);
            }
            cx.notify();
        }
    }

    fn load_older_history(&mut self, cx: &mut Context<Self>) {
        if self.state.loading_older_history {
            return;
        }
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let Some(cursor) = self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.history_cursor.clone())
        else {
            return;
        };
        self.state.loading_older_history = true;
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::LoadOlderHistory {
                thread_id,
                before_cursor: cursor,
            });
        self.publish_dom_state();
        cx.notify();
    }

    pub fn toggle_code_wrap(&mut self, block_key: String, cx: &mut Context<Self>) {
        if !self.state.wrapped_code_blocks.remove(&block_key) {
            self.state.wrapped_code_blocks.insert(block_key);
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub fn copy_text_to_clipboard(
        &mut self,
        text: String,
        code_block_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        write_clipboard_text(text.clone(), cx);
        #[cfg(target_arch = "wasm32")]
        crate::web::copy_text_to_browser_clipboard(&text);
        self.state.copied_code_block = code_block_key;
        self.state.status_toast = Some(self.state.locale.strings().copied.to_owned());
        self.publish_dom_state();
        cx.notify();
    }

    pub fn toggle_transcript_selection(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.state.transcript_selection
            == Some(TranscriptSelection {
                anchor_index: index,
                focus_index: index,
            })
        {
            self.state.transcript_selection = None;
        } else {
            self.state.transcript_selection = Some(TranscriptSelection {
                anchor_index: index,
                focus_index: index,
            });
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub fn extend_transcript_selection(&mut self, index: usize, cx: &mut Context<Self>) {
        let anchor = self
            .state
            .transcript_selection
            .map_or(index, |sel| sel.anchor_index);
        self.state.transcript_selection = Some(TranscriptSelection {
            anchor_index: anchor,
            focus_index: index,
        });
        self.publish_dom_state();
        cx.notify();
    }

    fn copy_selected_transcript(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.state.transcript_selection else {
            return;
        };
        let items = self
            .state
            .thread
            .as_ref()
            .map(|t| t.visible_timeline_items())
            .unwrap_or_default();
        let text = sel.selected_plain_text(&items);
        if !text.is_empty() {
            self.copy_text_to_clipboard(text, None, cx);
        }
    }

    fn respond_approval(&mut self, request_id: String, decision: &str, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let command_id = generate_id("approve");
        let payload = build_runtime_request_respond_command(
            &command_id,
            &thread_id,
            &request_id,
            Some(decision),
            None,
            None,
        );
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn select_user_input_option(
        &mut self,
        request_id: String,
        question_id: String,
        option_val: String,
        multi_select: bool,
        cx: &mut Context<Self>,
    ) {
        let draft = self.state.user_input_drafts.entry(request_id).or_default();
        let selected = draft.selected_options.entry(question_id).or_default();
        if multi_select {
            if let Some(pos) = selected.iter().position(|v| v == &option_val) {
                selected.remove(pos);
            } else {
                selected.push(option_val);
            }
        } else {
            selected.clear();
            selected.push(option_val);
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn handle_quick_option_key(&mut self, one_based_idx: usize, cx: &mut Context<Self>) {
        let pending_item = self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.pending_user_inputs().into_iter().next())
            .cloned();
        let Some(item) = pending_item else {
            return;
        };
        let request_id = item.request_id.clone().unwrap_or_else(|| item.id.clone());
        let step = self
            .state
            .user_input_drafts
            .get(&request_id)
            .map_or(0, |d| d.step_index);
        let Some(question) = item.questions.get(step) else {
            return;
        };
        let Some(option) = question.options.get(one_based_idx.saturating_sub(1)) else {
            return;
        };
        let val = option.value.clone().unwrap_or_else(|| option.label.clone());
        self.select_user_input_option(
            request_id,
            question.id.clone(),
            val,
            question.multi_select,
            cx,
        );
    }

    fn submit_current_custom_answer(
        &mut self,
        text: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = text.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let pending_item = self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.pending_user_inputs().into_iter().next())
            .cloned();
        let Some(item) = pending_item else {
            return;
        };
        let request_id = item.request_id.clone().unwrap_or_else(|| item.id.clone());
        let draft = self
            .state
            .user_input_drafts
            .entry(request_id.clone())
            .or_default();
        if let Some(q) = item.questions.get(draft.step_index) {
            draft.custom_answers.insert(q.id.clone(), trimmed);
            if draft.step_index + 1 < item.questions.len() {
                let next_step = draft.step_index + 1;
                self.step_user_input(&item, next_step, window, cx);
                return;
            }
            self.custom_answer_input
                .update(cx, |c, cx| c.clear(window, cx));
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn step_user_input(
        &mut self,
        item: &TurnItem,
        next_step: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let request_id = item.request_id.clone().unwrap_or_else(|| item.id.clone());
        let live_text = self.custom_answer_input.read(cx).text().trim().to_owned();
        let total = item.questions.len().max(1);
        let target_step = next_step.min(total - 1);
        let next_prefill = {
            let draft = self.state.user_input_drafts.entry(request_id).or_default();
            if let Some(cur_q) = item.questions.get(draft.step_index) {
                if live_text.is_empty() {
                    draft.custom_answers.remove(&cur_q.id);
                } else {
                    draft.custom_answers.insert(cur_q.id.clone(), live_text);
                }
            }
            draft.step_index = target_step;
            item.questions.get(target_step).and_then(|q| {
                draft
                    .custom_answers
                    .get(&q.id)
                    .cloned()
                    .or_else(|| q.initial_answer.clone())
            })
        };
        if let Some(prefill) = next_prefill.filter(|s| !s.is_empty()) {
            let caret = prefill.encode_utf16().count();
            self.custom_answer_input
                .update(cx, |c, cx| c.set_text_and_caret(prefill, caret, window, cx));
        } else {
            self.custom_answer_input
                .update(cx, |c, cx| c.clear(window, cx));
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn submit_pending_user_input(
        &mut self,
        item: &TurnItem,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let request_id = item.request_id.clone().unwrap_or_else(|| item.id.clone());
        let custom_live = self.custom_answer_input.read(cx).text().trim().to_owned();
        let draft = self
            .state
            .user_input_drafts
            .entry(request_id.clone())
            .or_default();
        if !custom_live.is_empty()
            && let Some(q) = item.questions.get(draft.step_index)
        {
            draft.custom_answers.insert(q.id.clone(), custom_live);
        }
        let mut answers_map = serde_json::Map::new();
        for q in &item.questions {
            if let Some(custom) = draft.custom_answers.get(&q.id).filter(|s| !s.is_empty()) {
                answers_map.insert(q.id.clone(), json!(custom));
            } else if let Some(opts) = draft.selected_options.get(&q.id) {
                if q.multi_select {
                    answers_map.insert(q.id.clone(), json!(opts));
                } else if let Some(first) = opts.first() {
                    answers_map.insert(q.id.clone(), json!(first));
                }
            } else if let Some(initial) =
                q.initial_answer.as_deref().filter(|s| !s.trim().is_empty())
            {
                answers_map.insert(q.id.clone(), json!(initial.trim()));
            }
        }
        self.custom_answer_input
            .update(cx, |c, cx| c.clear(window, cx));
        self.state.user_input_drafts.remove(&request_id);
        self.dispatch_user_input_response(request_id, Value::Object(answers_map), cx);
    }

    fn dispatch_user_input_response(
        &mut self,
        request_id: String,
        answers: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let command_id = generate_id("uinput");
        let payload = build_runtime_request_respond_command(
            &command_id,
            &thread_id,
            &request_id,
            None,
            None,
            Some(&answers),
        );
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn dismiss_user_input(&mut self, request_id: String, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        self.state.user_input_drafts.remove(&request_id);
        let command_id = generate_id("udismiss");
        let payload = build_user_input_dismiss_command(&command_id, &thread_id, &request_id);
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn toggle_secret_reveal(&mut self, turn_item_id: &str, cx: &mut Context<Self>) {
        let draft = self
            .state
            .secret_drafts
            .entry(turn_item_id.to_owned())
            .or_default();
        draft.revealed = !draft.revealed;
        let masked = !draft.revealed;
        self.secret_input
            .update(cx, |c, cx| c.set_masked(masked, cx));
        cx.notify();
    }

    fn select_secret_field(
        &mut self,
        turn_item_id: &str,
        fields: &[crate::wire::SecretRequestField],
        target_index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if fields.is_empty() {
            return;
        }
        let target_index = target_index.min(fields.len() - 1);
        let mut live_val = self.secret_input.read(cx).text().to_owned();
        let (next_val, next_masked, next_placeholder, next_label) = {
            let draft = self
                .state
                .secret_drafts
                .entry(turn_item_id.to_owned())
                .or_default();
            if let Some(prev_field) = fields.get(self.active_secret_field_index) {
                if live_val.is_empty() {
                    if let Some(mut old) = draft.field_values.remove(&prev_field.name) {
                        crate::wire::zeroize_string(&mut old);
                    }
                } else if let Some(mut old) = draft
                    .field_values
                    .insert(prev_field.name.clone(), std::mem::take(&mut live_val))
                {
                    crate::wire::zeroize_string(&mut old);
                }
            }
            crate::wire::zeroize_string(&mut live_val);
            self.active_secret_field_index = target_index;
            let next_field = &fields[target_index];
            let val = draft
                .field_values
                .get(&next_field.name)
                .cloned()
                .unwrap_or_default();
            let masked = !draft.revealed && next_field.secret.unwrap_or(true);
            let label = if next_field.label.is_empty() {
                next_field.name.clone()
            } else {
                next_field.label.clone()
            };
            let placeholder = next_field
                .placeholder
                .clone()
                .unwrap_or_else(|| label.clone());
            (val, masked, placeholder, label)
        };
        let caret = next_val.encode_utf16().count();
        self.secret_input.update(cx, |c, cx| {
            c.set_masked(next_masked, cx);
            c.set_placeholder_and_label(next_placeholder, next_label, cx);
            c.set_text_and_caret(next_val, caret, window, cx);
        });
        cx.notify();
    }

    fn submit_active_secret(&mut self, window: &Window, cx: &mut Context<Self>) {
        let pending_item = self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.pending_secret_requests().into_iter().next())
            .cloned();
        let Some(item) = pending_item else {
            return;
        };
        let mut live_val = self.secret_input.read(cx).text().to_owned();
        if item.fields.is_empty() {
            if live_val.trim().is_empty() {
                crate::wire::zeroize_string(&mut live_val);
                return;
            }
            self.submit_secret_value(item.id, live_val, window, cx);
        } else {
            let mut values = {
                let draft = self.state.secret_drafts.entry(item.id.clone()).or_default();
                let field_idx = self
                    .active_secret_field_index
                    .min(item.fields.len().saturating_sub(1));
                if let Some(field) = item.fields.get(field_idx)
                    && !live_val.trim().is_empty()
                    && let Some(mut old) = draft
                        .field_values
                        .insert(field.name.clone(), std::mem::take(&mut live_val))
                {
                    crate::wire::zeroize_string(&mut old);
                }
                crate::wire::zeroize_string(&mut live_val);
                let taken = std::mem::take(&mut draft.field_values);
                if taken.is_empty() {
                    return;
                }
                // Immediately zeroize any remaining draft buffers so failed/disconnected submits
                // never retain plaintext secrets in memory.
                draft.clear_and_zero();
                draft.submitting = true;
                taken
            };
            self.active_secret_field_index = 0;
            self.secret_input.update(cx, |c, cx| c.clear(window, cx));
            let Some(thread_id) = self.state.selected_thread_id.clone() else {
                for v in values.values_mut() {
                    crate::wire::zeroize_string(v);
                }
                values.clear();
                if let Some(draft) = self.state.secret_drafts.get_mut(&item.id) {
                    draft.submitting = false;
                }
                return;
            };
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::AnswerSecretRequest {
                    thread_id,
                    turn_item_id: item.id,
                    answer: SecretAnswer::SaveFields { values },
                });
            self.publish_dom_state();
            cx.notify();
        }
    }

    fn submit_secret_value(
        &mut self,
        turn_item_id: String,
        mut secret: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Clear & zero UI input and any in-memory draft immediately before dispatching.
        self.secret_input.update(cx, |c, cx| c.clear(window, cx));
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            crate::wire::zeroize_string(&mut secret);
            return;
        };
        let draft = self
            .state
            .secret_drafts
            .entry(turn_item_id.clone())
            .or_default();
        draft.clear_and_zero();
        draft.submitting = true;
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::AnswerSecretRequest {
                thread_id,
                turn_item_id,
                answer: SecretAnswer::SaveSingle { secret },
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn decline_secret(&mut self, turn_item_id: String, window: &Window, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        if let Some(mut draft) = self.state.secret_drafts.remove(&turn_item_id) {
            draft.clear_and_zero();
        }
        self.active_secret_field_index = 0;
        self.secret_input.update(cx, |c, cx| c.clear(window, cx));
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::AnswerSecretRequest {
                thread_id,
                turn_item_id,
                answer: SecretAnswer::Decline,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn on_transcript_scroll(&mut self, event: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        let delta_y = f32::from(event.delta.pixel_delta(px(24.)).y);
        let offset_y = f32::from(self.transcript_scroll.offset().y);
        let max_y = f32::from(self.transcript_scroll.max_offset().y).max(0.0);
        let scrolled_from_top = (-offset_y - delta_y).clamp(0.0, max_y);
        let at_bottom = max_y <= 4.0 || scrolled_from_top >= max_y - 36.0;
        let next_anchored = if delta_y > 0.5 { false } else { at_bottom };
        if !next_anchored {
            self.pending_scroll_to_bottom = false;
        }
        if self.state.scroll_anchored_to_bottom != next_anchored {
            self.state.scroll_anchored_to_bottom = next_anchored;
            self.publish_scroll_dom_state();
            cx.notify();
        }
    }

    fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.state.scroll_anchored_to_bottom = true;
        self.pending_scroll_to_bottom = true;
        self.publish_dom_state();
        cx.notify();
    }

    fn submit_credential(&mut self, raw: String, window: &Window, cx: &mut Context<Self>) {
        let credential = raw.trim().to_owned();
        if credential.is_empty() {
            return;
        }
        self.credential_input.update(cx, |input, cx| {
            input.clear(window, cx);
        });
        self.state.error_banner = None;
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::SubmitCredential { credential });
        self.publish_dom_state();
        cx.notify();
    }

    fn retry_now(&mut self, cx: &mut Context<Self>) {
        let _ = self.transport_tx.unbounded_send(TransportCommand::RetryNow);
        self.publish_dom_state();
        cx.notify();
    }

    pub fn fallback_url(&self, feature: Option<&str>) -> Option<Url> {
        let base = self.incumbent_base.as_ref()?;
        incumbent_fallback_url(
            base,
            self.state
                .environment
                .environment_id
                .as_deref()
                .or(self.config.environment_id.as_deref()),
            self.state.selected_thread_id.as_deref(),
            feature,
        )
    }

    pub(crate) fn open_incumbent(&mut self, feature: Option<&str>, cx: &mut Context<Self>) {
        let Some(url) = self.fallback_url(feature) else {
            self.state.error_banner = Some("No incumbent Sail URL is configured.".to_owned());
            cx.notify();
            return;
        };
        if let Err(error) = open_incumbent_url(&url) {
            self.state.error_banner = Some(format!("Could not open incumbent Sail: {error}"));
        } else {
            self.state.fallback_notice = Some(format!("Opened in Sail: {}", url.as_str()));
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn publish_scroll_dom_state(&self) {
        #[cfg(target_arch = "wasm32")]
        {
            let scroll_y = (-f32::from(self.transcript_scroll.offset().y)).max(0.0);
            let scroll_max_y = f32::from(self.transcript_scroll.max_offset().y).max(0.0);
            crate::web::attribute(
                "scroll-anchored",
                if self.state.scroll_anchored_to_bottom {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute("scroll-y", &format!("{scroll_y:.0}"));
            crate::web::attribute("scroll-max-y", &format!("{scroll_max_y:.0}"));
        }
    }

    pub(crate) fn publish_dom_state(&self) {
        let messages = self
            .state
            .thread
            .as_ref()
            .map(|t| t.ordered_messages())
            .unwrap_or_default();
        let timeline_count = self
            .state
            .thread
            .as_ref()
            .map_or(0, |t| t.visible_timeline_items().len());
        let thread_seq = self.state.thread.as_ref().map_or(0, |t| t.sequence);
        let run_status = self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.latest_run_status())
            .unwrap_or("idle");
        let queued_count = self
            .state
            .thread
            .as_ref()
            .map_or(0, |t| t.queued_runs().len());
        let pending_approvals = self
            .state
            .thread
            .as_ref()
            .map_or(0, |t| t.pending_approvals().len());
        let pending_questions = self
            .state
            .thread
            .as_ref()
            .map_or(0, |t| t.pending_user_inputs().len());
        let pending_secrets = self
            .state
            .thread
            .as_ref()
            .map_or(0, |t| t.pending_secret_requests().len());
        let has_more_history = self
            .state
            .thread
            .as_ref()
            .is_some_and(|t| t.has_more_history);
        let user_messages = messages.iter().filter(|m| m.role == "user").count();
        let assistant_messages = messages.iter().filter(|m| m.role != "user").count();
        let assistant_chars: usize = messages
            .iter()
            .filter(|m| m.role != "user")
            .map(|m| m.text.len())
            .sum();
        let last_assistant = messages
            .iter()
            .rev()
            .find(|m| m.role != "user")
            .map(|m| m.text.as_str())
            .unwrap_or("");
        let env_id = self
            .state
            .environment
            .environment_id
            .as_deref()
            .or(self.config.environment_id.as_deref())
            .unwrap_or("");
        let fallback_url = self.fallback_url(None);
        let active_model = self
            .state
            .active_model_selection()
            .map(|m| format!("{}:{}", m.instance_id, m.model))
            .unwrap_or_default();
        let runtime_mode = self.state.active_runtime_mode();
        let interaction_mode = self.state.active_interaction_mode();
        let modal_slug = match self.state.active_modal {
            ActiveModal::None => "none",
            ActiveModal::CommandPalette => "command-palette",
            ActiveModal::Settings(_) => "settings",
        };
        let workspace_view_slug = self.state.workspace_view.slug();
        let settings_section_slug = match self.state.active_modal {
            ActiveModal::Settings(sec) => sec.slug(),
            _ => "",
        };
        let synced_chat_width = self.state.synced_pref_str("chatWidth", "comfortable");
        let worktree_count: usize = self.state.vcs_worktrees_by_cwd.values().map(Vec::len).sum();
        let env_count = self.state.catalog.entries.len();
        let direct_env_count = self
            .state
            .catalog
            .entries
            .iter()
            .filter(|e| e.has_direct_route())
            .count();
        let cloud_account_id = self
            .state
            .catalog
            .cloud_account
            .account_id
            .as_deref()
            .unwrap_or("");
        let boat_count = self.state.boats_machines.len();
        let boat_status = self
            .state
            .active_forwarded_boat()
            .or_else(|| self.state.boats_machines.first())
            .map(|m| m.status.as_str())
            .unwrap_or(self.state.boats_phase.as_str());
        let palette_shortcut = self
            .state
            .keymap
            .effective_key_for("commandPalette.toggle")
            .unwrap_or_else(|| "mod+k".to_owned());
        let unread_count = self.state.notifications.unread_count();
        let toast_count = self.state.notifications.toasts.len();
        let projects_count = self.state.shell.projects.len();
        let scheduled_tasks_count = self.state.scheduled_tasks.len();
        #[cfg(target_arch = "wasm32")]
        {
            let scroll_y = (-f32::from(self.transcript_scroll.offset().y)).max(0.0);
            let scroll_max_y = f32::from(self.transcript_scroll.max_offset().y).max(0.0);
            let selection_range = self
                .state
                .transcript_selection
                .map(|s| format!("{}-{}", s.range().start(), s.range().end()))
                .unwrap_or_default();
            crate::web::attribute("mode", "chat");
            crate::web::attribute("connection", self.state.connection.status_slug());
            crate::web::attribute(
                "offline",
                if self.state.connection.is_offline() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute(
                "stale",
                if self.state.is_stale() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute(
                "can-operate",
                if self.state.can_operate() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute(
                "supports-force-stop",
                if self.state.environment.supports_force_stop {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute(
                "read-only",
                if self.state.is_read_only() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute("env-id", env_id);
            crate::web::attribute(
                "thread",
                self.state.selected_thread_id.as_deref().unwrap_or(""),
            );
            crate::web::attribute("title", &self.state.active_thread_title());
            crate::web::attribute("shell-seq", &self.state.shell.snapshot_sequence.to_string());
            crate::web::attribute("thread-seq", &thread_seq.to_string());
            crate::web::attribute("messages", &messages.len().to_string());
            crate::web::attribute("timeline-count", &timeline_count.to_string());
            crate::web::attribute("user-messages", &user_messages.to_string());
            crate::web::attribute("assistant-messages", &assistant_messages.to_string());
            crate::web::attribute("assistant-chars", &assistant_chars.to_string());
            crate::web::attribute(
                "last-assistant",
                &last_assistant.chars().take(240).collect::<String>(),
            );
            crate::web::attribute("run-status", run_status);
            crate::web::attribute("active-run", self.state.active_run_id().unwrap_or(""));
            crate::web::attribute("threads", &self.state.shell.threads.len().to_string());
            crate::web::attribute("queued-count", &queued_count.to_string());
            crate::web::attribute(
                "first-queued-run",
                self.state
                    .thread
                    .as_ref()
                    .and_then(|t| t.queued_runs().first().map(|r| r.id.as_str()))
                    .unwrap_or(""),
            );
            crate::web::attribute(
                "first-approval-id",
                self.state
                    .thread
                    .as_ref()
                    .and_then(|t| {
                        t.pending_approvals()
                            .first()
                            .and_then(|i| i.request_id.as_deref())
                    })
                    .unwrap_or(""),
            );
            crate::web::attribute(
                "first-secret-item-id",
                self.state
                    .thread
                    .as_ref()
                    .and_then(|t| t.pending_secret_requests().first().map(|i| i.id.as_str()))
                    .unwrap_or(""),
            );
            crate::web::attribute(
                "first-question-req-id",
                self.state
                    .thread
                    .as_ref()
                    .and_then(|t| {
                        t.pending_user_inputs()
                            .first()
                            .and_then(|i| i.request_id.as_deref())
                    })
                    .unwrap_or(""),
            );
            crate::web::attribute(
                "first-question-id",
                self.state
                    .thread
                    .as_ref()
                    .and_then(|t| {
                        t.pending_user_inputs()
                            .first()
                            .and_then(|i| i.questions.first().map(|q| q.id.as_str()))
                    })
                    .unwrap_or(""),
            );
            crate::web::attribute(
                "first-attachment-id",
                self.state
                    .pending_attachments
                    .first()
                    .map(|a| a.local_id.as_str())
                    .unwrap_or(""),
            );
            crate::web::attribute("pending-approvals", &pending_approvals.to_string());
            crate::web::attribute("pending-questions", &pending_questions.to_string());
            crate::web::attribute("pending-secrets", &pending_secrets.to_string());
            crate::web::attribute(
                "attachments",
                &self.state.pending_attachments.len().to_string(),
            );
            crate::web::attribute(
                "ready-attachments",
                &self.state.ready_attachments().len().to_string(),
            );
            crate::web::attribute("theme", self.state.theme.slug());
            crate::web::attribute("locale", self.state.locale.code());
            crate::web::attribute("model", &active_model);
            crate::web::attribute("runtime-mode", &runtime_mode);
            crate::web::attribute("interaction-mode", &interaction_mode);
            crate::web::attribute(
                "scroll-anchored",
                if self.state.scroll_anchored_to_bottom {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute("scroll-y", &format!("{scroll_y:.0}"));
            crate::web::attribute("scroll-max-y", &format!("{scroll_max_y:.0}"));
            crate::web::attribute(
                "has-more-history",
                if has_more_history { "true" } else { "false" },
            );
            crate::web::attribute(
                "mention-count",
                &self.state.mention_results.len().to_string(),
            );
            crate::web::attribute(
                "wrapped-codes",
                &self.state.wrapped_code_blocks.len().to_string(),
            );
            crate::web::attribute(
                "copied-code",
                self.state.copied_code_block.as_deref().unwrap_or(""),
            );
            crate::web::attribute("selection-range", &selection_range);
            crate::web::attribute("toast", self.state.status_toast.as_deref().unwrap_or(""));
            crate::web::attribute(
                "receipt",
                &self
                    .state
                    .last_receipt_sequence
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
            );
            crate::web::attribute(
                "error-banner",
                self.state.error_banner.as_deref().unwrap_or(""),
            );
            crate::web::attribute(
                "fallback-url",
                fallback_url.as_ref().map(Url::as_str).unwrap_or(""),
            );
            crate::web::attribute("modal", modal_slug);
            crate::web::attribute("workspace-view", workspace_view_slug);
            crate::web::attribute("settings-section", settings_section_slug);
            crate::web::attribute("palette-query", &self.state.palette_query);
            crate::web::attribute(
                "palette-count",
                &self.state.palette_results.len().to_string(),
            );
            crate::web::attribute(
                "palette-selected",
                &self.state.palette_selected_index.to_string(),
            );
            crate::web::attribute("projects", &projects_count.to_string());
            crate::web::attribute("worktree-count", &worktree_count.to_string());
            crate::web::attribute(
                "worktree-status",
                self.state.worktree_status.as_deref().unwrap_or(""),
            );
            crate::web::attribute("synced-chat-width", &synced_chat_width);
            crate::web::attribute(
                "sync-client-preferences",
                if self.state.persisted.sync_client_preferences {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute("env-count", &env_count.to_string());
            crate::web::attribute("direct-env-count", &direct_env_count.to_string());
            crate::web::attribute(
                "env-revoked",
                if self.state.has_revoked_active_environment() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute("cloud-account", cloud_account_id);
            crate::web::attribute("boat-count", &boat_count.to_string());
            crate::web::attribute("boat-status", boat_status);
            crate::web::attribute("keybinding-palette", &palette_shortcut);
            crate::web::attribute("unread-count", &unread_count.to_string());
            crate::web::attribute("toast-count", &toast_count.to_string());
            crate::web::attribute("scheduled-tasks", &scheduled_tasks_count.to_string());
            crate::web::attribute(
                "route-verify-error",
                self.state.route_verification_error.as_deref().unwrap_or(""),
            );
        }

        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(path) = std::env::var("SAIL_EVENTS_LOG")
            && !path.is_empty()
        {
            use std::io::Write;
            let ts_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            let record = json!({
                "tsMs": ts_ms,
                "connection": self.state.connection.status_slug(),
                "offline": self.state.connection.is_offline(),
                "stale": self.state.is_stale(),
                "canOperate": self.state.can_operate(),
                "readOnly": self.state.is_read_only(),
                "envId": env_id,
                "threadId": self.state.selected_thread_id,
                "title": self.state.active_thread_title(),
                "shellSeq": self.state.shell.snapshot_sequence,
                "threadSeq": thread_seq,
                "messages": messages.len(),
                "timelineCount": timeline_count,
                "userMessages": user_messages,
                "assistantMessages": assistant_messages,
                "assistantChars": assistant_chars,
                "lastAssistant": last_assistant.chars().take(240).collect::<String>(),
                "runStatus": run_status,
                "activeRun": self.state.active_run_id(),
                "queuedCount": queued_count,
                "pendingApprovals": pending_approvals,
                "pendingQuestions": pending_questions,
                "pendingSecrets": pending_secrets,
                "theme": self.state.theme.slug(),
                "locale": self.state.locale.code(),
                "model": active_model,
                "runtimeMode": runtime_mode,
                "interactionMode": interaction_mode,
                "scrollAnchored": self.state.scroll_anchored_to_bottom,
                "hasMoreHistory": has_more_history,
                "receipt": self.state.last_receipt_sequence,
                "errorBanner": self.state.error_banner,
                "fallbackUrl": fallback_url.as_ref().map(Url::as_str),
            });
            let mut record = record;
            if let Some(obj) = record.as_object_mut() {
                obj.insert("modal".to_owned(), json!(modal_slug));
                obj.insert("workspaceView".to_owned(), json!(workspace_view_slug));
                obj.insert("settingsSection".to_owned(), json!(settings_section_slug));
                obj.insert("projects".to_owned(), json!(projects_count));
                obj.insert("worktreeCount".to_owned(), json!(worktree_count));
                obj.insert("syncedChatWidth".to_owned(), json!(synced_chat_width));
                obj.insert("envCount".to_owned(), json!(env_count));
                obj.insert("directEnvCount".to_owned(), json!(direct_env_count));
                obj.insert("cloudAccount".to_owned(), json!(cloud_account_id));
                obj.insert("boatCount".to_owned(), json!(boat_count));
                obj.insert("boatStatus".to_owned(), json!(boat_status));
                obj.insert("keybindingPalette".to_owned(), json!(palette_shortcut));
                obj.insert("unreadCount".to_owned(), json!(unread_count));
                obj.insert("toastCount".to_owned(), json!(toast_count));
                obj.insert("scheduledTasks".to_owned(), json!(scheduled_tasks_count));
            }
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(file, "{record}");
            }
        }
    }

    // -----------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------

    fn render_sidebar(
        &self,
        window: &Window,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = self.state.locale.strings();
        let projects_by_id: HashMap<&str, &str> = self
            .state
            .shell
            .projects
            .iter()
            .map(|p| (p.id.as_str(), p.title.as_str()))
            .collect();
        let active_threads = self.state.shell.active_threads();
        let settled_count = self.state.shell.settled_thread_count();
        let selected_id = if self.state.workspace_view == WorkspaceView::Chat {
            self.state.selected_thread_id.clone()
        } else {
            None
        };
        let env_label = self
            .state
            .environment
            .label
            .as_deref()
            .filter(|l| !l.trim().is_empty())
            .unwrap_or("Local")
            .to_owned();

        let mut list = div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .pt_1()
            .flex()
            .flex_col()
            .gap_1();

        if active_threads.is_empty() {
            list = list.child(
                div()
                    .px_2p5()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(rgb(palette.fg_muted))
                    .child(if self.state.shell.has_snapshot {
                        s.no_threads
                    } else {
                        s.loading_threads
                    }),
            );
        } else {
            for (index, thread) in active_threads.iter().enumerate() {
                let project_title = projects_by_id
                    .get(thread.project_id.as_str())
                    .copied()
                    .unwrap_or("Project");
                let is_selected = selected_id.as_deref() == Some(thread.id.as_str());
                let tid = thread.id.clone();
                let is_fork = thread.forked_from.is_some();
                let card_bg = if is_selected {
                    palette.bg_row_selected
                } else {
                    palette.bg_sidebar
                };
                // Exact 3-line Sail sidebar thread card (`SidebarThreadRow.tsx`):
                // [8, 102, 239x78], px-2.5 (10px), py-2 (8px), rounded-md (6px).
                // Light mode selected card has 1px hairline border; dark mode is borderless surface.
                let prov_name = self
                    .state
                    .provider_display_name(thread.model_selection.as_ref());
                let prov_initials = provider_instance_initials(&prov_name);
                let row = div()
                    .id(("thread-row", index))
                    .role(Role::Button)
                    .aria_label(thread.title.clone())
                    .when(index == 0, |el| el.track_focus(&self.sidebar_focus))
                    .w_full()
                    .h(px(78.))
                    .px(px(10.))
                    .py_2()
                    .rounded_md()
                    .bg(rgb(card_bg))
                    .when(is_selected && !palette.is_dark, |el| {
                        el.border_1().border_color(rgb(palette.border_row_selected))
                    })
                    .when(!is_selected, |el| {
                        el.hover(|st| st.bg(rgb(palette.bg_row_hover)))
                    })
                    .focus(|style| style.border_1().border_color(rgb(palette.accent_ring)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_thread(tid.clone(), window, cx);
                    }))
                    .flex()
                    .flex_col()
                    .child(
                        // Line 1 (`h-5` = 20px): [16x16 ProjectMonogram] + Project title + right-aligned "now"
                        div()
                            .w_full()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .flex_1()
                                    .child(render_project_monogram(
                                        project_title,
                                        16.,
                                        card_bg,
                                        palette,
                                    ))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_size(px(12.))
                                            .line_height(px(16.))
                                            .text_color(rgb(palette.fg_muted))
                                            .child(project_title.to_owned()),
                                    ),
                            )
                            .child({
                                let has_unseen_completion = thread
                                    .latest_run_completed_at
                                    .as_deref()
                                    .is_some_and(|completed| {
                                        thread
                                            .last_visited_at
                                            .as_deref()
                                            .is_none_or(|visited| completed > visited)
                                    });
                                let status_str = thread.status.as_deref().unwrap_or("idle");
                                if status_str == "failed" {
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.error_fg))
                                        .child(icon(ICON_ALERT_CIRCLE, 14., palette.error_fg))
                                        .child("Failed")
                                } else if has_unseen_completion {
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.success_fg))
                                        .child(icon(ICON_CHECK_CIRCLE, 14., palette.success_fg))
                                        .child("Done")
                                } else {
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(rgb(palette.fg_muted))
                                        .child("now")
                                }
                            }),
                    )
                    .child(
                        // Line 2 (`mt-1` = 4px): Thread title (500 14px/20px)
                        div()
                            .mt_1()
                            .w_full()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg_primary))
                                    .child(thread.title.clone()),
                            )
                            .when(is_fork, |el| {
                                el.child(icon(ICON_GIT_FORK, 12., palette.fg_muted))
                            }),
                    )
                    .child(
                        // Line 3: Laptop icon (14x14) + environment label + right-aligned provider badge (14x14)
                        div()
                            .mt(px(2.))
                            .w_full()
                            .h(px(16.))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(icon(ICON_LAPTOP, 14., palette.fg_sidebar_icon))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(env_label.clone()),
                            )
                            .child(render_provider_instance_icon(
                                &prov_initials,
                                true,
                                card_bg,
                                palette,
                            )),
                    );
                list = list.child(row);
            }
        }

        let is_desktop = !cfg!(target_arch = "wasm32");

        div()
            .w(px(256.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgb(palette.border_sidebar))
            .bg(rgb(palette.bg_sidebar))
            .child(
                // Topbar (`h-[52px]`): SidebarTrigger (28x28) + Sail brand mark (16x16) + "Sail"
                // (+ Back/Forward 28x28 buttons on native desktop matching `SidebarChrome.tsx`).
                div()
                    .h(px(WORKSPACE_TOPBAR_HEIGHT))
                    .flex_shrink_0()
                    .pl(workspace_header_left(window, true))
                    .pr_3()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        handle_titlebar_mouse_down(event, window, true);
                    })
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(sail_brand_mark(16.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .text_color(rgb(palette.fg_primary))
                                    .child("Sail"),
                            ),
                    )
                    .when(is_desktop, |bar| {
                        bar.child(
                            div()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .id("nav-back-btn")
                                        .role(Role::Button)
                                        .aria_label("Back")
                                        .w(px(28.))
                                        .h(px(28.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.navigate_back(window, cx);
                                        }))
                                        .child(icon(ICON_ARROW_LEFT, 16., palette.fg_muted)),
                                )
                                .child(
                                    div()
                                        .id("nav-forward-btn")
                                        .role(Role::Button)
                                        .aria_label("Forward")
                                        .w(px(28.))
                                        .h(px(28.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.navigate_forward(window, cx);
                                        }))
                                        .child(icon(ICON_ARROW_RIGHT, 16., palette.fg_muted)),
                                ),
                        )
                    }),
            )
            .child(
                // Search + Projects + New Thread row (`h-[48px]`, `p-2`, `gap-1`).
                div()
                    .h(px(48.))
                    .flex_shrink_0()
                    .p_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("sidebar-search-btn")
                            .role(Role::Button)
                            .aria_label("Search threads")
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            .px_2()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_2()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_command_palette(cx);
                            }))
                            .child(icon(ICON_SEARCH, 16., palette.fg_sidebar_icon))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg_muted))
                                    .child("Search"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_0()
                            .child(
                                div()
                                    .id("sidebar-projects-btn")
                                    .role(Role::Button)
                                    .aria_label("Projects")
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded_lg()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_projects_modal(cx);
                                    }))
                                    .child(icon(ICON_FOLDER, 16., palette.fg_sidebar_icon)),
                            )
                            .child(
                                div()
                                    .id("sidebar-new-thread-btn")
                                    .role(Role::Button)
                                    .aria_label("New thread")
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded_lg()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_new_thread(None, None, window, cx);
                                    }))
                                    .child(icon(ICON_SQUARE_PEN, 16., palette.fg_sidebar_icon)),
                            ),
                    ),
            )
            .child(
                // Thread list + Settled shelf at bottom of scroll area.
                div()
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(list)
                    .child(
                        div()
                            .id("sidebar-settled-shelf")
                            .role(Role::Button)
                            .aria_label("Settled threads")
                            .h(px(32.))
                            .px(px(10.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_2()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.show_settled_threads = !this.state.show_settled_threads;
                                this.publish_dom_state();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg_muted))
                                    .child("Settled"),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(settled_count.to_string()),
                            )
                            .child(icon(ICON_CHEVRON_RIGHT, 12., palette.fg_muted)),
                    ),
            )
            .child(
                // Exact Sail bottom icon-only footer (`h-[44px]`, `pt-1 px-2 pb-2`, NO top border!):
                // 5 x 32x32 icon buttons (`gap-1`, 16x16 icons in `fg_sidebar_icon`):
                // Settings, Boats, Pull requests, Issues, Usage.
                div()
                    .h(px(44.))
                    .flex_shrink_0()
                    .pt_1()
                    .px_2()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("sidebar-settings-btn")
                            .role(Role::Button)
                            .aria_label("Settings")
                            .w(px(32.))
                            .h(px(32.))
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_settings_section(SettingsSection::General, cx);
                            }))
                            .child(icon(ICON_SETTINGS, 16., palette.fg_sidebar_icon)),
                    )
                    .child({
                        let boats_active = self.state.workspace_view == WorkspaceView::Boats;
                        div()
                            .id("sidebar-boats-btn")
                            .role(Role::Button)
                            .aria_label("Boats")
                            .w(px(32.))
                            .h(px(32.))
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(boats_active, |el| el.bg(rgb(palette.bg_row_hover)))
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_boats_workspace(cx);
                            }))
                            .child(icon(
                                ICON_SAILBOAT,
                                16.,
                                if boats_active {
                                    palette.fg_primary
                                } else {
                                    palette.fg_sidebar_icon
                                },
                            ))
                    })
                    .child(self.sidebar_footer_icon_btn(
                        "sidebar-prs-btn",
                        "Pull requests",
                        ICON_GIT_PULL_REQUEST_ARROW,
                        Some("pull-requests"),
                        palette,
                        cx,
                    ))
                    .child(self.sidebar_footer_icon_btn(
                        "sidebar-issues-btn",
                        "Issues",
                        ICON_CIRCLE_DOT,
                        Some("issues"),
                        palette,
                        cx,
                    ))
                    .child(self.sidebar_footer_icon_btn(
                        "sidebar-usage-btn",
                        "Usage",
                        ICON_CHART_NO_AXES_COLUMN,
                        Some("usage"),
                        palette,
                        cx,
                    ))
                    .child(
                        div()
                            .id("sidebar-update-btn")
                            .role(Role::Button)
                            .aria_label("Check for updates")
                            .ml_auto()
                            .w(px(32.))
                            .h(px(32.))
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_incumbent(Some("updates"), cx);
                            }))
                            .child(icon(ICON_CIRCLE_ARROW_UP, 16., palette.fg_sidebar_icon)),
                    ),
            )
    }

    fn sidebar_footer_icon_btn(
        &self,
        id: &'static str,
        label: &'static str,
        icon_path: &'static str,
        feature: Option<&'static str>,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .w(px(32.))
            .h(px(32.))
            .rounded_lg()
            .flex()
            .items_center()
            .justify_center()
            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_incumbent(feature, cx);
            }))
            .child(icon(icon_path, 16., palette.fg_sidebar_icon))
    }

    fn fallback_chip(
        &self,
        id: &'static str,
        label: &'static str,
        feature: Option<&'static str>,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(format!("Open {label} in Sail"))
            .h(px(28.))
            .px_2()
            .rounded_lg()
            .flex()
            .items_center()
            .gap_1p5()
            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
            .text_size(px(12.))
            .text_color(rgb(palette.fg_secondary))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_incumbent(feature, cx);
            }))
            .child(icon(ICON_EXTERNAL_LINK, 13., palette.fg_muted))
            .child(label)
    }

    // -----------------------------------------------------------------------
    // Banners & Status
    // -----------------------------------------------------------------------

    fn render_banner(&self, palette: ThemePalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.state.locale.strings();
        match &self.state.connection {
            ConnectionPhase::IncompatibleProtocol { message, .. } => {
                return Some(
                    div()
                        .w_full()
                        .max_w(px(736.))
                        .mx_auto()
                        .mt_3()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette.error_border))
                        .bg(rgb(palette.error_bg))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(palette.error_fg))
                                .child(message.clone()),
                        )
                        .child(self.fallback_chip(
                            "incompatible-fallback",
                            s.open_in_sail,
                            None,
                            palette,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            ConnectionPhase::Reconnecting {
                offline, reason, ..
            } => {
                let stale = self.state.is_stale();
                let headline = if *offline {
                    if stale {
                        format!(
                            "{} is offline — showing saved transcript",
                            self.state.server_label
                        )
                    } else {
                        format!("{} is offline ({reason})", self.state.server_label)
                    }
                } else if stale {
                    format!(
                        "{} is reconnecting — catching up saved transcript",
                        self.state.server_label
                    )
                } else {
                    format!("{} is reconnecting", self.state.server_label)
                };
                return Some(
                    div()
                        .w_full()
                        .max_w(px(736.))
                        .mx_auto()
                        .mt_3()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette.warning_border))
                        .bg(rgb(palette.warning_bg))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(palette.warning_fg))
                                .child(headline),
                        )
                        .child(
                            div()
                                .id("retry-now")
                                .role(Role::Button)
                                .aria_label(s.retry_now)
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(palette.warning_border))
                                .bg(rgb(palette.bg_chip))
                                .text_size(px(12.))
                                .text_color(rgb(palette.fg_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.retry_now(cx)))
                                .child(s.retry_now),
                        )
                        .into_any_element(),
                );
            }
            _ => {}
        }

        if let Some(error) = &self.state.error_banner {
            return Some(
                div()
                    .w_full()
                    .max_w(px(736.))
                    .mx_auto()
                    .mt_3()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette.error_border))
                    .bg(rgb(palette.error_bg))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(palette.error_fg))
                            .child(error.clone()),
                    )
                    .child(
                        div()
                            .id("dismiss-error")
                            .role(Role::Button)
                            .aria_label(s.dismiss)
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_size(px(12.))
                            .text_color(rgb(palette.fg_muted))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.error_banner = None;
                                this.publish_dom_state();
                                cx.notify();
                            }))
                            .child(s.dismiss),
                    )
                    .into_any_element(),
            );
        }

        if let Some(resumable) = self.state.thread.as_ref().and_then(|t| t.resumable_run()) {
            let status_label = if resumable.status == "interrupted" {
                s.turn_stopped.to_owned()
            } else {
                format!("Turn {}.", resumable.status)
            };
            return Some(
                div()
                    .w_full()
                    .max_w(px(736.))
                    .mx_auto()
                    .mt_3()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette.border_subtle))
                    .bg(rgb(palette.bg_card))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(palette.fg_secondary))
                            .child(status_label),
                    )
                    .when(self.state.can_send(), |el| {
                        el.child(
                            div()
                                .id("resume-banner-btn")
                                .role(Role::Button)
                                .aria_label(s.resume)
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(palette.primary))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.primary_fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.resume_interrupted_thread(cx);
                                }))
                                .child(s.resume),
                        )
                    })
                    .into_any_element(),
            );
        }

        None
    }

    // -----------------------------------------------------------------------
    // Transcript (windowed for long threads + scroll anchoring)
    // -----------------------------------------------------------------------

    fn render_transcript(&self, palette: ThemePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.locale.strings();
        let mut scroller = div()
            .id("transcript-scroll")
            .track_scroll(&self.transcript_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                this.on_transcript_scroll(event, cx);
            }));

        // Matches Sail `MessagesTimeline`: centered 736px column (`max-w-[776px] px-5`) by default,
        // dynamically scaled when synced `chatWidth` preference changes.
        let chat_max_w = match self
            .state
            .synced_pref_str("chatWidth", "comfortable")
            .as_str()
        {
            "wide" => 960.0,
            "full" => 1280.0,
            _ => 776.0,
        };
        let mut column = div()
            .w_full()
            .max_w(px(chat_max_w))
            .mx_auto()
            .px_5()
            .pt_2()
            .pb_7()
            .flex()
            .flex_col();

        let Some(thread) = &self.state.thread else {
            return scroller.child(
                column.child(
                    div()
                        .py_6()
                        .text_color(rgb(palette.fg_muted))
                        .child(s.select_thread),
                ),
            );
        };

        if thread.projection.is_none() {
            return scroller.child(
                column.child(
                    div()
                        .py_6()
                        .text_color(rgb(palette.fg_muted))
                        .child(s.loading_transcript),
                ),
            );
        }

        // Load earlier history button at top of transcript.
        if thread.has_more_history {
            let loading = self.state.loading_older_history;
            column = column.child(
                div().w_full().pb_3().flex().justify_center().child(
                    div()
                        .id("load-earlier-history")
                        .role(Role::Button)
                        .aria_label(s.load_earlier)
                        .px_3()
                        .py_1p5()
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(palette.border_input))
                        .bg(rgb(palette.bg_card))
                        .text_size(px(12.))
                        .text_color(rgb(palette.fg_secondary))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_older_history(cx);
                        }))
                        .child(if loading { s.loading } else { s.load_earlier }),
                ),
            );
        }

        let items = thread.visible_timeline_items();
        if items.is_empty() {
            let title = self.state.active_thread_title();
            return scroller.child(
                column.child(
                    div()
                        .py_8()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg_primary))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_color(rgb(palette.fg_muted))
                                .child(s.empty_thread_hint),
                        ),
                ),
            );
        }

        let last_assistant_idx = items
            .iter()
            .enumerate()
            .rev()
            .find(|(_, it)| it.item_type == "assistant_message")
            .map(|(i, _)| i);

        // Group contiguous work-log items into Sail's collapsible `Worked for … ›` fold rows
        // while keeping exact original `items` indices intact for selection & `ExpandItem`.
        enum RenderBlock<'a> {
            Single(usize, &'a TurnItem),
            WorkGroup(String, Vec<(usize, &'a TurnItem)>),
        }

        let mut blocks: Vec<RenderBlock<'_>> = Vec::with_capacity(items.len());
        let mut cursor = 0usize;
        while cursor < items.len() {
            if items[cursor].item_type == "checkpoint" {
                cursor += 1;
                continue;
            }
            if is_work_log_item(&items[cursor]) {
                let mut entries = Vec::new();
                let group_key = items[cursor]
                    .run_id
                    .clone()
                    .unwrap_or_else(|| items[cursor].id.clone());
                let key = format!("{group_key}-{cursor}");
                while cursor < items.len() && is_work_log_item(&items[cursor]) {
                    entries.push((cursor, &items[cursor]));
                    cursor += 1;
                }
                blocks.push(RenderBlock::WorkGroup(key, entries));
            } else {
                blocks.push(RenderBlock::Single(cursor, &items[cursor]));
                cursor += 1;
            }
        }

        // Windowed rendering when a transcript has many blocks (> 24) to keep p95 scroll frame times minimal.
        if blocks.len() > 24 {
            let heights: Vec<f32> = blocks
                .iter()
                .map(|blk| match blk {
                    RenderBlock::Single(_, it) => {
                        estimate_item_height(it, self.state.expanded_items.contains(&it.id)) + 16.0
                    }
                    RenderBlock::WorkGroup(key, entries) => {
                        let expanded = self.state.expanded_work_groups.contains(key)
                            || entries
                                .iter()
                                .any(|(_, it)| self.state.expanded_items.contains(&it.id));
                        if expanded {
                            42.0 + entries
                                .iter()
                                .map(|(_, it)| {
                                    estimate_item_height(
                                        it,
                                        self.state.expanded_items.contains(&it.id),
                                    )
                                })
                                .sum::<f32>()
                        } else {
                            42.0
                        }
                    }
                })
                .collect();
            let total_y: f32 = heights.iter().sum();
            let raw_scroll_top = (-f32::from(self.transcript_scroll.offset().y)).max(0.0);
            let scroll_top = if raw_scroll_top.is_finite() {
                raw_scroll_top.min(total_y)
            } else {
                total_y
            };
            let win_top = (scroll_top - 900.0)
                .max(0.0)
                .min((total_y - 1200.0).max(0.0));
            let win_bottom = scroll_top + 1800.0;

            let mut acc = 0.0f32;
            let mut start_idx = 0usize;
            let mut end_idx = blocks.len();
            let mut top_spacer = 0.0f32;
            let mut found_start = false;
            for (idx, h) in heights.iter().enumerate() {
                if !found_start && acc + h >= win_top {
                    start_idx = idx;
                    top_spacer = acc;
                    found_start = true;
                }
                acc += h;
                if found_start && acc > win_bottom {
                    end_idx = (idx + 1).min(blocks.len());
                    break;
                }
            }
            let rendered_end_y: f32 = heights[..end_idx].iter().sum();
            let bottom_spacer = (total_y - rendered_end_y).max(0.0);

            if top_spacer > 0.0 {
                column = column.child(div().w_full().h(px(top_spacer)).flex_shrink_0());
            }
            for blk in &blocks[start_idx..end_idx] {
                match blk {
                    RenderBlock::Single(idx, item) => {
                        column = column.child(render_timeline_item(
                            self,
                            *idx,
                            item,
                            last_assistant_idx == Some(*idx),
                            palette,
                            cx,
                        ));
                    }
                    RenderBlock::WorkGroup(key, entries) => {
                        column =
                            column.child(render_work_group_row(self, key, entries, palette, cx));
                    }
                }
            }
            if bottom_spacer > 0.0 {
                column = column.child(div().w_full().h(px(bottom_spacer)).flex_shrink_0());
            }
        } else {
            for blk in &blocks {
                match blk {
                    RenderBlock::Single(idx, item) => {
                        column = column.child(render_timeline_item(
                            self,
                            *idx,
                            item,
                            last_assistant_idx == Some(*idx),
                            palette,
                            cx,
                        ));
                    }
                    RenderBlock::WorkGroup(key, entries) => {
                        column =
                            column.child(render_work_group_row(self, key, entries, palette, cx));
                    }
                }
            }
        }

        if self.state.active_run_id().is_some() {
            column = column.child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.5))
                    .text_color(rgb(palette.primary))
                    .child(
                        div()
                            .w(px(6.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(palette.primary)),
                    )
                    .child(if self.state.stop_in_flight {
                        s.stopping
                    } else {
                        s.working
                    }),
            );
        }

        scroller = scroller.child(column);
        scroller
    }

    // -----------------------------------------------------------------------
    // Docked Interactive Deck (Approvals, User Input, Secrets, Queued Runs)
    // -----------------------------------------------------------------------

    fn render_interactive_deck(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.state.thread.as_ref()?;
        let approvals = thread.pending_approvals();
        let questions = thread.pending_user_inputs();
        let secrets = thread.pending_secret_requests();
        let queued = thread.queued_runs();
        let show_jump = !self.state.scroll_anchored_to_bottom;

        if approvals.is_empty()
            && questions.is_empty()
            && secrets.is_empty()
            && queued.is_empty()
            && !show_jump
        {
            return None;
        }

        let s = self.state.locale.strings();
        let mut deck = div()
            .w_full()
            .max_w(px(776.))
            .mx_auto()
            .px_5()
            .pb_2()
            .flex()
            .flex_col()
            .gap_2();

        if show_jump {
            deck = deck.child(
                div().w_full().flex().justify_center().child(
                    div()
                        .id("jump-to-latest")
                        .role(Role::Button)
                        .aria_label(s.jump_to_latest)
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(palette.border_input))
                        .bg(rgb(palette.bg_elevated))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.jump_to_latest(cx)))
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(icon(ICON_ARROW_DOWN, 13., palette.fg_primary))
                        .child(s.jump_to_latest),
                ),
            );
        }

        for item in approvals {
            deck = deck.child(self.render_approval_card(item, palette, cx));
        }
        if let Some(item) = questions.first() {
            deck = deck.child(self.render_user_input_card(item, palette, cx));
        }
        if let Some(item) = secrets.first() {
            deck = deck.child(self.render_secret_request_card(item, palette, cx));
        }
        if !queued.is_empty() {
            deck = deck.child(self.render_queued_panel(thread, &queued, palette, cx));
        }

        Some(deck.into_any_element())
    }

    fn render_approval_card(
        &self,
        item: &TurnItem,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.state.locale.strings();
        let req_id = item.request_id.clone().unwrap_or_else(|| item.id.clone());
        let prompt = item
            .prompt
            .clone()
            .or_else(|| item.title.clone())
            .unwrap_or_else(|| s.approval_needed.to_owned());
        let options_to_render: Vec<(String, String, Option<String>)> = if !item.options.is_empty() {
            item.options
                .iter()
                .map(|o| (o.decision.clone(), o.label.clone(), o.warning.clone()))
                .collect()
        } else {
            vec![
                ("accept".to_owned(), s.approve.to_owned(), None),
                (
                    "acceptForSession".to_owned(),
                    s.allow_session.to_owned(),
                    None,
                ),
                ("acceptAlways".to_owned(), s.allow_always.to_owned(), None),
                ("decline".to_owned(), s.decline.to_owned(), None),
            ]
        };
        let option_warnings: Vec<String> = options_to_render
            .iter()
            .filter_map(|(_, label, warning)| {
                warning
                    .as_deref()
                    .filter(|w| !w.trim().is_empty())
                    .map(|w| format!("{label}: {w}"))
            })
            .collect();

        let mut btn_row = div().flex().flex_wrap().items_center().gap_2();
        for (opt_idx, (decision, label, _)) in options_to_render.into_iter().enumerate() {
            let req_target = req_id.clone();
            let decision_click = decision.clone();
            let is_primary = decision == "accept";
            let is_danger = matches!(decision.as_str(), "decline" | "cancel");
            let mut btn = div()
                .id(SharedString::from(format!(
                    "approval-opt-{req_id}-{opt_idx}"
                )))
                .role(Role::Button)
                .aria_label(label.clone())
                .px_2p5()
                .py_1()
                .rounded_md()
                .text_size(px(12.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.respond_approval(req_target.clone(), &decision_click, cx);
                }))
                .child(label);
            btn = if is_primary {
                btn.px_3()
                    .bg(rgb(palette.primary))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.primary_fg))
            } else if is_danger {
                btn.border_1()
                    .border_color(rgb(palette.error_border))
                    .bg(rgb(palette.error_bg))
                    .text_color(rgb(palette.error_fg))
            } else {
                btn.border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_card))
                    .text_color(rgb(palette.fg_primary))
            };
            btn_row = btn_row.child(btn);
        }

        div()
            .w_full()
            .rounded_xl()
            .border_1()
            .border_color(rgb(palette.warning_border))
            .bg(rgb(palette.warning_bg))
            .p_3()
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
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.warning_fg))
                            .child(s.approval_needed),
                    )
                    .when_some(item.request_kind.clone(), |el, kind| {
                        el.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(palette.bg_chip))
                                .text_size(px(11.))
                                .text_color(rgb(palette.fg_secondary))
                                .child(kind),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(palette.fg_primary))
                    .child(prompt),
            )
            .when_some(item.reason.clone(), |el, reason| {
                el.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.fg_muted))
                        .child(reason),
                )
            })
            .when(!option_warnings.is_empty(), |el| {
                let mut warn_col = div().flex().flex_col().gap_0p5();
                for warn in option_warnings {
                    warn_col = warn_col.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(11.5))
                            .text_color(rgb(palette.warning_fg))
                            .child(icon(ICON_ALERT_CIRCLE, 12., palette.warning_fg))
                            .child(warn),
                    );
                }
                el.child(warn_col)
            })
            .child(btn_row)
            .into_any_element()
    }

    fn render_user_input_card(
        &self,
        item: &TurnItem,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.state.locale.strings();
        let req_id = item.request_id.clone().unwrap_or_else(|| item.id.clone());
        let draft = self.state.user_input_drafts.get(&req_id);
        let total = item.questions.len().max(1);
        let step = draft.map_or(0, |d| d.step_index).min(total - 1);
        let question = item.questions.get(step);
        let item_clone = item.clone();
        let prev_item = item.clone();
        let next_item = item.clone();
        let dismiss_req_id = req_id.clone();

        let mut card = div()
            .w_full()
            .rounded_xl()
            .border_1()
            .border_color(rgb(palette.info_border))
            .bg(rgb(palette.bg_card))
            .p_3()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.info_fg))
                            .child(if total > 1 {
                                format!("{} ({} / {})", s.question_needed, step + 1, total)
                            } else {
                                s.question_needed.to_owned()
                            }),
                    )
                    .child(
                        div()
                            .id("dismiss-user-input")
                            .role(Role::Button)
                            .aria_label(s.dismiss)
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .text_size(px(11.5))
                            .text_color(rgb(palette.fg_muted))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dismiss_user_input(dismiss_req_id.clone(), cx);
                            }))
                            .child(s.dismiss),
                    ),
            );

        if let Some(q) = question {
            if !q.header.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_muted))
                        .child(q.header.clone()),
                );
            }
            card = card.child(
                div()
                    .text_size(px(13.5))
                    .text_color(rgb(palette.fg_primary))
                    .child(q.question.clone()),
            );
            let selected = draft
                .and_then(|d| d.selected_options.get(&q.id))
                .cloned()
                .unwrap_or_default();
            let mut opts = div().flex().flex_col().gap_1p5();
            for (o_idx, opt) in q.options.iter().enumerate() {
                let val = opt.value.clone().unwrap_or_else(|| opt.label.clone());
                let is_sel = selected.iter().any(|v| v == &val);
                let r_id = req_id.clone();
                let q_id = q.id.clone();
                let multi = q.multi_select;
                opts = opts.child(
                    div()
                        .id(("uinput-opt", o_idx))
                        .role(Role::Button)
                        .aria_label(opt.label.clone())
                        .px_2p5()
                        .py_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(if is_sel {
                            palette.primary
                        } else {
                            palette.border_subtle
                        }))
                        .bg(rgb(if is_sel {
                            palette.info_bg
                        } else {
                            palette.bg_elevated
                        }))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_user_input_option(
                                r_id.clone(),
                                q_id.clone(),
                                val.clone(),
                                multi,
                                cx,
                            );
                        }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(palette.bg_chip))
                                .text_size(px(11.))
                                .text_color(rgb(palette.fg_muted))
                                .child(format!("{}", o_idx + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(if is_sel {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(palette.fg_primary))
                                        .child(opt.label.clone()),
                                )
                                .when(!opt.description.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(palette.fg_muted))
                                            .child(opt.description.clone()),
                                    )
                                }),
                        ),
                );
            }
            card = card.child(opts);

            if q.allow_custom_answer.unwrap_or(true) {
                card = card.child(self.custom_answer_input.clone());
            }
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .when(step > 0, |el| {
                            el.child(
                                div()
                                    .id("uinput-prev")
                                    .role(Role::Button)
                                    .aria_label("Previous question")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_chip))
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.fg_primary))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.step_user_input(
                                            &prev_item,
                                            step.saturating_sub(1),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(s.back),
                            )
                        })
                        .when(step + 1 < total, |el| {
                            el.child(
                                div()
                                    .id("uinput-next")
                                    .role(Role::Button)
                                    .aria_label("Next question")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_chip))
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.fg_primary))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.step_user_input(
                                            &next_item,
                                            (step + 1).min(total - 1),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(s.next),
                            )
                        }),
                )
                .child(
                    div()
                        .id("uinput-submit")
                        .role(Role::Button)
                        .aria_label(s.submit_answer)
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.primary))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.primary_fg))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.submit_pending_user_input(&item_clone, window, cx);
                        }))
                        .child(s.submit_answer),
                ),
        );

        card.into_any_element()
    }

    fn render_secret_request_card(
        &self,
        item: &TurnItem,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.state.locale.strings();
        let item_id = item.id.clone();
        let draft = self.state.secret_drafts.get(&item_id);
        let revealed = draft.is_some_and(|d| d.revealed);
        let submitting = draft.is_some_and(|d| d.submitting);
        let error = draft.and_then(|d| d.error.clone());
        let label = item
            .label
            .clone()
            .or_else(|| item.title.clone())
            .unwrap_or_else(|| s.secret_needed.to_owned());
        let reveal_id = item_id.clone();
        let decline_id = item_id.clone();
        let active_field_idx = if item.fields.is_empty() {
            0
        } else {
            self.active_secret_field_index.min(item.fields.len() - 1)
        };
        let active_field_label = item.fields.get(active_field_idx).map(|f| {
            if f.label.is_empty() {
                f.name.clone()
            } else {
                f.label.clone()
            }
        });

        let field_tabs = if item.fields.len() > 1 {
            let mut row = div().flex().flex_wrap().items_center().gap_1p5();
            for (f_idx, field) in item.fields.iter().enumerate() {
                let is_active = f_idx == active_field_idx;
                let has_val = draft
                    .and_then(|d| d.field_values.get(&field.name))
                    .is_some_and(|v| !v.is_empty());
                let tab_label = if field.label.is_empty() {
                    field.name.clone()
                } else {
                    field.label.clone()
                };
                let display = if has_val {
                    format!("{tab_label} ✓")
                } else {
                    tab_label.clone()
                };
                let target_item_id = item_id.clone();
                let all_fields = item.fields.clone();
                row = row.child(
                    div()
                        .id(("secret-field-tab", f_idx))
                        .role(Role::Button)
                        .aria_label(tab_label)
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(if is_active {
                            palette.primary
                        } else {
                            palette.border_subtle
                        }))
                        .bg(rgb(if is_active {
                            palette.info_bg
                        } else {
                            palette.bg_chip
                        }))
                        .text_size(px(11.5))
                        .text_color(rgb(if is_active {
                            palette.fg_primary
                        } else {
                            palette.fg_secondary
                        }))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_secret_field(
                                &target_item_id,
                                &all_fields,
                                f_idx,
                                window,
                                cx,
                            );
                        }))
                        .child(display),
                );
            }
            Some(row)
        } else {
            None
        };

        div()
            .w_full()
            .rounded_xl()
            .border_1()
            .border_color(rgb(palette.warning_border))
            .bg(rgb(palette.bg_card))
            .p_3()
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
                            .gap_1p5()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.warning_fg))
                            .child(icon(ICON_LOCK, 13.5, palette.warning_fg))
                            .child(s.secret_needed),
                    )
                    .when_some(item.url.clone(), |el, url| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(palette.fg_muted))
                                .child(url),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(palette.fg_primary))
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.fg_muted))
                    .child(s.secret_never_saved_hint),
            )
            .when_some(field_tabs, |el, tabs| el.child(tabs))
            .when_some(active_field_label, |el, field_label| {
                el.child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_secondary))
                        .child(field_label),
                )
            })
            .when_some(error, |el, err| {
                el.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.error_fg))
                        .child(err),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(self.secret_input.clone()))
                    .child(
                        div()
                            .id("secret-toggle-reveal")
                            .role(Role::Button)
                            .aria_label(if revealed { s.hide } else { s.show })
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette.border_input))
                            .bg(rgb(palette.bg_chip))
                            .text_size(px(12.))
                            .text_color(rgb(palette.fg_secondary))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_secret_reveal(&reveal_id, cx);
                            }))
                            .child(if revealed { s.hide } else { s.show }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("secret-decline")
                            .role(Role::Button)
                            .aria_label(s.decline)
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette.border_input))
                            .bg(rgb(palette.bg_chip))
                            .text_size(px(12.))
                            .text_color(rgb(palette.fg_secondary))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.decline_secret(decline_id.clone(), window, cx);
                            }))
                            .child(s.decline),
                    )
                    .child(
                        div()
                            .id("secret-save")
                            .role(Role::Button)
                            .aria_label(s.save_secret)
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.primary))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.primary_fg))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !submitting {
                                    this.submit_active_secret(window, cx);
                                }
                            }))
                            .child(if submitting { s.saving } else { s.save_secret }),
                    ),
            )
            .into_any_element()
    }

    fn render_queued_panel(
        &self,
        thread: &crate::state::ThreadState,
        queued: &[&crate::wire::OrchestrationRun],
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.state.locale.strings();
        let held = thread.is_queue_held();
        let mut panel = div()
            .w_full()
            .rounded_xl()
            .border_1()
            .border_color(rgb(palette.border_subtle))
            .bg(rgb(palette.bg_card))
            .p_2p5()
            .flex()
            .flex_col()
            .gap_1p5()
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
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg_muted))
                                    .child(format!("{} ({})", s.queued_header, queued.len())),
                            )
                            .when(held, |el| {
                                el.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(palette.warning_bg))
                                        .text_size(px(10.5))
                                        .text_color(rgb(palette.warning_fg))
                                        .child(s.queue_held),
                                )
                            }),
                    )
                    .when(held, |el| {
                        el.child(
                            div()
                                .id("resume-queue-btn")
                                .role(Role::Button)
                                .aria_label(s.resume_queue)
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(rgb(palette.primary))
                                .text_size(px(11.))
                                .text_color(rgb(palette.primary_fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.resume_queue(cx)))
                                .child(s.resume_queue),
                        )
                    }),
            );

        for (idx, run) in queued.iter().enumerate() {
            let text = thread
                .message_for_run(run)
                .map(|m| m.text.clone())
                .unwrap_or_else(|| format!("Queued message #{}", idx + 1));
            let preview: String = text.chars().take(84).collect();
            let run_edit = run.id.clone();
            let edit_text = text.clone();
            let run_steer = run.id.clone();
            let run_cancel = run.id.clone();

            panel = panel.child(
                div()
                    .px_2()
                    .py_1p5()
                    .rounded_lg()
                    .bg(rgb(palette.bg_elevated))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .text_color(rgb(palette.fg_primary))
                            .child(preview),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id(("q-edit", idx))
                                    .role(Role::Button)
                                    .aria_label(s.edit)
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.bg_chip))
                                    .text_size(px(11.))
                                    .text_color(rgb(palette.fg_secondary))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let caret = edit_text.encode_utf16().count();
                                        this.state.editing_queued_run_id = Some(run_edit.clone());
                                        this.composer.update(cx, |c, cx| {
                                            c.set_text_and_caret(
                                                edit_text.clone(),
                                                caret,
                                                window,
                                                cx,
                                            );
                                            c.focus.focus(window, cx);
                                        });
                                        this.publish_dom_state();
                                        cx.notify();
                                    }))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(icon(ICON_PENCIL, 11., palette.fg_muted))
                                    .child(s.edit),
                            )
                            .child(
                                div()
                                    .id(("q-steer", idx))
                                    .role(Role::Button)
                                    .aria_label(s.steer)
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.info_bg))
                                    .text_size(px(11.))
                                    .text_color(rgb(palette.info_fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.steer_queued_run(run_steer.clone(), cx);
                                    }))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(icon(ICON_CORNER_UP_RIGHT, 11., palette.info_fg))
                                    .child(s.steer),
                            )
                            .child(
                                div()
                                    .id(("q-cancel", idx))
                                    .role(Role::Button)
                                    .aria_label(s.cancel)
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.bg_chip))
                                    .text_size(px(11.))
                                    .text_color(rgb(palette.error_fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cancel_queued_run(run_cancel.clone(), cx);
                                    }))
                                    .child(s.cancel),
                            ),
                    ),
            );
        }

        panel.into_any_element()
    }

    // -----------------------------------------------------------------------
    // Composer Dock + @ Mentions + Pickers
    // -----------------------------------------------------------------------

    fn render_composer_dock(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = self.state.locale.strings();
        let is_running = self.state.active_run_id().is_some();
        let unresponsive_stop = self
            .state
            .thread
            .as_ref()
            .is_some_and(|t| t.is_stop_unresponsive());
        let can_send = self.state.can_send();
        let editing_queued = self.state.editing_queued_run_id.is_some();

        let active_model_label = self.state.active_model_display_name();
        let active_provider_initials =
            provider_instance_initials(&self.state.active_provider_display_name());
        let runtime_mode = self.state.active_runtime_mode();
        let show_permission_chip = runtime_mode != "full-access";
        let runtime_label = match runtime_mode.as_str() {
            "approval-required" => s.perm_approval,
            "auto-accept-edits" => s.perm_auto_edits,
            "auto" => s.perm_auto,
            _ => s.perm_full_access,
        };
        let is_plan_mode = self.state.active_interaction_mode() == "plan";

        let mut wrapper = div()
            .w_full()
            .max_w(px(776.))
            .mx_auto()
            .px_5()
            .pb(px(19.))
            .pt_0()
            .flex()
            .flex_col()
            .gap_1p5();

        // Active popover (Model / Permission / Settings / ThreadDetails / Locale / Shortcuts).
        if let Some(popover) = self.render_active_popover(palette, cx) {
            wrapper = wrapper.child(popover);
        }

        // `@` File Mention Popup.
        if self.state.mention_query.is_some() && !self.state.mention_results.is_empty() {
            let mut popup = div()
                .w_full()
                .rounded_xl()
                .border_1()
                .border_color(rgb(palette.border_card))
                .bg(rgb(palette.bg_popover))
                .p_1p5()
                .flex()
                .flex_col()
                .gap_0p5();
            for (idx, entry) in self.state.mention_results.iter().take(8).enumerate() {
                let active = idx == self.state.mention_selected_index;
                popup = popup.child(
                    div()
                        .id(("mention-item", idx))
                        .role(Role::Button)
                        .aria_label(entry.path.clone())
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(if active {
                            palette.bg_row_selected
                        } else {
                            palette.bg_popover
                        }))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.accept_mention(idx, window, cx);
                        }))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(palette.fg_primary))
                                .child(entry.path.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(palette.fg_muted))
                                .child(entry.kind.clone()),
                        ),
                );
            }
            wrapper = wrapper.child(popup);
        }

        // Main Sail composer host (`[360, 649, 736x111]`, rounded-2xl, border-1 border_card, bg_card, shadow-composer in light).
        let mut card = div()
            .w_full()
            .rounded_2xl()
            .border_1()
            .border_color(rgb(palette.border_card))
            .bg(if palette.is_dark {
                rgba((palette.bg_card << 8) | 0xcc)
            } else {
                rgb(palette.bg_card)
            })
            .when(!palette.is_dark, |el| {
                el.shadow(vec![BoxShadow {
                    color: rgba(0x0000000d).into(),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
            .flex()
            .flex_col();

        // Editing queued run notice bar.
        if editing_queued {
            card = card.child(
                div()
                    .mx_2p5()
                    .mt_2()
                    .px_2p5()
                    .py_1()
                    .rounded_lg()
                    .bg(rgb(palette.info_bg))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(palette.info_fg))
                            .child(s.editing_queued),
                    )
                    .child(
                        div()
                            .id("cancel-edit-queued")
                            .role(Role::Button)
                            .aria_label(s.cancel)
                            .text_size(px(11.5))
                            .text_color(rgb(palette.fg_muted))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.state.editing_queued_run_id = None;
                                this.composer.update(cx, |c, cx| c.clear(window, cx));
                                this.publish_dom_state();
                                cx.notify();
                            }))
                            .child(s.cancel),
                    ),
            );
        }

        // Pending attachment chips strip.
        if !self.state.pending_attachments.is_empty() {
            let mut strip = div().px_3().pt_2p5().flex().flex_wrap().gap_1p5();
            for (idx, att) in self.state.pending_attachments.iter().enumerate() {
                let remove_id = att.local_id.clone();
                let (status_text, status_color) = match &att.status {
                    AttachmentUploadStatus::Uploading => ("uploading…", palette.warning_fg),
                    AttachmentUploadStatus::Ready(_) => ("ready", palette.success_fg),
                    AttachmentUploadStatus::Failed(_) => ("failed", palette.error_fg),
                };
                strip = strip.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette.border_subtle))
                        .bg(rgb(palette.bg_chip))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(icon(ICON_PAPERCLIP, 12., palette.fg_muted))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.fg_primary))
                                .child(att.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(status_color))
                                .child(status_text),
                        )
                        .child(
                            div()
                                .id(("remove-att", idx))
                                .role(Role::Button)
                                .aria_label(format!("{} {}", s.remove, att.name))
                                .w(px(18.))
                                .h(px(18.))
                                .rounded_sm()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_attachment(&remove_id, cx);
                                }))
                                .child(icon(ICON_X, 11.5, palette.fg_muted)),
                        ),
                );
            }
            card = card.child(strip);
        }

        // Borderless composer text input (`px-4 pt-4 pb-2 min-h-[70px]`).
        card = card.child(self.composer.clone());

        // Composer bottom toolbar (`h-[40px] px-2 pb-2`, exact match to `ComposerControlsBar`):
        // Left: 28x28 Paperclip.
        // Right (`gap-2`): Model label (no chevron) + optional Permission/Plan pills + Ellipsis + Mic + 32x32 circular Submit.
        let send_label = if editing_queued {
            s.save_edit
        } else if self.state.pending_dispatch.is_some() {
            s.sending
        } else if is_running {
            s.queue_send
        } else {
            s.send
        };

        let has_sendable = !self.composer.read(cx).text().trim().is_empty()
            || !self.state.ready_attachments().is_empty();
        let send_active = can_send && (has_sendable || editing_queued);

        card = card.child(
            div()
                .h(px(40.))
                .px_2()
                .pb_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .id("attach-btn")
                        .role(Role::Button)
                        .aria_label(s.attach)
                        .w(px(28.))
                        .h(px(28.))
                        .rounded_lg()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_attachment(cx);
                        }))
                        .child(icon(ICON_PAPERCLIP, 16., palette.fg_muted)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            div()
                                .id("model-picker-btn")
                                .role(Role::Button)
                                .aria_label("Select model")
                                .h(px(28.))
                                .px_2()
                                .rounded_lg()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg_secondary))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_popover(ActivePopover::ModelPicker, cx);
                                }))
                                .child(render_provider_instance_icon(
                                    &active_provider_initials,
                                    false,
                                    palette.bg_card,
                                    palette,
                                ))
                                .child(active_model_label),
                        )
                        .when(show_permission_chip, |bar| {
                            bar.child(
                                div()
                                    .id("permission-picker-btn")
                                    .role(Role::Button)
                                    .aria_label("Permission mode")
                                    .h(px(28.))
                                    .px_2()
                                    .rounded_lg()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.fg_muted))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_popover(ActivePopover::PermissionPicker, cx);
                                    }))
                                    .child(icon(ICON_SHIELD, 13., palette.fg_muted))
                                    .child(runtime_label),
                            )
                        })
                        .when(is_plan_mode, |bar| {
                            bar.child(
                                div()
                                    .id("plan-mode-toggle")
                                    .role(Role::Button)
                                    .aria_label(s.plan_mode)
                                    .h(px(28.))
                                    .px_2()
                                    .rounded_lg()
                                    .bg(rgb(palette.info_bg))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.info_fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_interaction_mode("default".to_owned(), cx);
                                    }))
                                    .child(icon(ICON_COMPASS, 13., palette.info_fg))
                                    .child(s.plan_mode),
                            )
                        })
                        .child(
                            div()
                                .id("composer-poteto-btn")
                                .role(Role::Button)
                                .aria_label("Enable Poteto mode for this session")
                                .h(px(28.))
                                .px_2()
                                .rounded_lg()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg_secondary))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_popover(ActivePopover::PermissionPicker, cx);
                                }))
                                .child(icon(ICON_CROWN, 16., palette.fg_muted))
                                .child("Poteto"),
                        )
                        .child(
                            div()
                                .id("composer-mic-btn")
                                .role(Role::Button)
                                .aria_label("Voice input")
                                .w(px(28.))
                                .h(px(28.))
                                .rounded_lg()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                .cursor_pointer()
                                .child(icon(ICON_MIC, 16., palette.fg_muted)),
                        )
                        .when(is_running && self.state.can_operate(), |bar| {
                            if unresponsive_stop && self.state.environment.supports_force_stop {
                                bar.child(
                                    div()
                                        .id("force-stop-button")
                                        .role(Role::Button)
                                        .aria_label(s.force_stop)
                                        .h(px(32.))
                                        .px_3()
                                        .rounded_full()
                                        .bg(rgb(0xdc2626))
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(12.))
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.force_stop_thread(cx);
                                        }))
                                        .child(icon(ICON_SQUARE_FILL, 11., 0xffffff))
                                        .child(s.force_stop),
                                )
                            } else {
                                bar.child(
                                    div()
                                        .id("stop-button")
                                        .role(Role::Button)
                                        .aria_label(s.stop)
                                        .w(px(32.))
                                        .h(px(32.))
                                        .rounded_full()
                                        .bg(rgb(0xdc2626))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_active_run(cx);
                                        }))
                                        .child(icon(ICON_SQUARE_FILL, 11., 0xffffff)),
                                )
                            }
                        })
                        .when(
                            editing_queued
                                || !(is_running && self.state.can_operate() && !has_sendable),
                            |bar| {
                                bar.child(if editing_queued {
                                    div()
                                        .id("send-button")
                                        .role(Role::Button)
                                        .aria_label(send_label)
                                        .h(px(32.))
                                        .px_3()
                                        .rounded_full()
                                        .bg(rgb(palette.primary))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(12.))
                                        .text_color(rgb(palette.primary_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let text = this.composer.read(cx).text().to_owned();
                                            this.submit_message(text, None, window, cx);
                                        }))
                                        .child(icon(ICON_CHECK, 13.5, palette.primary_fg))
                                        .child(send_label)
                                        .into_any_element()
                                } else {
                                    div()
                                        .id("send-button")
                                        .role(Role::Button)
                                        .aria_label(send_label)
                                        .w(px(32.))
                                        .h(px(32.))
                                        .rounded_full()
                                        .bg(rgb(if send_active {
                                            palette.primary
                                        } else {
                                            palette.bg_button_muted
                                        }))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let text = this.composer.read(cx).text().to_owned();
                                            this.submit_message(text, None, window, cx);
                                        }))
                                        .child(icon(
                                            ICON_SUBMIT_ARROW,
                                            14.,
                                            if send_active {
                                                palette.primary_fg
                                            } else {
                                                palette.fg_muted
                                            },
                                        ))
                                        .into_any_element()
                                })
                            },
                        ),
                ),
        );

        wrapper = wrapper.child(card);
        wrapper
    }

    fn render_active_popover(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = self.state.locale.strings();
        match self.state.active_popover {
            ActivePopover::None => None,
            ActivePopover::ModelPicker => {
                let current = self.state.active_model_selection();
                let mut panel = div()
                    .w_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_popover))
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_1p5();
                if self.state.environment.providers.is_empty() {
                    panel = panel.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(palette.fg_muted))
                            .child("No models reported by server."),
                    );
                } else {
                    let mut opt_idx = 0usize;
                    for prov in &self.state.environment.providers {
                        if !prov.enabled {
                            continue;
                        }
                        panel = panel.child(
                            div()
                                .px_2()
                                .pt_1()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg_muted))
                                .child(prov.display_name.clone()),
                        );
                        for model in &prov.models {
                            let is_cur = current.as_ref().is_some_and(|c| {
                                c.instance_id == prov.instance_id && c.model == model.slug
                            });
                            let sel = ModelSelection {
                                instance_id: prov.instance_id.clone(),
                                model: model.slug.clone(),
                                options: None,
                            };
                            panel = panel.child(
                                div()
                                    .id(("model-opt", opt_idx))
                                    .role(Role::Button)
                                    .aria_label(model.name.clone())
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(if is_cur {
                                        palette.bg_row_selected
                                    } else {
                                        palette.bg_popover
                                    }))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_model_selection(sel.clone(), cx);
                                    }))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(rgb(palette.fg_primary))
                                            .child(model.name.clone()),
                                    )
                                    .when(is_cur, |el| {
                                        el.child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(rgb(palette.primary))
                                                .child("✓"),
                                        )
                                    }),
                            );
                            opt_idx += 1;
                        }
                    }
                }
                Some(panel.into_any_element())
            }
            ActivePopover::PermissionPicker => {
                let current = self.state.active_runtime_mode();
                let is_plan_mode = self.state.active_interaction_mode() == "plan";
                let modes = [
                    ("approval-required", s.perm_approval),
                    ("auto-accept-edits", s.perm_auto_edits),
                    ("auto", s.perm_auto),
                    ("full-access", s.perm_full_access),
                ];
                let mut panel = div()
                    .w_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_popover))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1();
                for (idx, (slug, label)) in modes.into_iter().enumerate() {
                    let is_cur = current == slug;
                    let slug_owned = slug.to_owned();
                    panel = panel.child(
                        div()
                            .id(("perm-opt", idx))
                            .role(Role::Button)
                            .aria_label(label)
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgb(if is_cur {
                                palette.bg_row_selected
                            } else {
                                palette.bg_popover
                            }))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_runtime_mode(slug_owned.clone(), cx);
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.fg_primary))
                                    .child(label),
                            )
                            .when(is_cur, |el| {
                                el.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(palette.primary))
                                        .child("✓"),
                                )
                            }),
                    );
                }
                panel = panel
                    .child(
                        div()
                            .w_full()
                            .h(px(1.))
                            .my_1()
                            .bg(rgb(palette.border_subtle)),
                    )
                    .child(
                        div()
                            .id("plan-mode-menu-toggle")
                            .role(Role::Button)
                            .aria_label(s.plan_mode)
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = if is_plan_mode { "default" } else { "plan" };
                                this.set_interaction_mode(next.to_owned(), cx);
                                this.state.active_popover = ActivePopover::None;
                                cx.notify();
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon(ICON_COMPASS, 13.5, palette.fg_muted))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(rgb(palette.fg_primary))
                                            .child(s.plan_mode),
                                    ),
                            )
                            .when(is_plan_mode, |el| {
                                el.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(palette.primary))
                                        .child("✓"),
                                )
                            }),
                    );
                Some(panel.into_any_element())
            }
            ActivePopover::SettingsMenu => {
                let panel = div()
                    .w_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_popover))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .id("settings-theme-toggle")
                            .role(Role::Button)
                            .aria_label("Toggle theme")
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = this.state.theme.toggle();
                                this.set_theme(next, cx);
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon(
                                        match self.state.theme {
                                            ThemeMode::Dark => ICON_MOON,
                                            ThemeMode::Light => ICON_SUN,
                                        },
                                        14.,
                                        palette.fg_muted,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(rgb(palette.fg_primary))
                                            .child(match self.state.theme {
                                                ThemeMode::Dark => s.theme_dark,
                                                ThemeMode::Light => s.theme_light,
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg_muted))
                                    .child("Switch"),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-locale-open")
                            .role(Role::Button)
                            .aria_label("Language")
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.active_popover = ActivePopover::LocalePicker;
                                cx.notify();
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon(ICON_GLOBE, 14., palette.fg_muted))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(rgb(palette.fg_primary))
                                            .child(self.state.locale.native_name()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(self.state.locale.code().to_uppercase()),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-shortcuts-open")
                            .role(Role::Button)
                            .aria_label(s.shortcuts)
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.active_popover = ActivePopover::ShortcutsHelp;
                                cx.notify();
                            }))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_KEYBOARD, 14., palette.fg_muted))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.fg_primary))
                                    .child(s.shortcuts),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-open-sail")
                            .role(Role::Button)
                            .aria_label("Open Settings in Sail")
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.active_popover = ActivePopover::None;
                                this.open_incumbent(Some("settings"), cx);
                            }))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_EXTERNAL_LINK, 14., palette.fg_muted))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.fg_primary))
                                    .child("Open Settings in Sail"),
                            ),
                    );
                Some(panel.into_any_element())
            }
            ActivePopover::ThreadDetailsMenu => {
                let mut panel = div()
                    .w_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_popover))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1();
                if self.state.can_operate() && self.state.selected_thread_id.is_some() {
                    panel = panel.child(
                        div()
                            .id("details-fork-thread")
                            .role(Role::Button)
                            .aria_label(s.fork)
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.active_popover = ActivePopover::None;
                                this.fork_thread(None, cx);
                            }))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_GIT_FORK, 14., palette.fg_muted))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.fg_primary))
                                    .child(s.fork),
                            ),
                    );
                }
                if self.state.selected_thread_id.is_some() {
                    panel = panel.child(
                        div()
                            .id("details-copy-link")
                            .role(Role::Button)
                            .aria_label(self.state.locale.p06().copy_link)
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.active_popover = ActivePopover::None;
                                this.copy_thread_deep_link(cx);
                            }))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_EXTERNAL_LINK, 14., palette.fg_muted))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.fg_primary))
                                    .child(self.state.locale.p06().copy_link),
                            ),
                    );
                }
                panel = panel.child(
                    div()
                        .id("details-open-sail")
                        .role(Role::Button)
                        .aria_label(s.open_in_sail)
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.active_popover = ActivePopover::None;
                            this.open_incumbent(None, cx);
                        }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon(ICON_EXTERNAL_LINK, 14., palette.fg_muted))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(palette.fg_primary))
                                .child(s.open_in_sail),
                        ),
                );
                Some(panel.into_any_element())
            }
            ActivePopover::LocalePicker => {
                let mut panel = div()
                    .w_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_popover))
                    .p_2()
                    .flex()
                    .flex_wrap()
                    .gap_1p5();
                for (idx, loc) in Locale::ALL.iter().copied().enumerate() {
                    let is_cur = self.state.locale == loc;
                    panel = panel.child(
                        div()
                            .id(("loc-opt", idx))
                            .role(Role::Button)
                            .aria_label(loc.native_name())
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(if is_cur {
                                palette.primary
                            } else {
                                palette.border_subtle
                            }))
                            .bg(rgb(if is_cur {
                                palette.info_bg
                            } else {
                                palette.bg_chip
                            }))
                            .text_size(px(12.))
                            .text_color(rgb(palette.fg_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_locale(loc, cx);
                            }))
                            .child(format!("{} ({})", loc.native_name(), loc.code())),
                    );
                }
                Some(panel.into_any_element())
            }
            ActivePopover::ShortcutsHelp => {
                let rows = [
                    ("Enter", "Send or queue message"),
                    ("Shift + Enter", "Insert newline"),
                    ("Cmd/Ctrl + Enter", "Steer active run"),
                    ("Cmd/Ctrl + Shift + L", "Toggle Dark / Light theme"),
                    ("Cmd/Ctrl + K", "Toggle keyboard shortcuts"),
                    ("1 – 9", "Select user-input question option"),
                    ("Shift + Click", "Select across transcript blocks"),
                    ("Escape", "Close menus / clear selection"),
                ];
                let mut panel = div()
                    .w_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_popover))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg_primary))
                                    .child(s.shortcuts),
                            )
                            .child(
                                div()
                                    .id("close-shortcuts")
                                    .role(Role::Button)
                                    .aria_label(s.dismiss)
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg_muted))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_overlays(cx);
                                    }))
                                    .child("×"),
                            ),
                    );
                for (keys, desc) in rows {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(12.))
                            .child(div().text_color(rgb(palette.fg_secondary)).child(desc))
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.bg_chip))
                                    .text_color(rgb(palette.fg_primary))
                                    .child(keys),
                            ),
                    );
                }
                Some(panel.into_any_element())
            }
        }
    }

    /// Matches Electron Sail's `StandalonePage` + `StandalonePageHeader` + `PairingRouteSurface`
    /// (`apps/web/src/components/ui/standalone-page.tsx` and
    /// `apps/web/src/components/auth/PairingRouteSurface.tsx`) 1:1.
    fn render_relink_screen(
        &self,
        reason: String,
        window: &Window,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let host_context = if !self.state.server_label.is_empty() {
            Some(self.state.server_label.clone())
        } else if !self.state.active_server_url.is_empty() {
            Some(self.state.active_server_url.clone())
        } else {
            None
        };

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(CHAT_FONT)
            .text_size(px(14.))
            .text_color(rgb(palette.fg_primary))
            .bg(rgb(palette.bg_canvas))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(WORKSPACE_TOPBAR_HEIGHT))
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_end()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        handle_titlebar_mouse_down(event, window, false);
                    })
                    .when_some(
                        self.render_window_controls(window, palette),
                        |el, controls| el.child(controls),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .px_6()
                    .py_10()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        // Exact `StandalonePage` column: transparent over `bg-background`, max-w-[526px]
                        div()
                            .w(px(526.))
                            .max_w_full()
                            .flex()
                            .flex_col()
                            // Exact `StandalonePageHeader`: Sail wordmark row + 20px title + 14px muted description
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(sail_brand_mark(16.0))
                                            .child(
                                                div()
                                                    .text_size(px(18.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.fg_primary))
                                                    .child("Sail"),
                                            ),
                                    )
                                    .when_some(host_context, |row, ctx| {
                                        row.child(
                                            div()
                                                .text_size(px(14.))
                                                .text_color(rgb(palette.fg_muted))
                                                .child(ctx),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("pair-heading")
                                    .role(Role::Heading)
                                    .aria_label("Pair with this environment")
                                    .mt_6()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg_primary))
                                    .child("Pair with this environment"),
                            )
                            .child(
                                div()
                                    .mt_2()
                                    .text_size(px(14.))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(reason),
                            )
                            // Form (`mt-6 space-y-4`)
                            .child(
                                div()
                                    .mt_6()
                                    .flex()
                                    .flex_col()
                                    .gap_4()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.fg_primary))
                                                    .child("Pairing token"),
                                            )
                                            .child(self.credential_input.clone()),
                                    )
                                    .when_some(self.state.error_banner.clone(), |el, err| {
                                        el.child(
                                            div()
                                                .px_3()
                                                .py_2()
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(palette.error_border))
                                                .bg(rgb(palette.error_bg))
                                                .text_size(px(13.))
                                                .text_color(rgb(palette.error_fg))
                                                .child(err),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id("submit-pair")
                                                    .role(Role::Button)
                                                    .aria_label("Continue")
                                                    .min_w(px(80.))
                                                    .h(px(28.))
                                                    .px_3()
                                                    .rounded(px(8.))
                                                    .border_1()
                                                    .border_color(rgb(palette.primary))
                                                    .bg(rgb(palette.primary))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.primary_fg))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        let cred = this
                                                            .credential_input
                                                            .read(cx)
                                                            .text()
                                                            .to_owned();
                                                        this.submit_credential(cred, window, cx);
                                                    }))
                                                    .child("Continue"),
                                            )
                                            .child(
                                                div()
                                                    .id("pair-reload-app")
                                                    .role(Role::Button)
                                                    .aria_label("Reload app")
                                                    .min_w(px(93.))
                                                    .h(px(28.))
                                                    .px_3()
                                                    .rounded(px(8.))
                                                    .border_1()
                                                    .border_color(rgb(palette.border_input))
                                                    .bg(rgb(if palette.is_dark { 0x090909 } else { palette.bg_canvas }))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.fg_primary))
                                                    .cursor_pointer()
                                                    .hover(move |st| {
                                                        st.bg(rgb(palette.bg_row_hover))
                                                    })
                                                    .on_click(cx.listener(|this, _, _window, cx| {
                                                        this.retry_now(cx);
                                                    }))
                                                    .child("Reload app"),
                                            ),
                                    ),
                            )
                            // Helper footer matching `PairingRouteSurface` (`mt-6 rounded-lg border border-border/70 bg-background/55 px-3 py-3 text-xs text-muted-foreground`)
                            .child(
                                div()
                                    .mt_6()
                                    .px_3()
                                    .py_3()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgb(palette.border_subtle))
                                    .bg(rgb(palette.bg_canvas))
                                    .text_size(px(12.))
                                    .line_height(px(18.))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(
                                        "This environment accepts one-time pairing tokens. Pairing links can open this page directly, or you can paste the token here.",
                                    ),
                            ),
                    ),
            )
    }

    fn render_sidebar_control(
        &self,
        id: &'static str,
        window: &Window,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let collapsed = self.state.sidebar_collapsed;
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(if collapsed {
                "Expand sidebar"
            } else {
                "Toggle sidebar"
            })
            .occlude()
            .absolute()
            .left(px(sidebar_titlebar_positions(
                cfg!(target_os = "macos"),
                window.is_fullscreen(),
            )
            .0))
            .top(px((WORKSPACE_TOPBAR_HEIGHT - SIDEBAR_TRIGGER_SIZE) / 2.))
            .w(px(SIDEBAR_TRIGGER_SIZE))
            .h(px(SIDEBAR_TRIGGER_SIZE))
            .rounded_lg()
            .flex()
            .items_center()
            .justify_center()
            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.sidebar_collapsed = !this.state.sidebar_collapsed;
                cx.notify();
            }))
            .child(icon(
                if collapsed {
                    ICON_PANEL_LEFT
                } else {
                    ICON_PANEL_LEFT_CLOSE
                },
                16.,
                palette.fg_primary,
            ))
    }

    pub(crate) fn render_window_controls(
        &self,
        window: &Window,
        palette: ThemePalette,
    ) -> Option<AnyElement> {
        if cfg!(target_os = "macos")
            || cfg!(target_arch = "wasm32")
            || !matches!(window.window_decorations(), Decorations::Client { .. })
        {
            return None;
        }
        let controls = window.window_controls();
        let mut group = div().flex().items_center().gap_1().ml_2();
        if controls.minimize {
            group = group.child(
                div()
                    .id("win-min-btn")
                    .role(Role::Button)
                    .aria_label("Minimize window")
                    .window_control_area(WindowControlArea::Min)
                    .w(px(28.))
                    .h(px(28.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(rgb(palette.fg_secondary))
                    .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, window, _| window.minimize_window())
                    .child("−"),
            );
        }
        if controls.maximize {
            group = group.child(
                div()
                    .id("win-max-btn")
                    .role(Role::Button)
                    .aria_label("Maximize window")
                    .window_control_area(WindowControlArea::Max)
                    .w(px(28.))
                    .h(px(28.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .text_color(rgb(palette.fg_secondary))
                    .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, window, _| window.zoom_window())
                    .child("□"),
            );
        }
        group = group.child(
            div()
                .id("win-close-btn")
                .role(Role::Button)
                .aria_label("Close window")
                .window_control_area(WindowControlArea::Close)
                .w(px(28.))
                .h(px(28.))
                .rounded_md()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(rgb(palette.fg_secondary))
                .hover(|st| {
                    st.bg(rgb(palette.error_bg))
                        .text_color(rgb(palette.error_fg))
                })
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, window, _| window.remove_window())
                .child("×"),
        );
        Some(group.into_any_element())
    }
}

impl Render for ChatApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_arch = "wasm32")]
        {
            let focus_slug = if self.composer.read(cx).focus.is_focused(window) {
                "composer"
            } else {
                "other"
            };
            crate::web::attribute("focus", focus_slug);
            self.publish_scroll_dom_state();
        }

        let palette = self.state.theme.palette();
        let sidebar_collapsed = self.state.sidebar_collapsed;
        if let ConnectionPhase::Revoked { reason } = &self.state.connection {
            return self
                .render_relink_screen(reason.clone(), window, palette, cx)
                .into_any_element();
        }
        if self.pending_scroll_to_bottom && self.state.scroll_anchored_to_bottom {
            self.pending_scroll_to_bottom = false;
            self.transcript_scroll.scroll_to_bottom();
        }

        let s = self.state.locale.strings();
        let title = self.state.active_thread_title();
        let project_title = self.state.active_thread_shell().and_then(|t| {
            self.state
                .shell
                .projects
                .iter()
                .find(|p| p.id == t.project_id)
                .map(|p| p.title.clone())
        });
        let read_only = self.state.is_read_only();
        let stale = self.state.is_stale();
        let is_forked = self
            .state
            .active_thread_shell()
            .is_some_and(|t| t.forked_from.is_some());
        let has_selection = self.state.transcript_selection.is_some();
        let recorded_diff_maximized =
            self.recorded_diff_maximized && self.recorded_diff().is_some();
        let any_text_input_focused = self.composer.read(cx).focus.is_focused(window)
            || self.custom_answer_input.read(cx).focus.is_focused(window)
            || self.secret_input.read(cx).focus.is_focused(window)
            || self.credential_input.read(cx).focus.is_focused(window);
        let quick_pick_active = !any_text_input_focused
            && self
                .state
                .thread
                .as_ref()
                .is_some_and(|t| !t.pending_user_inputs().is_empty());

        div()
            .id("chat-root")
            .relative()
            .key_context(if quick_pick_active {
                "ChatRoot UserInputQuickPick"
            } else {
                "ChatRoot"
            })
            .track_focus(&self.root_focus)
            .size_full()
            .flex()
            .font_family(CHAT_FONT)
            .text_size(px(14.))
            .text_color(rgb(palette.fg_primary))
            .bg(rgb(palette.bg_canvas))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.handle_p06_key_down(event, window, cx);
            }))
            .on_action(|_: &NextFocus, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousFocus, window, cx| window.focus_prev(cx))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| {
                let next = this.state.theme.toggle();
                this.set_theme(next, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleShortcuts, _, cx| {
                this.toggle_popover(ActivePopover::ShortcutsHelp, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
                if this.state.active_modal == ActiveModal::CommandPalette {
                    this.close_modal_and_restore_focus(window, cx);
                } else {
                    this.open_command_palette(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.open_settings_section(SettingsSection::General, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenProjects, _, cx| {
                this.open_projects_modal(cx);
            }))
            .on_action(cx.listener(|this, _: &NavigateBackAction, window, cx| {
                this.navigate_back(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NavigateForwardAction, window, cx| {
                this.navigate_forward(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyTranscriptSelection, _, cx| {
                this.copy_selected_transcript(cx);
            }))
            .on_action(cx.listener(|this, _: &ClosePopover, window, cx| {
                if this.state.active_modal != ActiveModal::None {
                    this.close_modal_and_restore_focus(window, cx);
                } else {
                    this.close_overlays(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickOption1, _, cx| {
                this.handle_quick_option_key(1, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption2, _, cx| {
                this.handle_quick_option_key(2, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption3, _, cx| {
                this.handle_quick_option_key(3, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption4, _, cx| {
                this.handle_quick_option_key(4, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption5, _, cx| {
                this.handle_quick_option_key(5, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption6, _, cx| {
                this.handle_quick_option_key(6, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption7, _, cx| {
                this.handle_quick_option_key(7, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption8, _, cx| {
                this.handle_quick_option_key(8, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOption9, _, cx| {
                this.handle_quick_option_key(9, cx);
            }))
            .when(!self.state.sidebar_collapsed, |root| {
                root.child(self.render_sidebar(window, palette, cx))
            })
            .child(if recorded_diff_maximized {
                div().w_0().h_0().into_any_element()
            } else if self.state.workspace_view == WorkspaceView::Boats {
                self.render_boats_workspace(window, palette, cx)
            } else {
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        // Exact Sail `ThreadHeader`: h-[52px], pl-5 pr-3, NO bottom border.
                        // Left: [14x14 ProjectMonogram] Project / Thread title.
                        // Right: 4 x 28x28 icon buttons (`Maximize2`, `SquareMenu`, `PanelBottom`, `PanelRight`).
                        div()
                            .id("thread-header-bar")
                            .h(px(WORKSPACE_TOPBAR_HEIGHT))
                            .flex_shrink_0()
                            .pl(workspace_header_left(window, self.state.sidebar_collapsed))
                            .pr(px(13.))
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, move |event, window, _| {
                                handle_titlebar_mouse_down(event, window, sidebar_collapsed);
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .items_center()
                                    .gap_3()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .when_some(project_title, |el, proj| {
                                        el.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w_0()
                                                .child(render_project_monogram(
                                                    &proj,
                                                    14.,
                                                    palette.bg_canvas,
                                                    palette,
                                                ))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(14.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(palette.fg_muted))
                                                        .child(proj),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(14.))
                                                .text_color(rgb(palette.fg_muted))
                                                .child("/"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("thread-heading")
                                            .role(Role::Heading)
                                            .aria_label(title.clone())
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_size(px(14.))
                                            .text_color(rgb(palette.fg_primary))
                                            .child(title),
                                    )
                                    .when(is_forked, |el| {
                                        el.child(
                                            div()
                                                .ml_1()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(rgb(palette.info_bg))
                                                .text_size(px(11.))
                                                .text_color(rgb(palette.info_fg))
                                                .child(s.forked_from_banner),
                                        )
                                    })
                                    .when(read_only, |el| {
                                        el.child(
                                            div()
                                                .ml_1()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgb(palette.warning_border))
                                                .bg(rgb(palette.warning_bg))
                                                .text_size(px(11.))
                                                .text_color(rgb(palette.warning_fg))
                                                .child(s.read_only_badge),
                                        )
                                    })
                                    .when(stale, |el| {
                                        el.child(
                                            div()
                                                .ml_1()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgb(palette.border_subtle))
                                                .bg(rgb(palette.bg_chip))
                                                .text_size(px(11.))
                                                .text_color(rgb(palette.fg_muted))
                                                .child(s.stale_badge),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_1()
                                    .when(has_selection, |bar| {
                                        bar.child(
                                            div()
                                                .id("copy-selection-btn")
                                                .role(Role::Button)
                                                .aria_label(s.copy_selection)
                                                .h(px(28.))
                                                .px_2p5()
                                                .rounded_lg()
                                                .bg(rgb(palette.primary))
                                                .flex()
                                                .items_center()
                                                .text_size(px(11.5))
                                                .text_color(rgb(palette.primary_fg))
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.copy_selected_transcript(cx);
                                                }))
                                                .child(s.copy_selection),
                                        )
                                        .child(
                                            div()
                                                .id("clear-selection-btn")
                                                .role(Role::Button)
                                                .aria_label(s.clear_selection)
                                                .h(px(28.))
                                                .px_2()
                                                .rounded_lg()
                                                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                                .flex()
                                                .items_center()
                                                .text_size(px(11.5))
                                                .text_color(rgb(palette.fg_muted))
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.state.transcript_selection = None;
                                                    this.publish_dom_state();
                                                    cx.notify();
                                                }))
                                                .child(s.clear_selection),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("header-details-btn")
                                            .role(Role::Button)
                                            .aria_label("Toggle thread details panel")
                                            .w(px(28.))
                                            .h(px(28.))
                                            .rounded_lg()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_popover(
                                                    ActivePopover::ThreadDetailsMenu,
                                                    cx,
                                                );
                                            }))
                                            .child(icon(ICON_SQUARE_MENU, 16., palette.fg_muted)),
                                    )
                                    .when(self.recorded_diff().is_none(), |bar| {
                                        bar.child(
                                            div()
                                                .id("header-terminal-btn")
                                                .role(Role::Button)
                                                .aria_label("Toggle terminal drawer")
                                                .w(px(28.))
                                                .h(px(28.))
                                                .rounded_lg()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_incumbent(Some("terminal"), cx);
                                                }))
                                                .child(icon(
                                                    ICON_PANEL_BOTTOM,
                                                    16.,
                                                    palette.fg_muted,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("header-diff-btn")
                                                .role(Role::Button)
                                                .aria_label("Toggle right panel")
                                                .w(px(28.))
                                                .h(px(28.))
                                                .rounded_lg()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.recorded_diff().is_some() {
                                                        this.recorded_diff_target = None;
                                                        this.recorded_diff_tree_cache
                                                            .get_mut()
                                                            .take();
                                                        this.recorded_diff_selection.clear();
                                                        this.recorded_diff_copied_path = None;
                                                        this.recorded_diff_syntax.get_mut().clear();
                                                        cx.notify();
                                                    } else {
                                                        this.open_incumbent(Some("diff"), cx);
                                                    }
                                                }))
                                                .child(icon(
                                                    ICON_PANEL_RIGHT,
                                                    16.,
                                                    palette.fg_muted,
                                                )),
                                        )
                                    })
                                    .when_some(
                                        self.render_window_controls(window, palette),
                                        |bar, controls| bar.child(controls),
                                    ),
                            ),
                    )
                    .when_some(self.render_banner(palette, cx), |el, banner| {
                        el.child(banner)
                    })
                    .when_some(
                        self.render_forwarded_boat_banner(palette, cx),
                        |el, boat_banner| el.child(boat_banner),
                    )
                    .when_some(self.state.status_toast.clone(), |el, toast| {
                        el.child(
                            div()
                                .w_full()
                                .max_w(px(736.))
                                .mx_auto()
                                .mt_2()
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(palette.success_border))
                                .bg(rgb(palette.success_bg))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(palette.success_fg))
                                        .child(toast),
                                )
                                .child(
                                    div()
                                        .id("dismiss-toast")
                                        .role(Role::Button)
                                        .aria_label(s.dismiss)
                                        .text_size(px(11.))
                                        .text_color(rgb(palette.fg_muted))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.status_toast = None;
                                            this.publish_dom_state();
                                            cx.notify();
                                        }))
                                        .child("×"),
                                ),
                        )
                    })
                    .child(self.render_transcript(palette, cx))
                    .when_some(self.render_interactive_deck(palette, cx), |el, deck| {
                        el.child(deck)
                    })
                    .child(self.render_composer_dock(palette, cx))
                    .into_any_element()
            })
            .when_some(
                self.render_recorded_diff(window, palette, cx),
                |root, panel| root.child(panel),
            )
            .child(self.render_sidebar_control("sidebar-toggle-btn", window, palette, cx))
            .when_some(
                self.render_notification_toasts(palette, cx),
                |root, toasts| root.child(toasts),
            )
            .when_some(self.render_active_modal(palette, cx), |root, modal| {
                root.child(modal)
            })
            .into_any_element()
    }
}

/// Detects an active `@query` mention token ending at `caret_utf16`.
/// Returns `(byte_index_of_at_sign, query_string)`.
pub fn detect_mention_query(text: &str, caret_utf16: usize) -> Option<(usize, String)> {
    let caret_byte = byte_offset(text, caret_utf16).min(text.len());
    let before = &text[..caret_byte];
    let at_pos = before.rfind('@')?;
    // `@` must be at start or preceded by whitespace.
    if at_pos > 0
        && let Some(prev) = before[..at_pos].chars().next_back()
        && !prev.is_whitespace()
    {
        return None;
    }
    let query = &before[at_pos + 1..];
    if query.contains(char::is_whitespace) {
        return None;
    }
    Some((at_pos, query.to_owned()))
}

#[cfg(not(target_arch = "wasm32"))]
fn guess_mime_type(name: &str) -> String {
    let ext = name
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "txt" | "md" | "rs" | "ts" | "tsx" | "js" | "json" => "text/plain",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_sidebar_reserves_native_titlebar_controls() {
        assert_eq!(sidebar_titlebar_positions(true, false), (91., 130.));
        assert_eq!(sidebar_titlebar_positions(true, true), (13., 52.));
        assert_eq!(sidebar_titlebar_positions(false, false), (13., 52.));
        assert!(sidebar_control_contains(
            gpui::point(px(105.), px(26.)),
            true,
            false
        ));
        assert!(!sidebar_control_contains(
            gpui::point(px(80.), px(26.)),
            true,
            false
        ));
        assert!(!sidebar_control_contains(
            gpui::point(px(130.), px(26.)),
            true,
            false
        ));
    }

    #[test]
    fn detects_at_mentions_at_caret_boundaries() {
        assert_eq!(
            detect_mention_query("check @src/ma", 13),
            Some((6, "src/ma".to_owned()))
        );
        assert_eq!(detect_mention_query("@", 1), Some((0, String::new())));
        assert_eq!(detect_mention_query("email@domain.com", 16), None);
        assert_eq!(detect_mention_query("check @src/math.ts now", 22), None);
    }
}
