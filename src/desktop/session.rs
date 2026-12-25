mod keyboard;
pub(super) mod navigation_benchmark;
mod preload;

use super::{agent_page, find};

use crate::hash::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};
use url::Url;

use crate::{
    browser::{
        Browse, BrowseResult, FrameNavigation, Network, Page, Submission, download::Download,
    },
    css::{Cursor, Viewport},
    html::{
        NodeId,
        forms::{self, Input},
    },
    js::{EnterKey, PointerClick, history},
    layout::{FragmentKind, LayoutPage, Rect, TextAlignment},
    raster::{Frame, RasterMeasurer},
};

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) enum Action {
    Address(String, Option<f64>),
    Local(Result<(Url, String), String>, bool),
    Link(Url, Url),
    InstallExtension(crate::browser::store::Listing, std::path::PathBuf),
    Back,
    Forward,
    Reload,
    ReloadUncached,
}

pub(super) struct RtcFramePermit(pub(super) Arc<AtomicBool>);
impl Drop for RtcFramePermit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) enum Command {
    RefreshPeriod(u64),
    Preload(bool),
    Diagnostics(bool),
    SettingsChanged,
    DisplayRequirements(Result<(), String>),
    AgentPage {
        request: agent_page::Request,
        #[serde(skip)]
        cancel: Arc<AtomicBool>,
    },
    Navigate {
        action: Action,
        version: u64,
        scroll: f64,
        #[serde(skip)]
        cancel: Arc<AtomicBool>,
    },
    Resize {
        viewport: Viewport,
        zoom: u16,
        scroll: f64,
    },
    ViewportOffset {
        document: u64,
        position: [f64; 2],
        version: u64,
    },
    StorageChanged,
    SitePermissionResult {
        version: u64,
        document: u64,
        id: u64,
        outcome: crate::browser::permissions::Result,
    },
    MediaSample {
        version: u64,
        document: u64,
        sample: crate::browser::permissions::CaptureSample,
    },
    RtcVideoFrame {
        version: u64,
        document: u64,
        peer: u32,
        rgb: String,
        #[serde(skip)]
        permit: Option<RtcFramePermit>,
    },
    RtcEvent {
        version: u64,
        document: u64,
        json: String,
    },
    MediaEnded {
        version: u64,
        document: u64,
        track: u64,
        kind: crate::browser::permissions::Kind,
    },
    SitePermissions {
        version: u64,
        document: u64,
        decisions: Vec<(
            crate::browser::permissions::Kind,
            crate::browser::permissions::Decision,
        )>,
    },
    PrepareDiscard {
        version: u64,
    },
    Resume,
    ExitMedia,
    ClearData {
        request: u64,
        since: i64,
        origin: Option<String>,
        storage: bool,
        cache: bool,
    },
    ConfirmExtension {
        version: u64,
        approved: bool,
    },
    SelectFiles {
        id: NodeId,
        version: u64,
        files: Option<Vec<forms::SelectedFile>>,
        error: Option<String>,
    },
    Stop(u64),
    DismissEditor {
        id: NodeId,
        version: u64,
    },
    Keyboard {
        document: u64,
        field: Option<NodeId>,
        event: crate::js::KeyboardInput,
        scroll: f64,
    },
    FillCredential {
        id: NodeId,
        version: u64,
        origin: String,
        field: CredentialField,
        value: String,
        login: Option<String>,
    },
    ChooseOptions {
        select: NodeId,
        options: Vec<NodeId>,
        version: u64,
    },
    Choose {
        select: NodeId,
        option: NodeId,
        version: u64,
        #[serde(skip)]
        cancel: Arc<AtomicBool>,
    },
    Commit {
        id: NodeId,
        key: EnterKey,
        document: u64,
        version: u64,
        scroll: f64,
        #[serde(skip)]
        cancel: Arc<AtomicBool>,
    },
    Click {
        document: u64,
        x: f64,
        y: f64,
        input: PointerClick,
        version: u64,
        scroll: f64,
        #[serde(skip)]
        cancel: Arc<AtomicBool>,
    },
    Hover(Option<(f64, f64)>),
    BeginSelection {
        point: (f64, f64),
        version: u64,
    },
    SelectText {
        point: (f64, f64),
        unit: find::SelectionUnit,
        version: u64,
    },
    ExtendSelection {
        released: bool,
        point: (f64, f64),
        version: u64,
    },
    SelectAll(u64),
    CopySelection(u64),
    Inspect {
        version: u64,
        serial: u64,
        selector: String,
    },
    PrintPage(u64),
    PageSource {
        version: u64,
        save: bool,
    },
    ImageAction {
        node: NodeId,
        version: u64,
        save: bool,
    },
    ContextMenu {
        point: (f64, f64),
        widget_point: (i32, i32),
        version: u64,
    },
    AlignEditor {
        id: NodeId,
        alignment: TextAlignment,
    },

    ReleaseScrollbar,
    Scroll {
        document: u64,
        x: f64,
        y: f64,
        delta: [f64; 2],
        version: u64,
    },
    Find(String, find::Direction),
    HomeSites(u64, Vec<String>),
    DismissSettingsDialog(u64),
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum ConnectionSecurity {
    Unconfirmed,
    Encrypted,
    Unencrypted,
    Internal,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct View {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<crate::diagnostics::Record>,
    pub translated: bool,
    pub agent: Option<agent_page::Signal>,
    pub extension_permission: Option<crate::extensions::permissions::InstallRequest>,
    pub file_picker: Option<FilePicker>,
    pub document_id: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub site_permission_requests: Vec<crate::browser::permissions::Request>,
    // The receiving browser owns this view's version and document generation;
    // the payload cannot address another tab or carry a native peer handle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rtc_requests: Vec<String>,
    pub validation_message: Option<(Rect, String)>,
    pub version: u64,
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_icon: Option<Vec<u8>>,
    #[serde(default)]
    pub settings_changed: bool,
    #[serde(default)]
    pub settings_dialog_open: bool,
    pub status: String,
    pub back: bool,
    pub forward: bool,
    #[serde(skip)]
    pub frame: Option<Frame>,
    #[serde(skip)]
    pub retains_layout: bool,
    pub expanded_media: bool,
    pub layout_generation: u64,
    pub page_height: Option<f64>,
    pub page_width: f64,
    pub user_scroll: [bool; 2],
    pub jump_left: Option<f64>,
    pub viewport: Viewport,
    pub page_background: Option<crate::css::Color>,
    pub zoom: u16,
    pub jump: Option<f64>,
    pub scroll_delta: [f64; 2],
    pub scroll_regions: Option<Vec<(Rect, [bool; 2])>>,
    pub autoscroll: bool,
    pub data_cleared: Option<(u64, Option<String>)>,
    pub discard_ready: Option<bool>,
    pub connection_security: ConnectionSecurity,
    pub done: bool,
    pub loading: bool,
    pub focus_chrome: bool,
    pub editor: Option<Editor>,
    pub hovered_link: Option<String>,
    pub cursor: Option<String>,
    pub visit: bool,
    pub committed: bool,
    pub home: bool,
    pub show_home_sites: bool,
    pub find: Option<find::Update>,
    #[serde(skip)]
    pub download: Option<Download>,
    pub new_tab: Option<NewTab>,
    pub selection: Option<find::TextSelection>,
    pub clipboard: Option<String>,
    pub page_source: Option<String>,
    pub inspection: Option<(u64, String)>,
    pub clipboard_image: Option<Vec<u8>>,
    pub context_menu: Option<ContextMenu>,
    pub drag_target: Option<DragTarget>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct DragTarget {
    pub point: (f64, f64),
    pub uri: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct FilePicker {
    pub id: NodeId,
    pub multiple: bool,
    pub accept: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct NewTab {
    pub url: Url,
    pub source: Url,
    pub foreground: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ContextMenu {
    pub point: (i32, i32),
    pub link: Option<NewTab>,
    pub editable: bool,
    pub selection: bool,
    pub image: Option<ImageContext>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ImageContext {
    pub node: NodeId,
    pub address: Option<Url>,
    pub source: Url,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Editor {
    pub id: NodeId,
    pub rect: Rect,
    pub kind: EditorKind,
    pub alignment: TextAlignment,
    pub credential_field: Option<CredentialField>,
    pub credential_has_login: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum CredentialField {
    Login,
    Password,
    OtherText,
}

impl CredentialField {
    fn at(doc: &crate::html::Document, id: NodeId) -> Option<Self> {
        let node = doc.node(id);
        if forms::disabled(doc, id) || node.attribute("readonly").is_some() {
            return None;
        }
        let autocomplete = node
            .attribute("autocomplete")
            .unwrap_or("")
            .to_ascii_lowercase();
        if autocomplete
            .split_ascii_whitespace()
            .any(|part| matches!(part, "one-time-code") || part.starts_with("cc-"))
        {
            return None;
        }
        match forms::input(node)? {
            Input::Password => Some(Self::Password),
            Input::Text => {
                let kind = forms::input_type(node.attribute("type"));
                if !matches!(kind, "text" | "email" | "tel") {
                    return None;
                }
                let named_login = ["id", "name"]
                    .into_iter()
                    .filter_map(|key| node.attribute(key))
                    .any(|name| {
                        matches!(
                            name.to_ascii_lowercase().as_str(),
                            "username"
                                | "user_name"
                                | "userid"
                                | "user_id"
                                | "login"
                                | "loginid"
                                | "login_id"
                                | "email"
                        )
                    });
                if autocomplete
                    .split_ascii_whitespace()
                    .any(|part| matches!(part, "username" | "email"))
                    || kind == "email"
                    || named_login
                {
                    Some(Self::Login)
                } else {
                    Some(Self::OtherText)
                }
            }
            _ => None,
        }
    }

    pub fn accepts(self, requested: Self) -> bool {
        self == requested || self == Self::OtherText && requested == Self::Login
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) enum EditorKind {
    Entry {
        value: String,
        password: bool,
    },
    Textarea(String),
    Dropdown {
        options: Vec<(NodeId, String)>,
        active: Vec<NodeId>,
        multiple: bool,
    },
}

pub(super) struct Actions {
    sender: mpsc::Sender<Command>,
    pub(super) input: Arc<crate::js::input::PendingInput>,
}

impl Drop for Actions {
    fn drop(&mut self) {
        // Closing a tab also stops a busy script before its watchdog expires.
        self.input.navigation.fetch_add(1, Ordering::Relaxed);
    }
}

impl Actions {
    pub(super) fn new(sender: mpsc::Sender<Command>) -> Self {
        Self {
            sender,
            input: Arc::default(),
        }
    }

    pub(super) fn send(&self, command: Command) -> Result<(), mpsc::SendError<Command>> {
        let counter = command.input_counter(&self.input);
        if let Some(count) = counter {
            count.fetch_add(1, Ordering::Relaxed);
        }
        self.sender.send(command).inspect_err(|_| {
            if let Some(count) = counter {
                count.fetch_sub(1, Ordering::Relaxed);
            }
        })
    }
}

impl Command {
    fn needs_layout(&self) -> bool {
        matches!(
            self,
            Self::AgentPage { .. }
                | Self::Inspect { .. }
                | Self::Keyboard { .. }
                | Self::Click { .. }
                | Self::ViewportOffset { .. }
                | Self::Choose { .. }
                | Self::Commit { .. }
                | Self::Hover(Some(_))
                | Self::BeginSelection { .. }
                | Self::SelectText { .. }
                | Self::ExtendSelection { .. }
                | Self::SelectAll(_)
                | Self::ContextMenu { .. }
                | Self::ImageAction { .. }
                | Self::Scroll { .. }
                | Self::Find(..)
        )
    }

    fn input_counter<'a>(
        &self,
        input: &'a crate::js::input::PendingInput,
    ) -> Option<&'a std::sync::atomic::AtomicUsize> {
        match self {
            Self::Navigate {
                action: Action::Back | Action::Forward,
                ..
            } => Some(&input.interaction),
            Self::Navigate { .. } | Self::Stop(_) => Some(&input.navigation),
            Self::Click { .. }
            | Self::Scroll { .. }
            | Self::Keyboard { .. }
            | Self::ViewportOffset { .. }
            | Self::Choose { .. }
            | Self::Commit { .. }
            | Self::ContextMenu { .. }
            | Self::BeginSelection { .. }
            | Self::ExtendSelection { .. }
            | Self::ReleaseScrollbar
            | Self::SelectText { .. } => Some(&input.interaction),
            _ => None,
        }
    }
}

pub(super) fn start(
    mut network: Network,
    zoom: u16,
) -> Result<(Arc<Actions>, mpsc::Receiver<View>), std::io::Error> {
    let (actions, commands) = mpsc::channel();
    let actions = Arc::new(Actions::new(actions));
    let input = actions.input.clone();
    let wake = Arc::downgrade(&actions);
    network.set_storage_wake(Arc::new(move || {
        if let Some(actions) = wake.upgrade() {
            let _ = actions.send(Command::StorageChanged);
        }
    }));
    let (snapshots, view) = mpsc::channel();
    std::thread::Builder::new()
        .name("hayate-tab".to_owned())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            crate::js::input::install(input.clone());
            let mut session = Session::new(snapshots, network, zoom);
            let dispatch = |session: &mut Session, command: Command| {
                if let Some(count) = command.input_counter(&input) {
                    count.fetch_sub(1, Ordering::Relaxed);
                }
                session.handle(command);
                crate::js::input::end_job();
            };
            loop {
                let command = if let Some(delay) = session.next_script_poll() {
                    commands.recv_timeout(delay)
                } else {
                    commands
                        .recv()
                        .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                };
                match command {
                    Ok(command) => {
                        let mut pending = command;
                        // Finish a short burst of queued input before background page work.
                        for _ in 1..8 {
                            let Ok(command) = commands.try_recv() else {
                                break;
                            };
                            if matches!(
                                (&pending, &command),
                                (Command::Hover(_), Command::Hover(_))
                            ) && session.scrollbar_drag.is_none()
                            {
                                pending = command;
                                continue;
                            }
                            // Coalesce only adjacent resizes, never across a click or navigation.
                            if matches!(
                                (&pending, &command),
                                (Command::Resize { .. }, Command::Resize { .. })
                            ) {
                                pending = command;
                                continue;
                            }
                            // Absolute offsets supersede one another. Keep relative
                            // wheel deltas and all other commands in their original order.
                            if !matches!((&pending, &command),
                                (Command::ViewportOffset { version: a, document: x, .. },
                                 Command::ViewportOffset { version: b, document: y, .. })
                                if a == b && x == y)
                            {
                                dispatch(&mut session, pending);
                            } else {
                                input.interaction.fetch_sub(1, Ordering::Relaxed);
                            }
                            pending = command;
                        }
                        dispatch(&mut session, pending);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
                session.poll_scripts();
                crate::js::input::end_job();
                session.trim_idle_layout();
                session.trim_idle_memory();
                if crate::diagnostics::has_pending() {
                    session.emit(None, None, false);
                }
            }
            if crate::diagnostics::has_pending() {
                session.emit(None, None, false);
            }
        })?;
    Ok((actions, view))
}

// Only paint-only CSS animations follow this clock. JS timers and media
// maintain their own deadlines. A hidden tab has no presentation deadline.

impl Session {
    const HIDDEN_LAYOUT_IDLE: Duration = Duration::from_secs(4);

    /// When visible animated content next needs a repaint without a layout.
    fn motion_deadline(&self) -> Option<Instant> {
        if !self.has_motion {
            return None;
        }
        let (painted, period) = self.last_image_frame.zip(self.refresh_period)?;
        let layout = self.layout.as_ref()?;
        let viewport = Rect {
            x: self.viewport_left,
            y: self.viewport_offset,
            width: self.viewport.width,
            height: self.viewport.height,
        };
        let mut visible = self.visible_motion.borrow_mut();
        if visible.as_ref().is_none_or(|(area, _)| *area != viewport) {
            *visible = Some((viewport, layout.visible_motion(viewport)));
        }
        visible.as_ref()?.1.next_frame(painted, period)
    }

    /// Call after changing the fragments of the current layout.
    fn motion_changed(&mut self) {
        self.has_motion = self
            .layout
            .as_ref()
            .is_some_and(|layout| layout.has_motion());
        *self.visible_motion.get_mut() = None;
    }

    fn next_script_poll(&self) -> Option<Duration> {
        if self.frozen {
            return None;
        }
        let page = self.page.as_ref()?;
        [
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            page.file_video_delay(),
            self.trim_at
                .map(|at| at.saturating_duration_since(Instant::now())),
            self.layout_trim_at
                .map(|at| at.saturating_duration_since(Instant::now())),
            page.has_history_changes().then_some(Duration::ZERO),
            self.initial_script_navigation.then_some(Duration::ZERO),
            page.has_pending_fetch()
                .then_some(Duration::from_millis(20)),
            page.has_pending_images()
                .then_some(Duration::from_millis(16)),
            page.site_permission_delay(),
            page.rtc_data_bridge_active()
                .then_some(Duration::from_millis(35)),
            page.has_site_permission_requests()
                .then_some(Duration::ZERO),
            page.next_timer_delay(),
            page.next_embedded_task_delay(),
            self.motion_deadline()
                .map(|next| next.saturating_duration_since(Instant::now())),
            page.animation_frame_delay().map(|delay| {
                self.next_layout.map_or(delay, |next| {
                    delay.max(next.saturating_duration_since(Instant::now()))
                })
            }),
            self.script_redraw
                .is_none()
                .then(|| page.intersection_sample_delay())
                .flatten(),
            self.script_redraw
                .map(|deadline| deadline.saturating_duration_since(Instant::now())),
            self.preload.delay(),
            self.hover_redraw
                .map(|deadline| deadline.saturating_duration_since(Instant::now())),
            self.resize_assets_due
                .map(|deadline| deadline.saturating_duration_since(Instant::now())),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn trim_idle_layout(&mut self) {
        if self.layout_trim_at.is_none_or(|at| at > Instant::now()) {
            return;
        }
        self.layout_trim_at = None;
        if self.loading || self.user_editing() || self.scrollbar_drag.is_some() {
            self.layout_trim_at = Some(Instant::now() + Self::HIDDEN_LAYOUT_IDLE);
            return;
        }
        if self.refresh_period.is_none() && self.layout.take().is_some() {
            self.measurer = None;
            self.last_image_frame = None;
            self.network.trim_idle_http_memory();
            self.trim_at = Some(Instant::now());
            // The snapshot reader also holds this layout for rasterization.
            self.emit(None, None, false);
        }
    }

    fn ensure_layout(&mut self) {
        if self.layout.is_none() && self.page.is_some() && !self.loading && !self.frozen {
            self.render(None, false);
        }
    }

    fn trim_idle_memory(&mut self) {
        if self.trim_at.is_none_or(|at| at > Instant::now()) {
            return;
        }
        self.trim_at = None;
        let Some(page) = &mut self.page else { return };
        if self.loading
            || self.frozen
            || crate::js::input::pending()
            || page.has_pending_images()
            || page.has_pending_fetch()
        {
            self.trim_at = Some(Instant::now() + Duration::from_secs(2));
            return;
        }
        // Measurement caches are rebuilt on demand. The current layout
        // and live document remain available while the tab is idle.
        self.measurer = None;
        page.scripts().trim_idle_memory();
        #[cfg(target_os = "linux")]
        if self.refresh_period.is_none() {
            crate::raster::release_thread_font_map();
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        // SAFETY: glibc's thread-safe trim only releases unused allocator pages.
        unsafe {
            libc::malloc_trim(0);
        }
    }

    fn poll_scripts(&mut self) {
        let cancel = self.background_cancel.clone();
        if self.frozen || cancel.load(Ordering::Relaxed) || crate::js::input::cancelled() {
            return;
        }
        self.preload
            .poll(&self.network, self.page.as_ref().map(Page::url));
        const MIN_FRAME_GAP: Duration = Duration::from_millis(17);
        // Give queued input priority, but reserve a page turn during sustained
        // input. Budgets are checked at task boundaries, never inside a job.
        let started = Instant::now();
        let input_waiting = crate::js::input::pending();
        if input_waiting && started.duration_since(self.last_page_turn) < MIN_FRAME_GAP {
            return;
        }
        self.last_page_turn = started;
        let motion_due = self.motion_deadline().is_some_and(|time| time <= started);
        let Some(page) = &mut self.page else { return };
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        let file_video_frame = page.poll_file_video(&self.network);
        let animation_due = page.animation_frame_delay() == Some(Duration::ZERO)
            && self.next_layout.is_none_or(|next| next <= started);
        let (images_changed, images_finished, painted) = page.poll_images();
        let mut changed = page.scripts().poll_fetch();
        if !crate::js::input::pending() {
            changed |= page.poll_embedded_tasks(&cancel);
        }
        if page.intersection_sample_delay() == Some(Duration::ZERO) {
            changed = true;
        }
        changed |= page.scripts().poll_timer_batch(started, input_waiting);
        if changed {
            self.script_redraw
                .get_or_insert(self.next_layout.unwrap_or(started));
        }
        self.poll_history();
        let now = Instant::now();
        let resize_assets_due = self
            .resize_assets_due
            .is_some_and(|deadline| deadline <= now);
        if resize_assets_due {
            self.resize_assets_due = None;
        }
        if resize_assets_due || self.script_redraw.is_some_and(|deadline| deadline <= now) {
            self.script_redraw = None;
            if let Some(page) = &mut self.page {
                self.network.refresh_assets(page, &cancel);
                // Image jobs also run while scripts and styles are loading.
                let (_, finished, _) = page.poll_images();
                self.render(None, images_finished || finished);
            }
        } else if images_changed
            || images_finished
            || animation_due
            || self.hover_redraw.is_some_and(|deadline| deadline <= now)
        {
            self.render(None, images_finished);
        } else if painted {
            if let (Some(page), Some(layout)) = (&self.page, &mut self.layout)
                && page.repaint_bitmaps(layout)
            {
                let frame = Frame::new(Arc::clone(layout));
                self.motion_changed();
                self.emit(Some(frame), None, false);
            } else {
                self.render(None, false);
            }
        } else if motion_due && let Some(layout) = &self.layout {
            self.emit(Some(Frame::new(Arc::clone(layout))), None, false);
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if self.refresh_period.is_some()
            && let Some(node) = file_video_frame
        {
            let doc = self.page.as_ref().unwrap().document();
            if forms::is_html(doc.node(node), "audio")
                && doc.node(node).attribute("controls").is_none()
            {
                // Background audio needs no paint.
            } else if let Some(layout) = &mut self.layout
                && Arc::make_mut(layout).replace_video_frame(node, doc)
            {
                let frame = Frame::new(Arc::clone(layout));
                self.emit(Some(frame), None, false);
            } else {
                self.render(None, false);
            }
        }
        self.poll_navigation(self.viewport_offset, &cancel);
        if let Some(page) = &mut self.page {
            page.scripts().poll_site_permissions();
            if page.has_site_permission_requests() {
                self.emit(None, None, false);
            }
        }
        if self
            .page
            .as_mut()
            .is_some_and(|p| p.scripts().has_rtc_request())
        {
            self.emit(None, None, false);
        }
        self.poll_extension_install();
    }

    /// A store page's `chrome.webstore.install()` request.
    fn poll_extension_install(&mut self) -> bool {
        let request = self
            .page
            .as_mut()
            .and_then(|page| page.scripts().take_extension_install());
        let Some(address) = request else {
            return false;
        };
        let document = Some(self.document);
        let listing = url::Url::parse(&address)
            .ok()
            .and_then(|url| crate::browser::store::Listing::parse(&url));
        match (listing, self.network.extension_profile()) {
            (Some(listing), Some(profile)) if self.pending_install.is_none() => {
                self.start_extension_install(
                    listing,
                    profile.to_path_buf(),
                    document,
                    &AtomicBool::new(false),
                );
                return true;
            }
            (None, _) => {
                self.status = crate::ui!(
                    "この拡張機能ストアを認識できませんでした。",
                    "Unrecognized extension store."
                )
                .into()
            }
            (_, None) => {
                self.status = crate::ui!(
                    "拡張機能のインストール先がありません。",
                    "No extension installation directory."
                )
                .into()
            }
            _ => {
                self.status = crate::ui!(
                    "別の拡張機能のインストールを確認中です。",
                    "Another extension is awaiting approval."
                )
                .into()
            }
        }
        self.complete_extension_request(document, Err(self.status.clone()));
        self.emit(None, None, false);
        true
    }

    fn complete_extension_request(&mut self, document: Option<u64>, result: Result<(), String>) {
        if document == Some(self.document)
            && let Some(page) = &mut self.page
            && let Err(error) = page
                .scripts()
                .complete_extension_install(result.as_ref().map(|_| ()).map_err(String::as_str))
        {
            self.status.push_str(&format!(" {error}"));
        }
    }

    fn poll_navigation(&mut self, scroll: f64, cancel: &AtomicBool) -> bool {
        let action = if std::mem::take(&mut self.initial_script_navigation) {
            HistoryAction::Replace
        } else {
            HistoryAction::Push(None)
        };
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        if let Some(url) = page.scripts().take_window_open() {
            self.new_tab = Some(NewTab {
                url,
                source: page.url().clone(),
                foreground: true,
            });
            self.emit(None, None, true);
            return false;
        }
        if page.scripts().take_print_request() {
            self.print_pdf();
            return false;
        }
        let navigation = page.scripts().take_navigation();
        match page.take_scripted_form_submission(&self.network.preferences()) {
            Ok(Some(submission)) => {
                self.load_target(
                    submission.url().clone(),
                    Navigation::Form(submission),
                    action,
                    scroll,
                    cancel,
                );
                return true;
            }
            Ok(None) => {}
            Err(error) => {
                self.status = error.to_string();
                self.emit(None, None, true);
                return false;
            }
        }
        let Some(next) = navigation.and_then(|target| page.url().join(&target).ok()) else {
            return false;
        };
        if page.url() == &next {
            return false;
        }
        self.load_target(next, Navigation::Direct, action, scroll, cancel);
        true
    }

    fn commit_history_changes(&mut self) -> Vec<i32> {
        let Some(page) = &mut self.page else {
            return Vec::new();
        };
        let changes = page.scripts().take_history_changes();
        let mut traversals = Vec::new();
        let mut url_changed = false;
        for change in changes {
            let (url, state, push) = match change {
                history::Change::Push { url, state } => (url, state, true),
                history::Change::Replace { url, state } => (url, state, false),
                history::Change::Traverse(delta) => {
                    traversals.push(delta);
                    continue;
                }
            };
            let entry = &self.history[self.current];
            let updated = Entry {
                url: url.clone(),
                state,
                ..entry.clone()
            };
            if push {
                self.push_entry(updated);
            } else {
                self.history[self.current] = updated;
            }
            self.page.as_mut().unwrap().set_history_url(url);
            url_changed = true;
        }
        if url_changed {
            self.address = self.history[self.current].url.to_string();
        }
        traversals
    }

    fn poll_history(&mut self) {
        let had_changes = self.page.as_ref().is_some_and(Page::has_history_changes);
        let traversals = self.commit_history_changes();
        if had_changes {
            self.emit(None, None, true);
        }
        for delta in traversals {
            let scroll = self.history[self.current].scroll;
            let cancel = self.background_cancel.clone();
            if delta == 0 {
                self.navigate(Action::Reload, scroll, &cancel);
            } else if let Some(index) = self.current.checked_add_signed(delta as isize)
                && index < self.history.len()
            {
                self.load_target(
                    self.history[index].url.clone(),
                    Navigation::Direct,
                    HistoryAction::Select(index),
                    scroll,
                    &cancel,
                );
            }
        }
    }

    fn handle(&mut self, command: Command) {
        let session = self;
        // WorkerTab cancels the last action even after its first paint. Share
        // that signal with subsequent script redirects and subframe loads.
        match &command {
            Command::Navigate { cancel, .. }
            | Command::Click { cancel, .. }
            | Command::Choose { cancel, .. }
            | Command::Commit { cancel, .. } => session.background_cancel = cancel.clone(),
            Command::Stop(_) => session.background_cancel = Arc::default(),
            _ => {}
        }
        if command.needs_layout() {
            session.ensure_layout();
        }
        match command {
            Command::AgentPage { request, cancel } => {
                let id = request.id;
                let outcome = session.agent_page(request, &cancel);
                session.agent_signal = Some(agent_page::Signal {
                    request: id,
                    outcome,
                });
                session.emit(None, None, false);
            }
            Command::StorageChanged => {
                if let Some(page) = &mut session.page
                    && page.scripts().poll_storage()
                {
                    session
                        .network
                        .refresh_assets(page, &session.background_cancel);
                    session.render(None, false);
                }
            }
            Command::SitePermissionResult {
                version,
                document,
                id,
                outcome,
            } => {
                if version == session.version
                    && document == session.document
                    && let Some(page) = &mut session.page
                {
                    page.scripts().resolve_site_permission(id, outcome);
                    session
                        .network
                        .refresh_assets(page, &session.background_cancel);
                    session.render(None, false);
                }
            }
            Command::MediaSample {
                version,
                document,
                sample,
            } => {
                if version == session.version
                    && document == session.document
                    && let Some(page) = &mut session.page
                    && page.scripts().receive_capture_sample(sample)
                {
                    session.render(None, false);
                }
            }
            Command::RtcVideoFrame {
                version: _,
                document,
                peer,
                rgb,
                permit: _permit,
            } => {
                if document == session.document
                    && let Some(p) = &mut session.page
                    && p.scripts().receive_rtc_video_frame(peer, rgb)
                {
                    session.render(None, false);
                }
            }
            Command::RtcEvent {
                version: _,
                document,
                json,
            } => {
                if document == session.document
                    && json.len() <= 128 * 1024
                    && let Some(page) = &mut session.page
                    && page.scripts().dispatch_rtc_event(&json).is_ok()
                {
                    // JS promises or event handlers can schedule follow-up work.
                    session.render(None, false);
                }
            }
            Command::MediaEnded {
                version,
                document,
                track,
                kind,
            } => {
                if version == session.version
                    && document == session.document
                    && let Some(page) = &mut session.page
                {
                    page.scripts().stop_capture_track(track, kind);
                    session.render(None, false);
                }
            }
            Command::SitePermissions {
                version,
                document,
                decisions,
            } => {
                if version == session.version
                    && document == session.document
                    && let Some(page) = &mut session.page
                {
                    page.scripts().set_site_permissions(decisions);
                }
            }
            Command::Navigate {
                action,
                version,
                scroll,
                cancel,
            } => {
                session.version = version;
                if cancel.load(Ordering::Relaxed) {
                    session.cancelled_traversal = session.traversal_target(&action);
                    session.emit(None, None, true);
                } else {
                    session.navigate(action, scroll, &cancel);
                }
            }
            Command::Stop(version) => {
                session.cancelled_traversal = None;
                session.version = version;
                if let Some(page) = &mut session.page {
                    page.cancel_images();
                }
                session.restore_displayed_address();
                session.status =
                    crate::ui!("読み込みを停止しました。", "Loading stopped.").to_string();
                if session.page.is_some() {
                    session.render(None, true);
                } else {
                    session.emit(None, None, true);
                }
            }
            Command::ConfirmExtension { version, approved } => {
                if version == session.version {
                    session.confirm_extension(approved);
                }
            }
            Command::SelectFiles {
                id,
                version,
                files,
                error,
            } => {
                if version == session.version && session.pending_file_picker == Some(id) {
                    session.pending_file_picker = None;
                    if let Some(error) = error {
                        session.status = error;
                        session.emit(None, None, true);
                    } else if let Some(files) = files {
                        if let Some(page) = &mut session.page {
                            match page.scripts().select_files(id, files) {
                                Ok(()) => session.status.clear(),
                                Err(error) => session.status = error.to_string(),
                            }
                        }
                        session.render(None, true);
                    }
                }
            }
            Command::Keyboard {
                document,
                field,
                event,
                scroll,
            } => session.keyboard(document, field, event, scroll),
            Command::FillCredential {
                id,
                version,
                origin,
                field,
                value,
                login,
            } => {
                session.fill_credential(id, version, &origin, field, value, login);
            }
            Command::DismissEditor { id, version } => {
                if version == session.version && session.editing.is_some_and(|(open, _)| open == id)
                {
                    session.finish_edit();
                    session.emit(None, None, false);
                }
            }
            Command::ChooseOptions {
                select,
                options,
                version,
            } => {
                if version == session.version && session.editing.is_some_and(|(id, _)| id == select)
                {
                    if let Some(page) = &mut session.page {
                        if let Err(error) = page.scripts().choose_options(select, options) {
                            session.status = error.to_string();
                        }
                    }
                    session.render(None, false);
                }
            }
            Command::Choose {
                select,
                option,
                version,
                cancel,
            } => {
                session.version = version;
                session.choose(select, option, &cancel);
            }
            Command::Commit {
                id,
                key,
                document,
                version,
                scroll,
                cancel,
            } => {
                session.version = version;
                if document == session.document && !cancel.load(Ordering::Relaxed) {
                    session.commit(id, key, scroll, &cancel);
                } else {
                    session.render(None, true);
                }
            }
            Command::DisplayRequirements(status) => {
                let _ = crate::browser::permissions::DISPLAY_REQUIREMENTS.set(status);
            }
            Command::SettingsChanged => {
                let settings = session.network.preferences();
                let mut redraw = session
                    .network
                    .sync_preferences(session.page.as_mut(), &settings);
                if session.expanded_media.is_some() {
                    let modules = settings.modules;
                    if !modules.fullscreen || !modules.video {
                        session.expanded_media = None;
                        redraw = true;
                    }
                }
                if redraw && session.layout.is_some() {
                    session.render(None, false);
                }
            }
            Command::Diagnostics(enabled) => crate::diagnostics::set_module_enabled(enabled),
            Command::Preload(enabled) => {
                session.preload_enabled = enabled;
                session.preload = Default::default();
            }
            Command::RefreshPeriod(micros) => {
                if micros == 0 {
                    session.preload = Default::default();
                    if let Some(page) = session.page.as_mut().filter(|page| page.is_flight()) {
                        let _ = page
                            .scripts()
                            .evaluate("window.dispatchEvent(new Event('blur'))");
                        session.script_redraw = Some(Instant::now());
                    }
                }
                session.refresh_period =
                    (micros != 0).then(|| Duration::from_micros(micros.clamp(1_000, 100_000)));
                if session.refresh_period.is_some() {
                    session.layout_trim_at = None;
                    session.ensure_layout();
                } else if session.layout.is_some() {
                    session.layout_trim_at = Some(Instant::now() + Self::HIDDEN_LAYOUT_IDLE);
                }
            }
            Command::Resize {
                viewport,
                zoom,
                scroll,
            } => {
                // GTK already anchored the preview. Replaying this offset in
                // the reply would undo scrolling performed during layout.
                if session.zoom != zoom {
                    session.viewport_offset = scroll;
                }
                session.viewport = viewport;
                session.zoom = zoom;
                session.hovered_link = None;
                session.cursor = None;
                if let Some(page) = &mut session.page {
                    page.set_viewport(viewport);
                    // Reflow immediately. Fetch viewport-dependent assets once
                    // the size settles so slow requests cannot stall the drag.
                    session.resize_assets_due = Some(Instant::now() + Duration::from_millis(160));
                }
                session.render(None, false);
            }
            Command::ExitMedia => {
                if let Some((_, _, scroll)) = session.expanded_media.take() {
                    session.render(Some(Jump::Offset(scroll)), false);
                }
            }
            Command::Resume => {
                session.frozen = false;
                session.ensure_layout();
            }
            Command::PrepareDiscard { version } => {
                let safe = version == session.version && session.can_discard();
                session.frozen = safe;
                session.discard_ready = Some(safe);
                session.emit(None, None, false);
            }
            Command::ClearData {
                request,
                since,
                origin,
                storage,
                cache,
            } => {
                let error = if storage {
                    match &origin {
                        Some(origin) => session.network.clear_site_storage(origin),
                        None => session.network.clear_web_storage(since),
                    }
                    .err()
                    .map(|_| {
                        crate::ui!(
                            "Web Storage を消去できません。",
                            "Could not clear Web Storage."
                        )
                        .to_owned()
                    })
                } else {
                    None
                };
                if cache {
                    match &origin {
                        Some(origin) => session.network.clear_site_cache(origin),
                        None => session.network.clear_http_cache(),
                    }
                }
                session.data_cleared = Some((request, error));
                session.emit(None, None, false);
            }
            Command::ViewportOffset {
                position,
                version,
                document,
            } => {
                if version == session.version
                    && document == session.document
                    && position.iter().all(|value| value.is_finite())
                    && let (Some(page), Some(layout)) = (&mut session.page, &mut session.layout)
                {
                    let position = layout.clamp_scroll(session.viewport, position);
                    if [session.viewport_left, session.viewport_offset] == position {
                        return;
                    }
                    [session.viewport_left, session.viewport_offset] = position;
                    page.scripts().set_viewport_position(position);
                    let moved = layout.has_viewport_positions()
                        && Arc::make_mut(layout).position_viewport(session.viewport, position);
                    page.prioritize_visible_frames(layout, session.viewport, position[1]);
                    page.prioritize_images(
                        &session.network,
                        moved.then_some(layout),
                        session.viewport,
                        position[1],
                    );
                    if page.observes_intersections() {
                        page.scripts()
                            .sample_intersections(layout, session.viewport, position[1]);
                    }
                    if moved {
                        session.layout_generation += 1;
                        let frame = Frame::new(Arc::clone(layout));
                        session.emit(Some(frame), None, false);
                    }
                }
            }
            Command::Click {
                document,
                x,
                y,
                input,
                version,
                scroll,
                cancel,
            } => {
                session.version = version;
                crate::console_log::event(
                    "click",
                    format_args!(
                        "version={version} document={document} active={} cancelled={}",
                        session.document,
                        cancel.load(Ordering::Relaxed)
                    ),
                );
                if document != session.document {
                    // A commit raced the click. Re-send the current document for the
                    // new command version without activating anything at stale coordinates.
                    session.committed = true;
                    session.render(Some(Jump::Offset(session.viewport_offset)), true);
                } else if cancel.load(Ordering::Relaxed)
                    || session.scrollbar_drag.take().is_some() && !input.middle
                {
                    session.emit(None, None, true);
                } else {
                    session.click(x, y, input, scroll, &cancel);
                }
            }
            Command::Hover(point) => session.hover(point),
            Command::BeginSelection { point, version } if version == session.version => {
                session.begin_selection(point);
            }
            Command::SelectText {
                point,
                unit,
                version,
            } if version == session.version => {
                session.select_text(point, unit);
            }
            Command::ExtendSelection {
                point,
                version,
                released,
            } if version == session.version => {
                session.extend_selection(point, released);
            }
            Command::Inspect {
                version,
                serial,
                selector,
            } => {
                if version == session.version {
                    let text = match &session.page {
                        Some(page) => super::console::elements::inspect(
                            page.document(),
                            session.layout.as_deref(),
                            &selector,
                        ),
                        None => crate::ui!("ページがありません。", "No page available.").into(),
                    };
                    session.inspection = Some((serial, text));
                    session.emit(None, None, false);
                }
            }
            Command::PrintPage(version) => {
                if version == session.version {
                    session.print_pdf();
                }
            }
            Command::PageSource { version, save } => {
                if version == session.version {
                    if save {
                        session.download = session.page.as_ref().and_then(Page::save_html_source);
                    } else {
                        session.page_source =
                            session.page.as_ref().and_then(Page::html_source_preview);
                    }
                    if session.download.is_none() && session.page_source.is_none() {
                        session.status = crate::ui!(
                            "このページの HTML ソースを取得できません。",
                            "Could not get HTML source for this page."
                        )
                        .into();
                    }
                    session.emit(None, None, false);
                }
            }
            Command::SelectAll(version) if version == session.version => {
                if let Some(layout) = &session.layout {
                    session.update_selection(find::TextSelection::all(layout));
                    session.emit(None, None, false);
                }
            }
            Command::CopySelection(version) if version == session.version => {
                if !session.selected_text.is_empty() {
                    session.clipboard = Some(session.selected_text.clone());
                    session.emit(None, None, false);
                } else if let Some(node) = session.selected_image {
                    session.use_image(node, false);
                }
            }
            Command::ImageAction {
                node,
                version,
                save,
            } if version == session.version => {
                session.use_image(node, save);
            }
            Command::ContextMenu {
                point,
                widget_point,
                version,
            } if version == session.version => {
                session.context_menu(point, widget_point);
            }
            Command::AlignEditor { id, alignment }
                if session.editing.is_some_and(|(open, _)| open == id) =>
            {
                if let Some(page) = &mut session.page {
                    page.scripts().align_control(id, alignment);
                    session.render(None, false);
                }
            }
            Command::BeginSelection { .. }
            | Command::SelectText { .. }
            | Command::ExtendSelection { .. }
            | Command::SelectAll(_)
            | Command::CopySelection(_)
            | Command::ContextMenu { .. }
            | Command::AlignEditor { .. }
            | Command::ImageAction { .. } => {}

            Command::ReleaseScrollbar => session.scrollbar_drag = None,
            Command::Scroll {
                document,
                x,
                y,
                delta,
                version,
            } => {
                if version == session.version && document == session.document {
                    session.scroll(x, y, delta);
                }
            }
            Command::Find(query, direction) => session.find_text(query, direction),
            Command::HomeSites(document, sites) => {
                if document == session.document
                    && session
                        .page
                        .as_mut()
                        .is_some_and(|page| page.update_home_sites(&sites))
                {
                    session.render(None, true);
                }
            }
            Command::DismissSettingsDialog(version) => {
                if version == session.version
                    && let Some(page) = session
                        .page
                        .as_mut()
                        .filter(|page| page.settings_discards_dialog_open())
                {
                    let _ = page
                        .scripts()
                        .evaluate("document.getElementById('settings-discard').close()");
                    session.render(None, true);
                }
            }
        }
    }
}

#[derive(Clone)]
struct Entry {
    local: Option<Arc<str>>,
    url: Url,
    scroll: f64,
    left: f64,
    posted: bool,
    document: u64,
    state: history::HistoryState,
}

enum HistoryAction {
    Push(Option<f64>),
    Select(usize),
    Replace,
}

enum Navigation {
    Direct,
    Local(Arc<str>),
    Link(Url, Option<String>),
    Form(Submission),
}

#[derive(Clone, Copy)]
enum SelectionStart {
    Pointer,
    Point((f64, f64)),
    Position(find::TextPosition),
}

struct Session {
    network: Network,
    sender: mpsc::Sender<View>,
    page: Option<Page>,
    layout: Option<Arc<LayoutPage>>,
    layout_generation: u64,
    translation: super::translation::Translation,
    agent_snapshot: Option<(u64, agent_page::Snapshot)>,
    agent_signal: Option<agent_page::Signal>,
    scroll_regions: HashMap<NodeId, [f64; 2]>,
    frame_regions: Option<(u64, Vec<(Rect, [bool; 2])>)>,
    autoscroll: bool,
    scrollbar_drag: Option<ScrollbarDrag>,
    range_moved: bool,
    scroll_delta: [f64; 2],
    viewport_offset: f64,
    viewport_left: f64,
    jump_left: Option<f64>,
    viewport: Viewport,
    zoom: u16,
    history: Vec<Entry>,
    current: usize,
    cancelled_traversal: Option<usize>,
    document: u64,
    version: u64,
    address: String,
    status: String,
    loading: bool,
    background_cancel: Arc<AtomicBool>,
    pending_jump: Option<Jump>,
    expanded_media: Option<(u64, NodeId, f64)>,
    editing: Option<(NodeId, bool)>,
    /// The page focus that `sync_editing` last saw.
    seen_focus: Option<NodeId>,
    /// The document whose `autofocus` attribute has been handled.
    autofocus_document: Option<u64>,
    /// The field that a script, not the user, opened for typing.
    script_focus: Option<NodeId>,
    script_redraw: Option<Instant>,
    last_page_turn: Instant,
    trim_at: Option<Instant>,
    layout_trim_at: Option<Instant>,
    resize_assets_due: Option<Instant>,
    preload: preload::Preload,
    preload_enabled: bool,
    hover_redraw: Option<Instant>,
    initial_script_navigation: bool,
    next_layout: Option<Instant>,
    has_motion: bool,
    visible_motion: std::cell::RefCell<Option<(Rect, crate::layout::Motion<'static>)>>,
    refresh_period: Option<Duration>,
    last_image_frame: Option<Instant>,
    hovered_link: Option<String>,
    cursor: Option<String>,
    selection_start: Option<SelectionStart>,
    selection_update: Option<find::TextSelection>,
    selected_text: String,
    clipboard: Option<String>,
    page_source: Option<String>,
    inspection: Option<(u64, String)>,
    clipboard_image: Option<Vec<u8>>,
    selected_image: Option<NodeId>,
    selection_rects: Vec<Rect>,
    context_menu: Option<ContextMenu>,
    drag_target: Option<DragTarget>,
    visit: bool,
    committed: bool,
    find: find::Result,
    find_clip: Rect,
    find_update: Option<find::Update>,
    focus_chrome: bool,
    download: Option<Download>,
    new_tab: Option<NewTab>,
    pending_install: Option<(
        std::path::PathBuf,
        crate::extensions::registry::PreparedInstall,
        Option<u64>,
    )>,
    extension_permission: Option<crate::extensions::permissions::InstallRequest>,
    file_picker: Option<FilePicker>,
    pending_file_picker: Option<NodeId>,
    data_cleared: Option<(u64, Option<String>)>,
    measurer: Option<RasterMeasurer>,
    frozen: bool,
    discard_ready: Option<bool>,
}

#[derive(Clone, Copy)]
struct ScrollbarDrag {
    node: NodeId,
    start_x: f64,
    start_offset: f64,
    scale: f64,
}

enum Jump {
    Anchor(NodeId, f64, f64),
    Focus(NodeId, f64),
    Top,
    Fragment(String),
    Offset(f64),
}

impl Session {
    fn can_discard(&mut self) -> bool {
        !self.loading
            && !self.user_editing()
            && !crate::audio::active()
            && self.pending_install.is_none()
            && self.pending_file_picker.is_none()
            && self.page.as_mut().is_some_and(|page| {
                !page.was_posted()
                    && !page.settings_changed()
                    && !page.has_pending_images()
                    && !page.forms().has_unsaved_changes()
                    && !page
                        .document()
                        .walk(crate::html::Document::ROOT)
                        .any(|(_, node)| {
                            node.attribute("contenteditable").is_some()
                                || matches!(node.name(), Some("iframe" | "audio" | "video"))
                        })
                    && page.scripts().safe_to_discard()
            })
    }

    fn new(sender: mpsc::Sender<View>, network: Network, zoom: u16) -> Self {
        let scale = crate::desktop::dpi::page(zoom);
        Self {
            network,
            sender,
            page: None,
            layout: None,
            layout_generation: 0,
            translation: Default::default(),
            agent_snapshot: None,
            agent_signal: None,
            scroll_regions: HashMap::default(),
            frame_regions: None,
            autoscroll: false,
            scrollbar_drag: None,
            range_moved: false,
            scroll_delta: [0.; 2],
            viewport_offset: 0.0,
            viewport_left: 0.0,
            jump_left: None,
            viewport: Viewport {
                width: 1000.0 / scale,
                height: 700.0 / scale,
            },
            zoom,
            history: Vec::new(),
            current: 0,
            cancelled_traversal: None,
            document: 0,
            version: 0,
            address: String::new(),
            status: String::new(),
            loading: false,
            background_cancel: Arc::default(),
            pending_jump: None,
            expanded_media: None,
            editing: None,
            seen_focus: None,
            autofocus_document: None,
            script_focus: None,
            script_redraw: None,
            last_page_turn: Instant::now(),
            trim_at: None,
            layout_trim_at: None,
            resize_assets_due: None,
            preload: Default::default(),
            preload_enabled: false,
            hover_redraw: None,
            initial_script_navigation: false,
            next_layout: None,
            has_motion: false,
            visible_motion: Default::default(),
            refresh_period: None,
            last_image_frame: None,
            hovered_link: None,
            cursor: None,
            selection_start: None,
            selection_update: None,
            selected_text: String::new(),
            clipboard: None,
            page_source: None,
            inspection: None,
            clipboard_image: None,
            selected_image: None,
            selection_rects: Vec::new(),
            context_menu: None,
            drag_target: None,
            visit: false,
            committed: false,
            find: find::Result::default(),
            find_clip: Rect::default(),
            find_update: None,
            focus_chrome: false,
            download: None,
            new_tab: None,
            pending_install: None,
            extension_permission: None,
            file_picker: None,
            pending_file_picker: None,
            data_cleared: None,
            measurer: None,
            frozen: false,
            discard_ready: None,
        }
    }

    fn push_entry(&mut self, entry: Entry) {
        self.history.truncate(self.current + 1);
        self.history.push(entry);
        if self.history.len() > history::CAPACITY {
            self.history.remove(0);
        }
        self.current = self.history.len() - 1;
    }

    fn confirm_extension(&mut self, approved: bool) {
        use crate::extensions::registry::{InstallOutcome, Registry};
        let Some((profile, prepared, document)) = self.pending_install.take() else {
            return;
        };
        let modules = self.network.preferences().modules;
        if !modules.extensions || !modules.extension_store {
            self.status = crate::ui!(
                "拡張機能または拡張ストア連携がオフです。",
                "Extensions or store integration is disabled."
            )
            .into();
            self.complete_extension_request(document, Err(self.status.clone()));
            self.emit(None, None, false);
            return;
        }
        let outcome = Registry::open(&profile).and_then(|mut registry| {
            registry.confirm_install(prepared, approved, &AtomicBool::new(false))
        });
        let result = outcome.as_ref().map(|_| ()).map_err(ToString::to_string);
        self.status = match outcome {
            Ok(InstallOutcome::Installed(entry)) => {
                crate::ui_format!(
                    "{} {} をインストールしました。",
                    "Installed {} {}.",
                    entry.name,
                    entry.version
                )
            }
            Ok(InstallOutcome::Updated(entry)) => crate::ui_format!(
                "{} を {} に更新しました。{}",
                "Updated {} to {}. {}",
                entry.name,
                entry.version,
                if entry.enabled {
                    ""
                } else {
                    crate::ui!("拡張機能は無効です。", "This extension is disabled.")
                }
            ),
            Ok(InstallOutcome::Unchanged(entry)) => {
                crate::ui_format!(
                    "{} {} は登録済みです。",
                    "{} {} is already installed.",
                    entry.name,
                    entry.version
                )
            }
            Err(error) => error.to_string(),
        };
        self.complete_extension_request(document, result);
        self.emit(None, None, true);
    }

    // A superseded load did not commit, but the next button press is
    // relative to its intended destination, including at either boundary.
    fn traversal_target(&self, action: &Action) -> Option<usize> {
        let last = self.history.len().checked_sub(1)?;
        let from = self.cancelled_traversal.unwrap_or(self.current).min(last);
        match action {
            Action::Back => Some(from.saturating_sub(1)),
            Action::Forward => Some((from + 1).min(last)),
            _ => None,
        }
    }

    fn navigate(&mut self, action: Action, scroll: f64, cancel: &AtomicBool) {
        self.frozen = false;
        let action = if matches!(action, Action::ReloadUncached) {
            self.network.clear_http_cache();
            Action::Reload
        } else {
            action
        };
        if let Some((_, _, document)) = self.pending_install.take() {
            self.complete_extension_request(
                document,
                Err(
                    crate::ui!("インストールが取り消されました。", "Installation canceled.").into(),
                ),
            );
        }
        self.pending_file_picker = None;
        self.preload = Default::default();
        self.hovered_link = None;
        self.cursor = None;
        let target = self.traversal_target(&action);
        self.cancelled_traversal = None;
        let (url, action) = match action {
            Action::InstallExtension(listing, profile) => {
                self.start_extension_install(listing, profile, None, cancel);
                return;
            }
            Action::Link(url, source) => {
                self.load_target(
                    url,
                    Navigation::Link(source, None),
                    HistoryAction::Push(None),
                    scroll,
                    cancel,
                );
                return;
            }
            Action::Local(result, reload) => {
                match result {
                    Ok((url, data)) => self.load_target(
                        url,
                        Navigation::Local(data.into()),
                        if reload {
                            HistoryAction::Replace
                        } else {
                            HistoryAction::Push(None)
                        },
                        scroll,
                        cancel,
                    ),
                    Err(message) => {
                        self.status = message;
                        self.emit(None, None, true);
                    }
                }
                return;
            }
            Action::Address(input, offset) => {
                let settings = self.network.preferences();
                match crate::browser::resolve_address(&input, |term| settings.search_url(term)) {
                    Ok((_, Some(_))) if !settings.modules.search => {
                        self.status = crate::ui!(
                            "ウェブ検索はオフです。URL を入力してください。",
                            "Web search is off. Enter a URL."
                        )
                        .into();
                        self.emit(None, None, true);
                        return;
                    }
                    Ok((url, term)) => {
                        if let Some(post) = term
                            .and_then(|term| crate::browser::hesearch::submission(&settings, term))
                        {
                            self.load_target(
                                post.url().clone(),
                                Navigation::Form(post),
                                HistoryAction::Push(offset),
                                scroll,
                                cancel,
                            );
                            return;
                        }
                        (url, HistoryAction::Push(offset))
                    }
                    Err(error) => {
                        self.status = error.to_string();
                        self.emit(None, None, true);
                        return;
                    }
                }
            }
            Action::Back | Action::Forward => {
                let Some(index) = target.filter(|&index| index != self.current) else {
                    self.restore_displayed_address();
                    self.emit(None, None, true);
                    return;
                };
                (
                    self.history[index].url.clone(),
                    HistoryAction::Select(index),
                )
            }
            Action::Reload | Action::ReloadUncached => {
                let Some(entry) = self.history.get(self.current) else {
                    self.emit(None, None, true);
                    return;
                };
                (entry.url.clone(), HistoryAction::Replace)
            }
        };
        self.load_target(url, Navigation::Direct, action, scroll, cancel);
        if cancel.load(Ordering::Relaxed) {
            self.cancelled_traversal = target;
        }
    }

    fn restore_displayed_address(&mut self) {
        self.address = self
            .page
            .as_ref()
            .filter(|page| page.url().as_str() != "hayate:home")
            .map_or_else(String::new, |page| page.url().to_string());
    }

    fn load_target(
        &mut self,
        url: Url,
        navigation: Navigation,
        action: HistoryAction,
        scroll: f64,
        cancel: &AtomicBool,
    ) {
        let source = match navigation {
            Navigation::Direct => "direct",
            Navigation::Local(_) => "local",
            Navigation::Link(..) => "link",
            Navigation::Form(_) => "form",
        };
        crate::console_log::event(
            "navigate",
            format_args!(
                "{source} {} version={}",
                crate::console_log::target(&url),
                self.version
            ),
        );
        self.preload = Default::default();
        self.hovered_link = None;
        self.cursor = None;
        self.scrollbar_drag = None;
        self.selection_start = None;
        self.update_selection(find::TextSelection::default());
        self.finish_edit();
        if matches!(action, HistoryAction::Push(_)) {
            if let Some(entry) = self.history.get_mut(self.current) {
                entry.scroll = scroll.max(0.0);
                entry.left = self.viewport_left;
            }
            // Click and submit handlers may rewrite history before their default navigation.
            self.commit_history_changes();
        }
        let stored = match action {
            HistoryAction::Select(index) => self.history.get(index).cloned(),
            HistoryAction::Replace => self.history.get(self.current).cloned(),
            HistoryAction::Push(_) => None,
        };
        let same_entry_document = matches!(action, HistoryAction::Select(_))
            && stored
                .as_ref()
                .is_some_and(|entry| entry.document == self.document);
        if !same_entry_document && stored.as_ref().is_some_and(|entry| entry.posted) {
            self.status = crate::ui!(
                "フォームの再送信が必要です。送信元のページから送信してください。",
                "Resubmit the form from the original page."
            )
            .into();
            self.emit(None, None, true);
            return;
        }
        self.address = url.as_str().to_owned();
        if let Some(entry) = self.history.get_mut(self.current) {
            entry.scroll = scroll.max(0.0);
            entry.left = self.viewport_left;
        }
        let target_scroll = match action {
            HistoryAction::Select(index) => Some(self.history[index].scroll),
            HistoryAction::Replace => Some(scroll.max(0.0)),
            HistoryAction::Push(offset) => offset,
        };
        let reuse = !matches!(
            navigation,
            Navigation::Form(_) | Navigation::Link(_, Some(_))
        ) && !matches!(action, HistoryAction::Replace)
            && self.page.as_ref().is_some_and(|page| {
                let previous = page.url();
                same_entry_document
                    || matches!(action, HistoryAction::Push(_))
                        && (url.fragment().is_some() || previous.fragment().is_some())
                        && same_document(previous, &url)
            });
        let (index, length) = match action {
            HistoryAction::Push(_) => {
                let length = if self.history.is_empty() {
                    1
                } else {
                    (self.current + 2).min(history::CAPACITY)
                };
                (length - 1, length)
            }
            HistoryAction::Select(index) => (index, self.history.len()),
            HistoryAction::Replace => (self.current, self.history.len().max(1)),
        };
        let mut seed = history::Seed {
            url: url.clone(),
            state: stored
                .as_ref()
                .map(|entry| entry.state.clone())
                .unwrap_or_default(),
            index,
            length,
        };
        let local = match &navigation {
            Navigation::Local(data) => Some(data.clone()),
            _ if reuse => self
                .history
                .get(self.current)
                .and_then(|entry| entry.local.clone()),
            _ => stored.as_ref().and_then(|entry| entry.local.clone()),
        };
        if reuse {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let page = self.page.as_mut().unwrap();
            let hashchange = same_document(page.url(), &url);
            page.restore_history(&seed, same_entry_document, hashchange);
        } else {
            self.loading = matches!(url.scheme(), "http" | "https");
            if self.loading {
                self.status = crate::ui!("読み込み中…", "Loading…").to_string();
                self.emit(None, None, false);
            }
            let network = self.network.with_viewport(self.viewport);
            let initial = Some(history::Seed {
                url: seed.url.clone(),
                state: seed.state.clone(),
                index,
                length,
            });
            let download_url = url.clone();
            let start = Instant::now();
            let loaded = match navigation {
                Navigation::Form(request) => network.browse(Browse::Form(request), initial, cancel),
                Navigation::Link(source, name) => {
                    network.browse(Browse::Link(url, &source, name), initial, cancel)
                }
                Navigation::Direct | Navigation::Local(_) => {
                    let target = match &local {
                        Some(data) => Browse::Local(url, data),
                        None => Browse::Address(url),
                    };
                    network.browse(target, initial, cancel)
                }
            };
            if cancel.load(Ordering::Relaxed) {
                self.restore_displayed_address();
                self.emit(None, None, true);
                return;
            }
            match loaded {
                Ok(BrowseResult::Page(mut page)) => {
                    crate::console_log::event(
                        "page",
                        format_args!(
                            "{} {}ms",
                            crate::console_log::target(page.url()),
                            start.elapsed().as_millis()
                        ),
                    );
                    self.translation = Default::default();
                    self.document = self
                        .document
                        .checked_add(1)
                        .expect("document sequence exhausted");
                    if page.url() == &seed.url {
                        if let Some(entry) = &stored {
                            for related in &mut self.history {
                                if related.document == entry.document {
                                    related.document = self.document;
                                }
                            }
                        }
                    } else {
                        seed.state = history::HistoryState::default();
                    }
                    self.initial_script_navigation = page.scripts().has_navigation();
                    self.script_redraw = None;
                    self.page = Some(page);
                    self.editing = None;
                    self.seen_focus = None;
                    self.script_focus = None;
                    self.resize_assets_due = None;
                }
                Ok(BrowseResult::Download(download)) => {
                    // A store page's own install button links straight to the
                    // package, so install it instead of saving the file.
                    if let Some(listing) = crate::browser::store::Listing::for_package_download(
                        &download_url,
                        self.page.as_ref().map(|page| page.url()),
                    ) && let Some(profile) = self.network.extension_profile()
                    {
                        let profile = profile.to_path_buf();
                        self.restore_displayed_address();
                        self.status = self.page.as_ref().map_or_else(String::new, page_status);
                        self.start_extension_install(listing, profile, None, cancel);
                        return;
                    }
                    self.restore_displayed_address();
                    self.status = self.page.as_ref().map_or_else(String::new, page_status);
                    self.download = Some(download);
                    self.emit(None, None, true);
                    return;
                }
                Err(error) => {
                    crate::console_log::event("navigation failed", error.diagnostic());
                    if self.page.is_some() {
                        self.restore_displayed_address();
                    }
                    self.status = error.to_string();
                    self.emit(None, None, true);
                    return;
                }
            }
        }
        let page = self.page.as_ref().unwrap();
        self.address = if page.url().as_str() == "hayate:home" {
            String::new()
        } else {
            page.url().as_str().to_owned()
        };
        self.status = page_status(page);
        self.viewport_left = match action {
            HistoryAction::Select(index) => self.history[index].left,
            HistoryAction::Replace => self.viewport_left,
            HistoryAction::Push(_) if reuse => self.viewport_left,
            HistoryAction::Push(_) => 0.,
        };
        self.jump_left = Some(self.viewport_left);
        let loaded = Entry {
            local,
            left: self.viewport_left,
            // Reload and history traversal retry the original destination while
            // the error document itself keeps its isolated internal URL.
            url: if page.is_flight() {
                seed.url
            } else {
                page.url().clone()
            },
            scroll: target_scroll.unwrap_or(0.0),
            posted: page.was_posted(),
            document: self.document,
            state: seed.state,
        };
        match action {
            HistoryAction::Push(_) => self.push_entry(loaded),
            HistoryAction::Select(index) => {
                self.current = index;
                self.history[index] = loaded;
            }
            HistoryAction::Replace if self.history.is_empty() => self.push_entry(loaded),
            HistoryAction::Replace => self.history[self.current] = loaded,
        }
        let page = self.page.as_mut().unwrap();
        if !page.has_history_changes() {
            page.scripts()
                .set_history_position(self.current, self.history.len());
        }
        self.trim_at = Some(Instant::now() + Duration::from_secs(4));
        self.committed = true;
        self.visit = !page.was_posted() && matches!(page.url().scheme(), "http" | "https");
        let jump = if let Some(top) = target_scroll {
            Jump::Offset(top)
        } else if let Some(fragment) = page.url().fragment() {
            Jump::Fragment(crate::html::decode_fragment(fragment))
        } else {
            Jump::Top
        };
        self.render(Some(jump), true);
    }

    /// Verifies a store package and hands it to the permission confirmation
    /// gate. The desktop install button and store download links both use it.
    fn start_extension_install(
        &mut self,
        listing: crate::browser::store::Listing,
        profile: std::path::PathBuf,
        document: Option<u64>,
        cancel: &AtomicBool,
    ) {
        use crate::extensions::registry::Registry;
        let modules = self.network.preferences().modules;
        if !modules.extensions || !modules.extension_store {
            self.status = crate::ui!(
                "拡張機能または拡張ストア連携がオフです。",
                "Extensions or store integration is disabled."
            )
            .into();
            self.complete_extension_request(document, Err(self.status.clone()));
            self.emit(None, None, false);
            return;
        }
        self.status = crate::ui!("拡張機能を検証中…", "Verifying extension…").into();
        self.emit(None, None, false);
        match Registry::open(&profile).and_then(|mut registry| {
            self.network
                .prepare_listing_install(listing, &mut registry, cancel)
        }) {
            Ok(prepared) => {
                let requires_confirmation = prepared.request.confirmation_required;
                if requires_confirmation {
                    self.extension_permission = Some(prepared.request.clone());
                    self.status = crate::ui!(
                        "拡張機能の権限を確認してください。",
                        "Review extension permissions."
                    )
                    .into();
                }
                self.pending_install = Some((profile, prepared, document));
                if !requires_confirmation {
                    self.confirm_extension(false);
                    return;
                }
            }
            Err(error) => {
                self.status = error.to_string();
                self.complete_extension_request(document, Err(self.status.clone()));
            }
        }
        self.emit(None, None, true);
    }

    fn update_selection(&mut self, selection: find::TextSelection) {
        self.selected_text.clone_from(&selection.text);
        self.selected_image = selection.image;
        self.selection_rects.clone_from(&selection.rects);
        self.selection_update = Some(selection);
    }

    fn use_image(&mut self, node: NodeId, save: bool) {
        let bitmap = self.layout.as_ref().and_then(|layout| {
            layout.fragments().find_map(|(_, fragment)| {
                if fragment.node == Some(node)
                    && let FragmentKind::Image(paint) = &fragment.kind
                    && paint.visible
                {
                    return paint.image.clipboard_png();
                }
                None
            })
        });
        if let Some(bitmap) = bitmap {
            if save {
                self.download = Some(Download::image_png(bitmap));
            } else {
                self.clipboard_image = Some(bitmap);
            }
        } else {
            self.status = crate::ui!(
                "画像を取得できませんでした。",
                "Could not retrieve the image."
            )
            .into();
        }
        self.emit(None, None, false);
    }

    // Setup and Flight use continuous pointer input.
    // Other documents retain the existing click and text selection paths.
    fn internal_pointer(&mut self, name: &str, point: (f64, f64), held: bool) -> bool {
        let Some(page) = self
            .page
            .as_mut()
            .filter(|page| page.is_setup() || page.is_flight())
        else {
            return false;
        };
        if page.is_flight() && name == "pointermove" {
            return false;
        }
        let doc = page.document();
        let Some(mut id) = self
            .layout
            .as_ref()
            .and_then(|layout| layout.node_at(point.0, point.1))
            .or_else(|| {
                doc.element_by_id(if page.is_flight() {
                    "flight"
                } else {
                    "onboarding"
                })
            })
        else {
            return false;
        };
        while doc.node(id).name().is_none() {
            let Some(parent) = doc.node(id).parent else {
                return false;
            };
            id = parent;
        }
        if page.is_flight() && name == "pointerdown" && doc.element_by_id("flight") != Some(id) {
            return false;
        }
        let position = [point.0 - self.viewport_left, point.1 - self.viewport_offset];
        page.scripts().pointer_event(id, name, position, held);
        self.script_redraw
            .get_or_insert(self.next_layout.unwrap_or_else(Instant::now));
        true
    }

    fn begin_selection(&mut self, point: (f64, f64)) {
        self.update_selection(find::TextSelection::default());
        if self.editing.is_some() {
            self.finish_edit();
            if let Some(page) = &mut self.page {
                let _ = page.scripts().focus_element(None);
            }
        }
        if self.internal_pointer("pointerdown", point, true) {
            self.selection_start = Some(SelectionStart::Pointer);
            return;
        }
        // A plain click never needs the full text selection index.
        self.selection_start = Some(SelectionStart::Point(point));
        if self.hover_redraw.is_some() {
            self.hover_redraw = Some(Instant::now() + Duration::from_millis(180));
        }
        let uri = self
            .page
            .as_ref()
            .zip(self.layout.as_ref())
            .and_then(|(page, layout)| {
                let (node, fragment) = layout.content_at(point.0, point.1)?;
                let document = page.document();
                let allowed = std::iter::once(node)
                    .chain(forms::ancestors(document, node))
                    .find_map(|id| match document.node(id).attribute("draggable") {
                        Some(value) if value.eq_ignore_ascii_case("false") => Some(false),
                        Some(value) if value.eq_ignore_ascii_case("true") => Some(true),
                        _ => None,
                    })
                    .unwrap_or(true);
                if !allowed {
                    return None;
                }
                page.link(node)
                    .or_else(|| {
                        matches!(&fragment.kind, FragmentKind::Image(paint) if paint.visible)
                            .then(|| page.image_url(node))
                            .flatten()
                    })
                    .filter(|url| matches!(url.scheme(), "http" | "https"))
                    .map(|url| url.to_string())
            });
        self.drag_target = Some(DragTarget { point, uri });
        if self
            .layout
            .as_ref()
            .is_some_and(|layout| layout.scrollbar_at(point.0, point.1).is_some())
        {
            self.click(
                point.0,
                point.1,
                PointerClick::default(),
                self.viewport_offset,
                &AtomicBool::new(false),
            );
        } else {
            self.emit(None, None, false);
        }
    }

    fn select_text(&mut self, point: (f64, f64), unit: find::SelectionUnit) {
        if let Some((start, selection)) = self
            .layout
            .as_ref()
            .and_then(|layout| find::TextSelection::unit_at(layout, point, unit))
        {
            self.drag_target = None;
            self.selection_start = Some(SelectionStart::Position(start));
            self.update_selection(selection);
            self.emit(None, None, false);
        }
    }

    fn extend_selection(&mut self, point: (f64, f64), released: bool) {
        let (Some(start), Some(layout)) = (self.selection_start, &self.layout) else {
            return;
        };
        if self.scrollbar_drag.is_some() {
            return;
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if let SelectionStart::Point(origin) = start
            && let Some((node, fragment)) = layout.content_at(origin.0, origin.1)
            && matches!(&fragment.kind,FragmentKind::Image(paint) if paint.media.is_some())
            && let Some((rect, _)) = layout.fragments().find(|(_, f)| std::ptr::eq(*f, fragment))
            && let Some(page) = &mut self.page
        {
            let scale = (rect.width / 300.).min(rect.height / 46.).min(1.);
            let bottom = (rect.bottom() - origin.1) / scale;
            let right = (rect.right() - origin.0) / scale;
            if (30.0..=46.0).contains(&bottom) {
                // Seek once at release so a drag cannot start a decoder per pointer event.
                let duration = page.document().media_state(node).duration;
                if released && duration > 0. {
                    let fraction = ((point.0 - rect.x - 12. * scale) / (rect.width - 24. * scale))
                        .clamp(0., 1.);
                    page.scripts()
                        .media_control(node, "currentTime", fraction * duration);
                }
            } else if bottom < 30. && (67.0..126.0).contains(&right) {
                let volume = ((121. - (rect.right() - point.0) / scale) / 49.).clamp(0., 1.);
                page.scripts().media_control(node, "volume", volume);
                page.scripts().media_control(node, "muted", 0.);
                self.script_redraw = Some(Instant::now());
            }
            return;
        }
        if let SelectionStart::Point(origin) = start
            && let Some(range) = self.range_at(origin)
        {
            self.slide_range(range, point.0, released);
            return;
        }
        let start = match start {
            SelectionStart::Pointer => {
                if released {
                    self.internal_pointer("pointerup", point, false);
                    self.selection_start = None;
                }
                return;
            }
            SelectionStart::Position(start) => start,
            SelectionStart::Point(origin) => {
                let Some(start) = find::TextPosition::hit(layout, origin, true) else {
                    return;
                };
                self.selection_start = Some(SelectionStart::Position(start));
                start
            }
        };
        if let Some(end) = find::TextPosition::hit(layout, point, false) {
            self.update_selection(find::TextSelection::between(layout, start, end));
            self.emit(None, None, false);
        }
    }

    fn range_at(&self, point: (f64, f64)) -> Option<NodeId> {
        let page = self.page.as_ref()?;
        let node = self.layout.as_ref()?.node_at(point.0, point.1)?;
        let doc = page.document();
        (forms::is_range(doc.node(node)) && !forms::disabled(doc, node)).then_some(node)
    }

    /// Set a slider from a horizontal position in the page. The change event
    /// follows once, when the pointer is released.
    fn slide_range(&mut self, id: NodeId, x: f64, released: bool) {
        const THUMB: f64 = 16.0;
        let (Some(page), Some(layout)) = (&mut self.page, &self.layout) else {
            return;
        };
        let Some(rect) = layout
            .fragments()
            .find(|(_, fragment)| fragment.node == Some(id))
            .map(|(rect, _)| rect)
        else {
            return;
        };
        let track = (rect.width - THUMB).max(1.0);
        let mut position = ((x - rect.x - THUMB / 2.0) / track).clamp(0.0, 1.0);
        let doc = page.document();
        let rtl = std::iter::once(id)
            .chain(forms::ancestors(doc, id))
            .find_map(|node| doc.node(node).attribute("dir"))
            .is_some_and(|dir| dir.eq_ignore_ascii_case("rtl"));
        if rtl {
            position = 1.0 - position;
        }
        let moved = page.scripts().slide_range(id, position).unwrap_or(false);
        if moved {
            self.range_moved = true;
        }
        let page = self.page.as_mut().unwrap();
        if released && std::mem::take(&mut self.range_moved) {
            let _ = page.scripts().change_control(id);
        }
        if moved || released {
            self.render(None, false);
        }
    }

    fn context_menu(&mut self, point: (f64, f64), widget_point: (i32, i32)) {
        let (Some(page), Some(layout)) = (&self.page, &self.layout) else {
            return;
        };
        let link = RasterMeasurer::new()
            .ok()
            .and_then(|mut measure| page.link_at(layout, self.viewport, point, &mut measure))
            .map(|(url, source)| NewTab {
                url,
                source,
                foreground: false,
            });
        let editable = layout.node_at(point.0, point.1).and_then(|node| {
            std::iter::once(node)
                .chain(forms::ancestors(page.document(), node))
                .find(|&id| {
                    page.editable_value(id).is_some()
                        && page.document().node(id).attribute("readonly").is_none()
                        && !forms::disabled(page.document(), id)
                })
        });
        let image = layout
            .content_at(point.0, point.1)
            .and_then(|(node, fragment)| {
                matches!(&fragment.kind, FragmentKind::Image(paint) if paint.visible).then(|| {
                    ImageContext {
                        node,
                        address: page.image_url(node),
                        source: page.url().clone(),
                    }
                })
            });
        let selection = self
            .selection_rects
            .iter()
            .any(|rect| rect.contains(point.0, point.1));
        let needs_editor = editable.is_some() && self.editing.map(|(id, _)| id) != editable;
        if needs_editor {
            self.selection_start = None;
            self.update_selection(find::TextSelection::default());
            self.finish_edit();
            let page = self.page.as_mut().unwrap();
            let _ = page.scripts().focus_element(editable);
            self.editing = editable.map(|id| (id, false));
        }
        self.context_menu = Some(ContextMenu {
            point: widget_point,
            link,
            editable: editable.is_some(),
            selection,
            image,
        });
        if needs_editor {
            self.render(None, false);
        } else {
            self.emit(None, None, false);
        }
    }

    fn click(&mut self, x: f64, y: f64, input: PointerClick, scroll: f64, cancel: &AtomicBool) {
        if !input.middle
            && let Some(bar) = self
                .layout
                .as_ref()
                .and_then(|layout| layout.scrollbar_at(x, y))
        {
            let travel = bar.track.width - bar.thumb.width;
            let maximum = self
                .scroll_regions
                .get(&bar.node)
                .map_or(0.0, |range| range[0]);
            if travel > 0.0 && maximum > 0.0 {
                let scale = maximum / travel;
                let current = self
                    .page
                    .as_ref()
                    .map(|page| page.element_scroll(bar.node))
                    .unwrap_or_default();
                let offset = if (bar.thumb.x..=bar.thumb.right()).contains(&bar.x) {
                    current[0]
                } else {
                    ((bar.x - bar.track.x - bar.thumb.width / 2.0) * scale).clamp(0.0, maximum)
                };
                self.scrollbar_drag = Some(ScrollbarDrag {
                    node: bar.node,
                    start_x: x,
                    start_offset: offset,
                    scale,
                });
                if self.scroll_region_to(bar.node, [offset, current[1]], (x, y), true) {
                    return;
                }
            }
            self.emit(None, None, true);
            return;
        }
        if let (Some(page), Some(layout)) = (&mut self.page, &self.layout)
            && page.has_frames()
        {
            let result = RasterMeasurer::new()
                .map_err(|error| error.to_string())
                .and_then(|mut measure| {
                    page.activate_frame(
                        &self.network,
                        layout,
                        self.viewport,
                        (x, y),
                        PointerClick {
                            viewport_point: Some([x - self.viewport_left, y - scroll]),
                            ..input
                        },
                        cancel,
                        &mut measure,
                    )
                    .map_err(|error| error.to_string())
                });
            match result {
                Ok(Some(FrameNavigation::Top { url, source })) => {
                    self.load_target(
                        url,
                        Navigation::Link(source, None),
                        HistoryAction::Push(None),
                        scroll,
                        cancel,
                    );
                    return;
                }
                Ok(Some(FrameNavigation::NewTab {
                    url,
                    source,
                    foreground,
                })) => {
                    self.new_tab = Some(NewTab {
                        url,
                        source,
                        foreground,
                    });
                    self.emit(None, None, true);
                    self.script_redraw = Some(Instant::now());
                    return;
                }
                Err(error) => self.status = error,
                Ok(None) => {
                    if let Some(id) = layout.node_at(x, y) {
                        self.activate_node(
                            id,
                            PointerClick {
                                viewport_point: Some([x - self.viewport_left, y - scroll]),
                                ..input
                            },
                            scroll,
                            cancel,
                        );
                    } else {
                        self.autoscroll = input.middle;
                        self.emit(None, None, true);
                    }
                    return;
                }
                Ok(Some(FrameNavigation::Stay)) => self.status.clear(),
            }
            self.render(None, true);
            return;
        }
        let Some(id) = self.layout.as_ref().and_then(|layout| layout.node_at(x, y)) else {
            self.autoscroll = input.middle;
            self.emit(None, None, true);
            return;
        };
        self.activate_node(
            id,
            PointerClick {
                viewport_point: Some([x - self.viewport_left, y - scroll]),
                ..input
            },
            scroll,
            cancel,
        );
    }

    fn activate_node(&mut self, id: NodeId, input: PointerClick, scroll: f64, cancel: &AtomicBool) {
        let Some(page) = &self.page else {
            self.emit(None, None, true);
            return;
        };
        let document_revision = page.document().revision;
        let form_revision = page.forms().revision;
        let focus = page.forms().focus;
        self.finish_edit();
        let page = self.page.as_mut().unwrap();
        let mut target = id;
        let document = page.document();
        while document.node(target).name().is_none() {
            let Some(parent) = document.node(target).parent else {
                break;
            };
            target = parent;
        }
        let doc = page.document();
        if forms::disabled(doc, target)
            && (forms::input(doc.node(target)).is_some()
                || forms::is_html(doc.node(target), "button")
                || forms::is_html(doc.node(target), "select"))
        {
            self.render(None, true);
            return;
        }
        let pressed =
            !input.middle && matches!(self.selection_start, Some(SelectionStart::Pointer));
        if pressed {
            self.selection_start = None;
        }
        let default = match page.scripts().finish_pointer_click(target, input, pressed) {
            Ok(allowed) => allowed,
            Err(error) => {
                self.status = error.to_string();
                false
            }
        };
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if default
            && !input.middle
            && page.media_action(
                target,
                " ",
                input.viewport_point.and_then(|[x, y]| {
                    self.layout
                        .as_ref()?
                        .fragments()
                        .find(|(_, f)| {
                            f.node == Some(target) && matches!(f.kind, FragmentKind::Image(_))
                        })
                        .map(|(rect, _)| (rect, x, y + scroll))
                }),
            )
        {
            self.update_media_controls(scroll);
            return;
        }
        let link = page
            .link_target(target)
            .map(|link| (link.url, link.download.map(str::to_owned), link.new_context));
        let start_autoscroll = input.middle && default && link.is_none();
        if default && let Some((url, hint, new_context)) = link {
            let source = page.script_url().clone();
            // file: origins are opaque. The viewer's Save link can use the
            // already granted bytes without reading a path from the page.
            if hint.is_some()
                && source.scheme() == "file"
                && same_document(&url, &source)
                && let Some(data) = self
                    .history
                    .get(self.current)
                    .and_then(|entry| entry.local.as_ref())
            {
                use base64::{Engine, engine::general_purpose::STANDARD};
                if self.network.preferences().modules.downloads
                    && let Ok(bytes) = STANDARD.decode(data.as_bytes())
                {
                    let name = crate::browser::download::filename(&url, None, None);
                    self.download = Some(Download::from_bytes(name, bytes));
                }
                self.emit(None, None, true);
                return;
            }
            let download = hint.filter(|_| url.origin() == source.origin());
            let modifier = input.control || input.meta || input.middle;
            if (download.is_none() && (modifier || new_context))
                || (url.scheme() == "file" && !same_document(&source, &url))
            {
                self.new_tab = Some(NewTab {
                    url,
                    source,
                    foreground: !modifier || input.shift,
                });
                self.emit(None, None, true);
                self.script_redraw = Some(Instant::now());
            } else {
                let action = if page.is_flight()
                    && self
                        .history
                        .get(self.current)
                        .is_some_and(|entry| entry.url == url)
                {
                    HistoryAction::Replace
                } else {
                    HistoryAction::Push(None)
                };
                self.load_target(
                    url,
                    Navigation::Link(source, download),
                    action,
                    scroll,
                    cancel,
                );
            }
            return;
        }
        if !default && self.poll_navigation(scroll, cancel) {
            return;
        }
        self.autoscroll = start_autoscroll;
        if default
            && !input.middle
            && let Some([x, y]) = input.viewport_point
            && let point = (x + self.viewport_left, y + scroll)
            && self.range_at(point) == Some(target)
        {
            self.slide_range(target, point.0, true);
        }
        let page = self.page.as_mut().unwrap();
        if default && !input.middle {
            let doc = page.document();
            let mut control = std::iter::once(target)
                .chain(forms::ancestors(doc, target))
                .find(|&id| {
                    let node = doc.node(id);
                    forms::input(node).is_some()
                        || forms::is_html(node, "button")
                        || forms::is_html(node, "select")
                        || forms::is_html(node, "label")
                });
            if let Some(label) = control.filter(|&id| forms::is_html(doc.node(id), "label")) {
                control = forms::label_control(doc, label);
            }
            let doc = page.document();
            let details = control
                .is_none()
                .then(|| {
                    std::iter::once(target)
                        .chain(forms::ancestors(doc, target))
                        .find_map(|summary| forms::details_for_summary(doc, summary))
                })
                .flatten();
            if let Some(details) = details {
                page.scripts().toggle_details(details);
            }
            let doc = page.document();
            if let Some(control) = control.filter(|&id| !forms::disabled(doc, id)) {
                let node = doc.node(control);
                if forms::is_submitter(doc, control)
                    && let Some(form) = forms::owner(doc, control)
                {
                    self.submit(form, Some(control), scroll, cancel);
                    return;
                }
                if forms::is_html(node, "select") {
                    self.editing = Some((control, false));
                }
                match forms::input(node) {
                    Some(Input::Text | Input::Password | Input::Textarea)
                        if node.attribute("readonly").is_none() =>
                    {
                        self.editing = Some((control, false));
                        if let Some([x, y]) = input.viewport_point
                            && let Some(layout) = &self.layout
                        {
                            if self.measurer.is_none() {
                                self.measurer = RasterMeasurer::new().ok();
                            }
                            if let Some(measure) = &mut self.measurer
                                && let Some(caret) = keyboard::field_caret(
                                    layout,
                                    measure,
                                    control,
                                    &page.forms().value(doc, control),
                                    (x + self.viewport_left, y + scroll),
                                )
                            {
                                page.scripts().set_caret(control, caret, caret);
                            }
                        }
                    }
                    Some(Input::File) => {
                        self.file_picker = Some(FilePicker {
                            id: control,
                            multiple: node.attribute("multiple").is_some(),
                            accept: node
                                .attribute("accept")
                                .unwrap_or("")
                                .chars()
                                .take(8192)
                                .collect(),
                        });
                        self.pending_file_picker = Some(control);
                    }
                    _ => {}
                }
            }
        }
        let document_changed = page.document().revision != document_revision;
        if document_changed {
            self.network.refresh_assets(page, cancel);
        }
        if document_changed || page.forms().revision != form_revision || page.forms().focus != focus
        {
            self.render(None, true);
        } else {
            self.emit(None, None, true);
        }
    }

    fn focus_next(&mut self, reverse: bool, scroll: f64) {
        self.finish_edit();
        let (Some(page), Some(layout)) = (&mut self.page, &self.layout) else {
            return;
        };
        page.clear_frame_focus();
        let doc = page.document();
        let mut visible = std::collections::HashSet::new();
        for (rect, fragment) in layout.fragments() {
            if rect.width > 0.0
                && rect.height > 0.0
                && let Some(node) = fragment.node
            {
                for id in std::iter::once(node).chain(forms::ancestors(doc, node)) {
                    if !visible.insert(id) {
                        break;
                    }
                }
            }
        }
        let mut targets: Vec<_> = doc
            .walk(crate::html::Document::ROOT)
            .filter(|(id, _)| visible.contains(id) && forms::focusable(doc, *id))
            .filter_map(|(id, node)| {
                let index = node
                    .attribute("tabindex")
                    .and_then(|index| index.trim().parse::<i32>().ok())
                    .unwrap_or(0);
                (index >= 0).then_some((index == 0, index, id))
            })
            .collect();
        targets.sort_by_key(|&(default_order, index, _)| (default_order, index));
        if reverse {
            targets.reverse();
        }
        let current = page.forms().focused(doc);
        let next = targets
            .iter()
            .position(|&(_, _, id)| Some(id) == current)
            .map_or(0, |index| index + 1);
        let Some(&(_, _, id)) = targets.get(next) else {
            let _ = page.scripts().focus_element(None);
            self.focus_chrome = true;
            self.render(None, false);
            return;
        };
        let _ = page.scripts().focus_element(Some(id));
        if matches!(
            forms::input(page.document().node(id)),
            Some(Input::Text | Input::Password | Input::Textarea)
        ) && page.document().node(id).attribute("readonly").is_none()
        {
            self.editing = Some((id, false));
        }
        self.render(Some(Jump::Focus(id, scroll)), false);
    }

    fn hover(&mut self, point: Option<(f64, f64)>) {
        if let Some(drag) = self.scrollbar_drag {
            if let Some((x, y)) = point
                && x.is_finite()
                && let Some(range) = self.scroll_regions.get(&drag.node)
            {
                let current = self
                    .page
                    .as_ref()
                    .map(|page| page.element_scroll(drag.node))
                    .unwrap_or_default();
                let offset =
                    (drag.start_offset + (x - drag.start_x) * drag.scale).clamp(0.0, range[0]);
                self.scroll_region_to(drag.node, [offset, current[1]], (x, y), false);
            }
            return;
        }
        let held = matches!(self.selection_start, Some(SelectionStart::Pointer));
        match point {
            Some(pos) => self.internal_pointer("pointermove", pos, held),
            None => self.internal_pointer("pointerleave", (-1.0, -1.0), held),
        };
        let (link, cursor) = point
            .zip(self.page.as_ref().zip(self.layout.as_deref()))
            .map_or((None, None), |(point, (page, layout))| {
                pointer_at(page, layout, point)
            });
        let hovered = point
            .zip(self.layout.as_deref())
            .and_then(|((x, y), layout)| layout.node_at(x, y));
        let restyle = self
            .page
            .as_mut()
            .is_some_and(|page| page.scripts().hover_element(hovered));
        if link != self.hovered_link
            && self.preload_enabled
            && self.refresh_period.is_some()
            && let Some(page) = &self.page
        {
            self.preload.schedule(page.url(), link.as_deref());
        }
        let chrome_changed = link != self.hovered_link || cursor != self.cursor;
        self.hovered_link = link;
        self.cursor = cursor;
        // Keep the link preview and DOM state current, but avoid a full
        // layout for every element crossed on the way to a click.
        if restyle {
            self.hover_redraw = Some(Instant::now() + Duration::from_millis(40));
        }
        if chrome_changed {
            self.emit(None, None, false);
        }
    }

    fn scroll(&mut self, x: f64, y: f64, delta: [f64; 2]) {
        if !delta.iter().all(|delta| delta.is_finite()) || delta == [0.0; 2] {
            return;
        }
        if let (Some(page), Some(layout)) = (&self.page, &self.layout)
            && let Some((id, next)) = page.scroll_target(layout, &self.scroll_regions, x, y, delta)
            && self.scroll_region_to(id, next, (x, y), false)
        {
            return;
        }
        self.scroll_delta = delta;
        self.emit(None, None, false);
    }

    fn scroll_region_to(
        &mut self,
        id: NodeId,
        next: [f64; 2],
        point: (f64, f64),
        done: bool,
    ) -> bool {
        let (Some(page), Some(layout)) = (&mut self.page, &mut self.layout) else {
            return false;
        };
        let current = page.element_scroll(id);
        if current == next {
            return false;
        }
        page.scripts().set_element_scroll(id, next);
        let delta = [0, 1].map(|axis| next[axis] - current[axis]);
        self.layout_generation += 1;
        let tree = Arc::make_mut(layout);
        tree.offset_scroll_contents(|node| (node == id).then_some(delta));
        tree.position_viewport(self.viewport, [self.viewport_left, self.viewport_offset]);
        (self.hovered_link, self.cursor) = pointer_at(page, layout, point);
        if !self.find.query.is_empty() {
            self.find.refresh(layout, self.find_clip, false);
            self.find_update = Some(find::Update {
                result: self.find.clone(),
                reveal: false,
            });
        }
        let frame = Frame::new(Arc::clone(layout));
        *self.visible_motion.get_mut() = None;
        if let Some(page) = &mut self.page {
            page.prioritize_visible_frames(layout, self.viewport, self.viewport_offset);
            page.prioritize_images(
                &self.network,
                Some(layout),
                self.viewport,
                self.viewport_offset,
            );
            page.scripts()
                .sample_intersections(layout, self.viewport, self.viewport_offset);
        }
        self.emit(Some(frame), None, done);
        true
    }

    fn agent_page(
        &mut self,
        request: agent_page::Request,
        cancel: &AtomicBool,
    ) -> agent_page::Outcome {
        let agent_page::Request {
            id,
            observation,
            version,
            origin,
            top,
            operation: action,
        } = request;
        use agent_page::{Click, Operation, Outcome};
        if cancel.load(Ordering::Relaxed) {
            return Outcome::Error(
                crate::ui!("AI の操作は中止されました。", "AI action canceled.").into(),
            );
        }
        if self.version != version || !top.is_finite() || top < 0.0 {
            return Outcome::Error(
                crate::ui!("タブの状態が変わりました。", "Tab state changed.").into(),
            );
        }
        if self.loading {
            return Outcome::Busy;
        }
        let (Some(page), Some(layout)) = (&self.page, &self.layout) else {
            return Outcome::Error(
                crate::ui!("読み取れるページがありません。", "No readable page.").into(),
            );
        };
        if !agent_page::public_url(page.script_url()) {
            return Outcome::Error(
                crate::ui!("Web ページで実行してください。", "Open a web page first.").into(),
            );
        }
        if page.script_url().origin().ascii_serialization() != origin {
            self.agent_snapshot = None;
            return Outcome::Handoff(crate::ui!("対象ページのサイトが切り替わりました。アドレスを確認してから共有を再開してください。", "The target site changed. Check the address before sharing again.").into());
        }
        if matches!(action, Operation::RestoreText) {
            self.translation = Default::default();
            let anchor = super::translation::anchor(layout, top);
            self.page.as_mut().unwrap().scripts().translations().clear();
            self.render(anchor.map(|(id, d)| Jump::Anchor(id, d, top)), false);
            return Outcome::Done;
        }
        if let Some(reason) = agent_page::handoff(page) {
            self.agent_snapshot = None;
            return Outcome::Handoff(reason);
        }
        match action {
            Operation::RestoreText => unreachable!(),
            Operation::Translate | Operation::ApplyTranslation { .. } => {
                if let Operation::ApplyTranslation { token, reply } = action {
                    if !self
                        .translation
                        .current(self.document, page.script_url().as_str(), token)
                    {
                        return Outcome::Error(
                            crate::ui!(
                                "翻訳する文書が変わりました。",
                                "The document being translated changed."
                            )
                            .into(),
                        );
                    }
                    let changes = self.translation.apply(page.document(), layout, &reply);
                    if !changes.is_empty() {
                        let anchor = super::translation::anchor(layout, top);
                        self.page
                            .as_mut()
                            .unwrap()
                            .scripts()
                            .translations()
                            .extend(changes);
                        self.render(anchor.map(|(id, d)| Jump::Anchor(id, d, top)), false);
                    }
                } else {
                    self.translation.start(
                        self.document,
                        page.script_url().as_str(),
                        page.document(),
                        layout,
                        top,
                        self.viewport.height,
                    );
                }
                let spans = self.translation.next(
                    id,
                    self.page.as_ref().unwrap().document(),
                    self.layout.as_ref().unwrap(),
                );
                Outcome::Translation {
                    spans,
                    applied: self.translation.applied,
                    skipped: self.translation.skipped,
                    more: self.translation.more,
                }
            }
            Operation::Article => {
                let (mut body, truncated) = agent_page::article_text(page, layout);
                if truncated {
                    body.push_str(crate::ui!(
                        "\n[本文はここまで。続きは省略されています]",
                        "\n[Remaining text omitted]"
                    ));
                }
                Outcome::ReadOnly(body)
            }
            Operation::LocalSummary { document } => {
                if self.document != document || super::is_private() {
                    return Outcome::Busy;
                }
                let (body, truncated) = agent_page::article_text(page, layout);
                if cancel.load(Ordering::Relaxed) {
                    return Outcome::Busy;
                }
                Outcome::ReadOnly(super::agent_ui::page_summary(&body, truncated))
            }
            Operation::Read => {
                let (result, snapshot) =
                    agent_page::observe(page, layout, self.viewport, top, self.document);
                self.agent_snapshot = Some((id, snapshot));
                Outcome::Page(result)
            }
            Operation::Find(text) => Outcome::ReadOnly(agent_page::find_text(
                layout,
                self.viewport,
                self.viewport_left,
                top,
                text,
            )),
            Operation::Outline => Outcome::ReadOnly(agent_page::outline(page, layout, top)),
            Operation::Capture => {
                if page
                    .document()
                    .walk(crate::html::Document::ROOT)
                    .any(|(_, node)| forms::is_html(node, "iframe"))
                {
                    return Outcome::Error(
                        crate::ui!(
                            "埋め込みフレームのあるページでは撮影できません。",
                            "Cannot capture pages containing embedded frames."
                        )
                        .into(),
                    );
                }
                use base64::{Engine, engine::general_purpose::STANDARD};
                match Frame::new(Arc::clone(layout)).agent_png(
                    self.viewport.width,
                    self.viewport.height,
                    [self.viewport_left, top],
                ) {
                    Ok(png) => Outcome::Image(STANDARD.encode(png)),
                    Err(error) => Outcome::Error(error.to_string()),
                }
            }
            Operation::Point { element }
            | Operation::Click { element, .. }
            | Operation::Fill { element, .. } => {
                let Some((node, label, point)) =
                    self.agent_snapshot.as_ref().and_then(|(read, snapshot)| {
                        (Some(*read) == observation)
                            .then(|| {
                                snapshot.target(
                                    page,
                                    layout,
                                    self.viewport,
                                    top,
                                    self.document,
                                    element,
                                )
                            })
                            .flatten()
                    })
                else {
                    return Outcome::Error(
                        crate::ui!(
                            "要素が移動したかページが変わりました。ページを読み直してください。",
                            "The element moved or the page changed. Read the page again."
                        )
                        .into(),
                    );
                };
                if matches!(action, Operation::Point { .. }) {
                    return Outcome::Pointer {
                        point,
                        label: label.to_owned(),
                    };
                }
                if let Operation::Click { approved, .. } = action {
                    match agent_page::click(page, node, label, approved) {
                        Click::Review(message) => return Outcome::Review(message),
                        Click::Handoff(message) => return Outcome::Handoff(message),
                        Click::Activate(node) => {
                            self.activate_node(node, PointerClick::default(), top, cancel)
                        }
                        Click::Navigate(url) => {
                            let source = page.script_url().clone();
                            self.load_target(
                                url,
                                Navigation::Link(source, None),
                                HistoryAction::Push(None),
                                top,
                                cancel,
                            );
                        }
                    }
                } else if let Operation::Fill {
                    value, approved, ..
                } = action
                {
                    if !approved {
                        return Outcome::Error(
                            crate::ui!("入力には確認が必要です。", "Input requires confirmation.")
                                .into(),
                        );
                    }
                    if !agent_page::fillable(page.document(), node) {
                        return Outcome::Handoff(
                            crate::ui!(
                                "この入力欄はページで操作してください。",
                                "Use this field on the page."
                            )
                            .into(),
                        );
                    }
                    if self.user_editing() {
                        return Outcome::Handoff(
                            crate::ui!(
                                "ページ上で編集中の入力を終えてから再開してください。",
                                "Finish editing the page before resuming."
                            )
                            .into(),
                        );
                    }
                    if let Some(page) = self.page.as_mut() {
                        if page.scripts().edit_control(node, value).is_err() {
                            return Outcome::Error(
                                crate::ui!(
                                    "入力欄を更新できませんでした。",
                                    "Could not update the field."
                                )
                                .into(),
                            );
                        }
                    }
                    self.render(None, true);
                }
                self.agent_snapshot = None;
                Outcome::Done
            }
        }
    }

    fn fill_credential(
        &mut self,
        id: NodeId,
        version: u64,
        origin: &str,
        field: CredentialField,
        mut value: String,
        login: Option<String>,
    ) {
        use zeroize::{Zeroize, Zeroizing};

        let mut login = login.map(Zeroizing::new);
        let accepted = version == self.version
            && self.editing.is_some_and(|(open, _)| open == id)
            && self.page.as_ref().is_some_and(|page| {
                can_fill_credential(page.document(), page.script_url(), id, origin, field)
            });
        if accepted && let Some(page) = self.page.as_mut() {
            let login_filled = login.take().is_none_or(|mut value| {
                let target = paired_login(page.document(), id);
                target.is_some_and(|target| {
                    page.scripts()
                        .edit_control(target, std::mem::take(&mut *value))
                        .is_ok()
                        && can_fill_credential(
                            page.document(),
                            page.script_url(),
                            id,
                            origin,
                            field,
                        )
                })
            });
            if login_filled {
                self.edit(id, value);
                return;
            }
        }
        value.zeroize();
        self.status = crate::ui!(
            "入力先を確認できません。対象の欄を選び、1項目ずつ入力してください。",
            "Cannot verify the input target. Select a field and enter one item at a time."
        )
        .into();
        self.emit(None, None, false);
    }

    fn edit(&mut self, id: NodeId, value: String) {
        if !self.editing.is_some_and(|editing| editing.0 == id) || value.len() > 64 * 1024 {
            return;
        }
        if let Some(page) = self.page.as_mut() {
            let _ = page.scripts().edit_control(id, value);
            self.editing = Some((id, true));
            page.scripts().set_caret(id, usize::MAX, usize::MAX);
            self.script_redraw
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(17));
        }
    }

    fn choose(&mut self, select: NodeId, option: NodeId, cancel: &AtomicBool) {
        if self.editing.map(|(id, _)| id) != Some(select) {
            self.emit(None, None, true);
            return;
        }
        self.editing = None;
        if let Some(page) = self.page.as_mut() {
            if let Err(error) = page.scripts().choose_option(select, option) {
                self.status = error.to_string();
            }
            self.network.refresh_assets(page, cancel);
            self.render(None, true);
        }
    }

    /// A field that only a script focused does not count until it is changed.
    fn user_editing(&self) -> bool {
        self.editing
            .is_some_and(|(id, changed)| changed || self.script_focus != Some(id))
    }

    /// Typing goes to the field that has the page focus, also when a script
    /// moved the focus there.
    fn sync_editing(&mut self) {
        if self.loading {
            return;
        }
        if self.autofocus_document.replace(self.document) != Some(self.document) {
            self.autofocus();
        }
        let Some(page) = &self.page else { return };
        let focus = page.forms().focused(page.document());
        let moved = focus != self.seen_focus;
        self.seen_focus = focus;
        let current = self.editing.map(|(id, _)| id);
        if current == focus {
            return;
        }
        let field = focus.filter(|&id| page.editable_value(id).is_some());
        if current.is_some() && !moved {
            return;
        }
        if current.is_none() && field.is_none() {
            return;
        }
        if matches!(self.editing, Some((_, true))) {
            self.script_redraw.get_or_insert_with(Instant::now);
        }
        self.finish_edit();
        self.editing = field.map(|id| (id, false));
        self.script_focus = field;
    }

    fn autofocus(&mut self) {
        let Some(page) = &mut self.page else { return };
        let doc = page.document();
        if page.forms().focused(doc).is_some() || page.url().fragment().is_some() {
            return;
        }
        let target = doc
            .walk(crate::html::Document::ROOT)
            .find(|&(id, node)| node.attribute("autofocus").is_some() && forms::focusable(doc, id))
            .map(|(id, _)| id);
        if target.is_some() {
            let _ = page.scripts().focus_element(target);
            self.script_redraw.get_or_insert_with(Instant::now);
        }
    }

    fn finish_edit(&mut self) {
        self.script_focus = None;
        if let Some((id, true)) = self.editing.take()
            && let Some(page) = self.page.as_mut()
        {
            let _ = page.scripts().change_control(id);
            page.autosave_settings();
        }
    }

    fn commit(&mut self, id: NodeId, key: EnterKey, scroll: f64, cancel: &AtomicBool) {
        if !self.editing.is_some_and(|editing| editing.0 == id) {
            self.emit(None, None, true);
            return;
        }
        if let Some(page) = self.page.as_mut() {
            let multiline = forms::input(page.document().node(id)) == Some(Input::Textarea);
            let allowed = page
                .scripts()
                .enter_key(id, key, multiline)
                .unwrap_or(false);
            if self.poll_navigation(scroll, cancel) {
                return;
            }
            if multiline || !allowed {
                if multiline && allowed && !key.control && !key.alt && !key.meta {
                    self.field_key(
                        id,
                        &crate::js::KeyboardInput {
                            key: "Enter".into(),
                            ..Default::default()
                        },
                    );
                }
                if let Some(page) = self.page.as_mut() {
                    self.network.refresh_assets(page, cancel);
                }
                self.render(None, true);
                return;
            }
        }
        self.finish_edit();
        if let Some(page) = self.page.as_mut() {
            let doc = page.document();
            if let Some(form) = forms::owner(doc, id) {
                let submitter = doc.walk(crate::html::Document::ROOT).find_map(|(id, _)| {
                    (forms::is_submitter(doc, id) && forms::owner(doc, id) == Some(form))
                        .then_some(id)
                });
                if !submitter.is_some_and(|id| forms::disabled(doc, id)) {
                    let enabled = submitter.map_or_else(
                        || {
                            doc.walk(crate::html::Document::ROOT)
                                .filter(|&(id, node)| {
                                    matches!(
                                        forms::input(node),
                                        Some(Input::Text | Input::Password)
                                    ) && forms::owner(doc, id) == Some(form)
                                })
                                .take(2)
                                .count()
                                <= 1
                        },
                        |_| true,
                    );
                    if enabled
                        && submitter.is_none_or(|id| page.scripts().click(id).unwrap_or(false))
                    {
                        self.submit(form, submitter, scroll, cancel);
                        return;
                    }
                }
            }
        }
        self.render(None, true);
    }

    fn submit(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
        scroll: f64,
        cancel: &AtomicBool,
    ) {
        let page = self.page.as_mut().unwrap();
        let settings = self.network.preferences();
        if let Some(result) = page.customize_home(form, submitter) {
            match result {
                Ok(()) => self.navigate(Action::Reload, scroll, cancel),
                Err(message) => {
                    self.status = message.into();
                    self.render(None, true);
                }
            }
            return;
        }
        match page.form_submission_with_search(form, submitter, &settings) {
            Ok(Some(submission)) => {
                let retain_scroll = submission.url().scheme() == "hayate"
                    && submission.url().path() == "settings"
                    && submission
                        .url()
                        .query_pairs()
                        .any(|(key, value)| key == "save" && value == "1");
                self.load_target(
                    submission.url().clone(),
                    Navigation::Form(submission),
                    HistoryAction::Push(retain_scroll.then_some(scroll)),
                    scroll,
                    cancel,
                );
                return;
            }
            Ok(None) => {}
            Err(error) => self.status = error.to_string(),
        }
        self.network.refresh_assets(page, cancel);
        self.render(None, true);
    }

    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    fn update_media_controls(&mut self, scroll: f64) {
        if let Some(node) = self.page.as_mut().and_then(|page| page.take_media_expand()) {
            if let Some((_, _, old)) = self.expanded_media.take() {
                self.render(Some(Jump::Offset(old)), false);
            } else {
                self.expanded_media = Some((self.document, node, scroll));
                self.render(Some(Jump::Top), false);
            }
        } else {
            self.script_redraw = Some(Instant::now());
        }
    }

    fn render(&mut self, jump: Option<Jump>, done: bool) {
        self.hover_redraw = None;
        let started = Instant::now();
        if jump.is_some() {
            self.pending_jump = jump;
        }
        let Some(page) = &mut self.page else { return };
        page.autosave_settings();
        page.save_flight_score();
        if self.committed {
            // Include images decoded while the document was being parsed.
            page.poll_images();
            crate::console_log::event(
                "render",
                format_args!("start version={} zoom={}%", self.version, self.zoom),
            );
        }
        page.enable_css_animations();
        let frame = (|| {
            if self.measurer.is_none() {
                self.measurer = Some(RasterMeasurer::new()?);
            }
            let measure = self.measurer.as_mut().unwrap();
            let (mut layout, retry) = page.layout_for_render(
                self.viewport,
                measure,
                crate::desktop::dpi::page(self.zoom),
            );
            if retry {
                self.script_redraw
                    .get_or_insert(Instant::now() + Duration::from_millis(17));
            }
            if let Some((document, node, _)) = self.expanded_media {
                let image = layout
                    .fragments()
                    .find(|(_, f)| {
                        f.node == Some(node)
                            && matches!(&f.kind,FragmentKind::Image(p) if p.media.is_some())
                    })
                    .map(|(_, f)| f.clone());
                if document == self.document
                    && let Some(mut image) = image
                {
                    layout.container = Rect {
                        x: 0.,
                        y: 0.,
                        width: self.viewport.width,
                        height: self.viewport.height,
                    };
                    image.rect = layout.container;
                    if let FragmentKind::Image(paint) = &mut image.kind {
                        paint.fit = crate::css::ObjectFit::Contain;
                    }
                    layout.background = crate::css::Color::BLACK;
                    layout.fragments = vec![image];
                    layout.viewport_scroll =
                        crate::layout::ViewportScroll::new(self.viewport.width);
                } else {
                    self.expanded_media = None;
                }
            }
            self.scroll_regions = layout.scroll_regions().collect();
            if let Some([left, top]) = page.scripts().take_viewport_scroll() {
                self.jump_left = Some(left);
                self.pending_jump = Some(Jump::Offset(top));
            }
            let offset = self.pending_jump.take().map(|jump| match jump {
                Jump::Anchor(id, delta, old) => layout
                    .fragments()
                    .find(|(_, f)| f.node == Some(id))
                    .map_or(old, |(rect, _)| (rect.y + delta).max(0.)),
                Jump::Top => 0.0,
                Jump::Offset(offset) => offset,
                Jump::Focus(node, scroll) => {
                    focus_rect(page, &layout, node).map_or(scroll, |rect| {
                        self.jump_left = reveal_left(rect, self.viewport_left, self.viewport.width);
                        if rect.y < scroll || rect.bottom() > scroll + self.viewport.height {
                            (rect.y - self.viewport.height / 4.).max(0.)
                        } else {
                            scroll
                        }
                    })
                }
                Jump::Fragment(fragment) => {
                    if let Some(rect) = anchor_rect(page, &layout, &fragment) {
                        self.jump_left = reveal_left(rect, self.viewport_left, self.viewport.width)
                            .or(self.jump_left);
                        rect.y
                    } else {
                        0.
                    }
                }
            });
            let position = layout.clamp_scroll(
                self.viewport,
                [
                    self.jump_left.unwrap_or(self.viewport_left),
                    offset.unwrap_or(self.viewport_offset),
                ],
            );
            [self.viewport_left, self.viewport_offset] = position;
            page.scripts().set_viewport_position(position);
            layout.position_viewport(self.viewport, position);
            let layout = Arc::new(layout);
            let frame = Frame::new(Arc::clone(&layout));
            page.prioritize_visible_frames(&layout, self.viewport, self.viewport_offset);
            page.prioritize_images(
                &self.network,
                Some(&layout),
                self.viewport,
                self.viewport_offset,
            );
            page.scripts()
                .sample_intersections(&layout, self.viewport, self.viewport_offset);
            self.find_clip = Rect {
                width: layout.content_width(),
                ..layout.container
            };
            if !self.find.query.is_empty() {
                self.find.refresh(&layout, self.find_clip, self.committed);
                self.find_update = Some(find::Update {
                    result: self.find.clone(),
                    reveal: false,
                });
            }
            self.layout_generation += 1;
            self.layout = Some(layout);
            Ok::<_, crate::raster::RasterError>((frame, offset))
        })();
        // A costly layout must leave time for queued timers and resource
        // callbacks before another full reflow. Never sleep the tab thread.
        let elapsed = started.elapsed();
        let next = (started + Duration::from_millis(17))
            .max(Instant::now() + (elapsed / 4).min(Duration::from_millis(50)));
        self.next_layout = Some(next);
        if let Some(deadline) = &mut self.script_redraw {
            *deadline = (*deadline).max(next);
        }
        crate::console_log::event(
            "render",
            format_args!(
                "version={} done={done} ok={} {}ms",
                self.version,
                frame.is_ok(),
                started.elapsed().as_millis()
            ),
        );
        match frame {
            Ok((frame, offset)) => {
                self.motion_changed();
                self.emit(Some(frame), offset, done);
            }
            Err(error) => {
                self.status = error.to_string();
                self.emit(None, None, done);
            }
        }
    }

    fn print_pdf(&mut self) {
        let Some(page) = &mut self.page else { return };
        page.load_deferred_images_for_print(&self.network, &self.background_cancel);
        let render = || {
            let mut measurer = RasterMeasurer::new()?;
            let layout = page.layout(
                Viewport {
                    width: 718.0,
                    height: 1048.0,
                },
                &mut measurer,
            );
            crate::raster::page_pdf(&layout)
        };
        match render() {
            Ok(bytes) => self.download = Some(Download::from_bytes("page.pdf".into(), bytes)),
            Err(error) => self.status = error.to_string(),
        }
        self.emit(None, None, false);
    }

    fn find_text(&mut self, query: String, direction: find::Direction) {
        if query != self.find.query {
            self.find = find::Result {
                query,
                ..Default::default()
            };
            if let Some(layout) = &self.layout {
                self.find.refresh(layout, self.find_clip, true);
            }
        }
        self.find.select(direction);
        self.find_update = Some(find::Update {
            result: self.find.clone(),
            reveal: true,
        });
        self.emit(None, None, false);
    }

    fn emit(&mut self, frame: Option<Frame>, mut jump: Option<f64>, done: bool) {
        let validation_message = self
            .page
            .as_mut()
            .and_then(|page| page.scripts().take_validation_message())
            .and_then(|(id, message)| {
                self.status = message.clone();
                let (rect, _) = self.layout.as_ref()?.box_data(id)?;
                self.jump_left =
                    reveal_left(rect, self.viewport_left, self.viewport.width).or(self.jump_left);
                if rect.y < self.viewport_offset
                    || rect.bottom() > self.viewport_offset + self.viewport.height
                {
                    jump = Some((rect.y - self.viewport.height / 4.0).max(0.0));
                }
                if let Some(page) = &self.page {
                    if page.editable_value(id).is_some()
                        || forms::is_html(page.document().node(id), "select")
                    {
                        self.editing = Some((id, false));
                    }
                }
                Some((rect, message))
            });
        self.loading &= !done;
        self.sync_editing();
        if let Some(frame) = &frame {
            self.last_image_frame = Some(frame.time());
            if self.refresh_period.is_none() {
                self.layout_trim_at = Some(Instant::now() + Self::HIDDEN_LAYOUT_IDLE);
            }
        }
        // Repaints of an unchanged layout keep its regions.
        let scroll_regions = frame.as_ref().map(|_| {
            if self
                .frame_regions
                .as_ref()
                .is_none_or(|(generation, _)| *generation != self.layout_generation)
            {
                let regions = frame_scroll_regions(&self.layout);
                self.frame_regions = Some((self.layout_generation, regions));
            }
            self.frame_regions.as_ref().unwrap().1.clone()
        });
        let _ = self.sender.send(View {
            diagnostics: crate::diagnostics::drain(),
            translated: self
                .page
                .as_ref()
                .is_some_and(|p| !p.document().translations.is_empty()),
            agent: self.agent_signal.take(),
            extension_permission: self.extension_permission.take(),
            file_picker: self.file_picker.take(),
            document_id: self.document,
            site_permission_requests: self.page.as_mut().map_or_else(Vec::new, |page| {
                page.scripts().take_site_permission_requests()
            }),
            rtc_requests: self.page.as_mut().map_or_else(Vec::new, |page| {
                // At most 4 bounded requests per IPC view; never drain an
                // arbitrary page queue into a single worker message.
                std::iter::from_fn(|| page.scripts().take_rtc_request().ok().flatten())
                    .take(4)
                    .collect()
            }),
            validation_message,
            version: self.version,
            url: self.address.clone(),
            title: self
                .page
                .as_ref()
                .map_or_else(|| "Hayate".to_owned(), Page::title),
            tab_icon: self.page.as_ref().and_then(Page::tab_icon),
            settings_changed: self.page.as_ref().is_some_and(Page::settings_changed),
            settings_dialog_open: self
                .page
                .as_ref()
                .is_some_and(Page::settings_discards_dialog_open),
            status: self.status.clone(),
            back: self.current > 0,
            forward: self.current + 1 < self.history.len(),
            layout_generation: self.layout_generation,
            page_height: frame.as_ref().map(Frame::height),
            page_width: self
                .layout
                .as_ref()
                .map_or(0., |layout| layout.content_width()),
            user_scroll: self
                .layout
                .as_ref()
                .map_or([true; 2], |layout| layout.viewport_scroll.user),
            jump_left: self.jump_left.take(),
            viewport: self.viewport,
            page_background: frame.as_ref().map(Frame::background),
            frame,
            retains_layout: self.layout.is_some(),
            expanded_media: self.expanded_media.is_some(),
            zoom: self.zoom,
            jump,
            scroll_delta: std::mem::take(&mut self.scroll_delta),
            scroll_regions,
            autoscroll: std::mem::take(&mut self.autoscroll),
            data_cleared: self.data_cleared.take(),
            discard_ready: self.discard_ready.take(),
            connection_security: self
                .page
                .as_ref()
                .filter(|page| page.url().as_str() == self.address)
                .map_or(ConnectionSecurity::Unconfirmed, |page| {
                    match page.url().scheme() {
                        "https" if page.status().is_some() => ConnectionSecurity::Encrypted,
                        "http" if page.status().is_some() => ConnectionSecurity::Unencrypted,
                        "hayate" => ConnectionSecurity::Internal,
                        _ => ConnectionSecurity::Unconfirmed,
                    }
                }),
            done,
            loading: self.loading,
            focus_chrome: std::mem::take(&mut self.focus_chrome),
            editor: self.editing.and_then(|(id, _)| {
                let page = self.page.as_ref()?;
                let (mut rect, paint) = self.layout.as_ref()?.box_data(id)?;
                let doc = page.document();
                let kind = if forms::is_html(doc.node(id), "select") {
                    let options = forms::select_options(doc, id);
                    let active = page.forms().selection(doc, id, &options);
                    let multiple = doc.node(id).attribute("multiple").is_some();
                    let options = options
                        .into_iter()
                        .filter(|&option| !forms::option_disabled(doc, option, id))
                        .map(|option| (option, forms::option_label(doc, option)))
                        .collect::<Vec<_>>();
                    if options.is_empty() {
                        return None;
                    }
                    EditorKind::Dropdown {
                        options,
                        active,
                        multiple,
                    }
                } else {
                    let (value, kind) = page.editable_value(id)?;
                    let [top, right, bottom, left] = std::array::from_fn::<_, 4, _>(|side| {
                        paint.border_width[side] + paint.padding[side]
                    });
                    rect.x += left;
                    rect.y += top;
                    rect.width = (rect.width - left - right).max(1.0);
                    rect.height = (rect.height - top - bottom).max(1.0);
                    if kind == Input::Textarea {
                        EditorKind::Textarea(value)
                    } else {
                        EditorKind::Entry {
                            value,
                            password: kind == Input::Password,
                        }
                    }
                };
                let alignment = paint.text_alignment;
                let credential_field = CredentialField::at(doc, id);
                let credential_has_login = credential_field == Some(CredentialField::Password)
                    && paired_login(doc, id).is_some();
                Some(Editor {
                    id,
                    rect,
                    kind,
                    alignment,
                    credential_field,
                    credential_has_login,
                })
            }),
            hovered_link: self.hovered_link.clone(),
            cursor: self.cursor.clone(),
            visit: std::mem::take(&mut self.visit),
            committed: std::mem::take(&mut self.committed),
            show_home_sites: self.page.as_ref().is_some_and(Page::shows_home_sites),
            home: self
                .page
                .as_ref()
                .is_some_and(|page| page.url().as_str() == "hayate:home"),
            find: self.find_update.take(),
            download: self.download.take(),
            new_tab: self.new_tab.take(),
            selection: self.selection_update.take(),
            clipboard: self.clipboard.take(),
            page_source: self.page_source.take(),
            inspection: self.inspection.take(),
            clipboard_image: self.clipboard_image.take(),
            context_menu: self.context_menu.take(),
            drag_target: self.drag_target.take(),
        });
    }
}

fn paired_login(doc: &crate::html::Document, id: NodeId) -> Option<NodeId> {
    let form = forms::owner(doc, id)?;
    let mut fields = doc.walk(crate::html::Document::ROOT).filter(|&(node, _)| {
        node != id
            && forms::owner(doc, node) == Some(form)
            && CredentialField::at(doc, node) == Some(CredentialField::Login)
    });
    let (login, _) = fields.next()?;
    fields.next().is_none().then_some(login)
}

fn can_fill_credential(
    doc: &crate::html::Document,
    source: &Url,
    id: NodeId,
    origin: &str,
    field: CredentialField,
) -> bool {
    use super::password_vault::https_origin;
    use crate::browser::{document_base, resource_address};

    if https_origin(source.as_str()).as_deref() != Some(origin)
        || !doc
            .walk(crate::html::Document::ROOT)
            .any(|(node, _)| node == id)
        || !CredentialField::at(doc, id).is_some_and(|kind| kind.accepts(field))
    {
        return false;
    }
    let Some(form) = forms::owner(doc, id) else {
        return true;
    };
    let base = document_base(doc, source);
    let same_site = |action: Option<&str>| {
        action
            .filter(|value| !value.trim().is_empty())
            .is_none_or(|action| {
                resource_address(&base, action)
                    .and_then(|url| https_origin(url.as_str()))
                    .as_deref()
                    == Some(origin)
            })
    };
    same_site(doc.node(form).attribute("action"))
        && doc
            .walk(crate::html::Document::ROOT)
            .all(|(node, element)| {
                !forms::is_submitter(doc, node)
                    || forms::owner(doc, node) != Some(form)
                    || same_site(element.attribute("formaction"))
            })
}

fn frame_scroll_regions(layout: &Option<Arc<LayoutPage>>) -> Vec<(Rect, [bool; 2])> {
    layout
        .as_ref()
        .map_or_else(Vec::new, |layout| layout.scroll_areas())
}

fn page_status(page: &Page) -> String {
    page.status()
        .filter(|status| *status >= 400)
        .map(|status| format!("HTTP {status}"))
        .unwrap_or_default()
}

fn pointer_at(
    page: &Page,
    layout: &LayoutPage,
    point: (f64, f64),
) -> (Option<String>, Option<String>) {
    let Some((node, fragment)) = layout.content_at(point.0, point.1) else {
        return (None, None);
    };
    let document = page.document();
    let link = page.link(node).map(|url| url.to_string());
    let cursor = if fragment.cursor != Cursor::Auto {
        Some(fragment.cursor.as_css())
    } else if std::iter::once(node)
        .chain(forms::ancestors(document, node))
        .any(|id| {
            let element = document.node(id);
            matches!(
                forms::input(element),
                Some(Input::Text | Input::Password | Input::Textarea)
            ) && element.attribute("readonly").is_none()
                && !forms::disabled(document, id)
        })
    {
        Some("text")
    } else if link.is_some()
        || std::iter::once(node)
            .chain(forms::ancestors(document, node))
            .any(|id| {
                let element = document.node(id);
                !forms::disabled(document, id)
                    && element.attribute("aria-disabled") != Some("true")
                    && (element.attribute("onclick").is_some()
                        || page.has_click_handler(id)
                        || element.attribute("role").is_some_and(|role| {
                            matches!(role, "button" | "link" | "checkbox" | "radio" | "tab")
                        })
                        || forms::input(element).is_some()
                        || forms::is_html(element, "button")
                        || forms::is_html(element, "summary")
                        || forms::is_html(element, "label")
                            && forms::label_control(document, id).is_some())
            })
    {
        Some("pointer")
    } else if matches!(&fragment.kind, FragmentKind::Text(text) if text.selectable) {
        Some("text")
    } else {
        None
    };
    (link, cursor.map(str::to_owned))
}

fn same_document(a: &Url, b: &Url) -> bool {
    a[..url::Position::AfterQuery] == b[..url::Position::AfterQuery]
}

#[cfg(test)]
#[test]
fn credentials_can_be_filled_into_matching_https_login_controls() {
    let doc = crate::html::parse(
        r#"
        <form action="/login">
          <input id="login" autocomplete="username">
          <input id="password" type="password">
        </form>
        <form action="/next"><input id="first" type="email"></form>
        <form action="/verify"><input id="second" type="password"></form>
        <form action="/safe">
          <input id="unsafe" type="password">
          <button formaction="https://other.example/log">Continue</button>
        </form>
        <input id="otp" autocomplete="one-time-code">
    "#,
    );
    let site = "https://vault.example";
    let source = Url::parse(site).unwrap();
    let id = |name| doc.element_by_id(name).unwrap();
    assert_eq!(paired_login(&doc, id("password")), Some(id("login")));
    assert_eq!(paired_login(&doc, id("second")), None);
    assert!(can_fill_credential(
        &doc,
        &source,
        id("first"),
        site,
        CredentialField::Login
    ));
    assert!(can_fill_credential(
        &doc,
        &source,
        id("second"),
        site,
        CredentialField::Password
    ));
    assert!(!can_fill_credential(
        &doc,
        &source,
        id("unsafe"),
        site,
        CredentialField::Password
    ));
    assert!(!can_fill_credential(
        &doc,
        &source,
        id("otp"),
        site,
        CredentialField::Login
    ));
    assert!(!can_fill_credential(
        &doc,
        &source,
        id("password"),
        "https://other.example",
        CredentialField::Password
    ));
}

#[cfg(test)]
mod history_tests {
    use super::*;
    use crate::js::Value;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    // A page whose moving parts start 3,000 pixels below the top.
    fn moving_page(style: &str, body: &str) -> Session {
        crate::fonts::initialize();
        let (sender, _) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        session.viewport = Viewport {
            width: 360.,
            height: 240.,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let html = format!(
            "<!doctype html><style>body{{margin:0}}@keyframes pulse{{from{{opacity:.2}}to{{opacity:1}}}}@keyframes slide{{from{{transform:translateX(-900px)}}to{{transform:translateX(0px)}}}}{style}</style><div style='height:3000px'></div>{body}<div style='height:3000px'></div>"
        );
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.read(&mut [0; 4096]).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                html.len()
            )
            .unwrap();
        });
        session.handle(Command::RefreshPeriod(16_667));
        session.navigate(Action::Address(origin, None), 0., &AtomicBool::new(false));
        server.join().unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while session.page.as_ref().unwrap().has_pending_images() {
            session.poll_scripts();
            assert!(Instant::now() < until, "images did not load");
            std::thread::sleep(Duration::from_millis(2));
        }
        session.render(None, true);
        session
    }

    fn scroll_to(session: &mut Session, top: f64) {
        session.handle(Command::ViewportOffset {
            position: [0., top],
            version: session.version,
            document: session.document,
        });
        assert_eq!(session.viewport_offset, top);
    }

    const PULSE: &str = ".p::before{content:'';display:block;width:40px;height:40px;background:#f00;animation:pulse 1s infinite}";
    const GIF: &str = "data:image/gif;base64,R0lGODlhAQABAIAAAP8AAAAA/yH/C05FVFNDQVBFMi4wAwEAAAAh+QQACgAAACwAAAAAAQABAAACAkQBACH5BAAKAAAALAAAAAABAAEAAAICTAEAOw==";

    #[test]
    fn decoration_clock_tracks_refresh_and_stops_when_hidden() {
        let mut session = moving_page(PULSE, "<div class=p></div>");
        scroll_to(&mut session, 2_900.);
        let last = session.last_image_frame.unwrap();
        for micros in [16_667, 8_333] {
            session.handle(Command::RefreshPeriod(micros));
            assert_eq!(
                session.motion_deadline(),
                Some(last + Duration::from_micros(micros))
            );
        }
        session.handle(Command::RefreshPeriod(0));
        assert_eq!(session.motion_deadline(), None);
    }

    #[test]
    fn only_visible_animations_request_frames() {
        let image = format!("<img width=40 height=40 style='display:block' src='{GIF}'>");
        let background = format!("<div style='height:40px;background-image:url({GIF})'></div>");
        let slide = PULSE.replace("pulse", "slide");
        for (name, style, body) in [
            ("pseudo-element", PULSE, "<div class=p></div>"),
            ("moving into view", slide.as_str(), "<div class=p></div>"),
            ("image", "", image.as_str()),
            ("background", "", background.as_str()),
        ] {
            let mut session = moving_page(style, body);
            assert!(session.has_motion, "{name}");
            assert_eq!(session.motion_deadline(), None, "{name} below the view");
            scroll_to(&mut session, 2_900.);
            assert!(session.motion_deadline().is_some(), "{name} in view");
            scroll_to(&mut session, 5_000.);
            assert_eq!(session.motion_deadline(), None, "{name} above the view");
        }
    }

    #[test]
    fn animations_that_paint_nothing_do_not_request_frames() {
        let clipped = format!(
            "<div style='height:20px;overflow:hidden'><div style='height:60px'></div><img width=40 height=40 src='{GIF}'></div>"
        );
        let hidden = format!("<img width=40 height=40 style='visibility:hidden' src='{GIF}'>");
        let transparent = format!("<img width=40 height=40 style='opacity:0' src='{GIF}'>");
        let parent = "<div style='opacity:0'><div class=p></div></div>";
        let empty = PULSE.replace("background:#f00;", "");
        for (style, body) in [
            ("", clipped.as_str()),
            ("", hidden.as_str()),
            ("", transparent.as_str()),
            (PULSE, parent),
            (empty.as_str(), "<div class=p></div>"),
        ] {
            let mut session = moving_page(style, body);
            assert!(session.has_motion, "{body}");
            scroll_to(&mut session, 2_900.);
            assert_eq!(session.motion_deadline(), None, "{body}");
        }
    }

    #[test]
    fn console_inspects_live_page_and_rejects_stale_requests() {
        crate::fonts::initialize();
        let (sender, views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        let mut page = session
            .network
            .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
            .unwrap();
        page.scripts()
            .evaluate(r#"document.body.innerHTML = '<div id="probe" style="padding:7px;background:#123456">live</div>'"#)
            .unwrap();
        session.page = Some(page);
        session.handle(Command::RefreshPeriod(16_667));
        let inspect = |version| Command::Inspect {
            version,
            serial: 42,
            selector: "#probe".into(),
        };
        session.handle(inspect(session.version + 1));
        assert!(views.try_iter().all(|view| view.inspection.is_none()));
        session.handle(inspect(session.version));
        let (serial, text) = views.try_iter().find_map(|view| view.inspection).unwrap();
        assert_eq!(serial, 42);
        assert!(
            text.contains("live") && text.contains("#123456ff"),
            "{text}"
        );
        assert!(text.contains("padding: [7.0"), "{text}");
    }

    #[test]
    fn hidden_layout_can_be_rebuilt_from_the_same_live_page() {
        crate::fonts::initialize();
        let (sender, views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        session.page = Some(
            session
                .network
                .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
                .unwrap(),
        );
        session.handle(Command::RefreshPeriod(16_667));
        let first = views.try_iter().last().unwrap();
        assert!(first.retains_layout && first.frame.is_some());
        drop(first);

        session.handle(Command::RefreshPeriod(0));
        session.layout_trim_at = Some(Instant::now());
        session.trim_idle_layout();
        let hidden = views.try_iter().last().unwrap();
        assert!(!hidden.retains_layout && hidden.frame.is_none());
        assert!(session.layout.is_none());
        session
            .page
            .as_mut()
            .unwrap()
            .scripts()
            .evaluate(
                "document.body.innerHTML = '<p>Alive while hidden</p>'; globalThis.kept = 17;",
            )
            .unwrap();

        session.handle(Command::Resume);
        let resumed = views.try_iter().last().unwrap();
        assert!(resumed.retains_layout && resumed.frame.is_some());
        assert!(resumed.layout_generation > hidden.layout_generation);
        assert_eq!(resumed.document_id, hidden.document_id);
        assert_eq!(
            session
                .page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate("kept")
                .unwrap(),
            Value::Number(17.0),
        );
        assert!(session.layout.as_ref().unwrap().fragments().any(|(_, fragment)| {
            matches!(&fragment.kind, FragmentKind::Text(text) if text.text.contains("Alive"))
        }));
    }

    #[test]
    fn textarea_enter_allows_pages_to_submit_and_keeps_the_default_line_break() {
        let (sender, _views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        let cancel = AtomicBool::new(false);
        session.page = Some(
            session
                .network
                .load(Url::parse("hayate:home").unwrap(), &cancel)
                .unwrap(),
        );
        let page = session.page.as_mut().unwrap();
        page.scripts().evaluate(r#"
            document.body.innerHTML = '<form id=f><textarea id=question></textarea><button>Send</button></form>';
            const field = document.querySelector('#question');
            field.closest('form').addEventListener('submit', event => {
                event.preventDefault();
                document.title = 'Sent';
            });
            field.addEventListener('keydown', event => {
                if (event instanceof KeyboardEvent && event.key === 'Enter' && event.which === 13
                    && event.isTrusted && !event.shiftKey) {
                    event.preventDefault();
                    field.form.requestSubmit();
                }
            });
        "#).unwrap();
        let id = page.document().element_by_id("question").unwrap();
        session.editing = Some((id, false));
        session.commit(id, EnterKey::default(), 0.0, &cancel);
        assert_eq!(session.page.as_ref().unwrap().title(), "Sent");
        assert_eq!(
            session.page.as_ref().unwrap().editable_value(id).unwrap().0,
            ""
        );
        session.commit(
            id,
            EnterKey {
                shift: true,
                ..EnterKey::default()
            },
            0.0,
            &cancel,
        );
        assert_eq!(
            session.page.as_ref().unwrap().editable_value(id).unwrap().0,
            "\n"
        );
    }

    #[test]
    fn busy_page_accepts_scroll_click_history_and_reload() {
        crate::fonts::initialize();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let (actions, views) = start(Network::default().with_interactive_loading(), 100).unwrap();
        let navigate = |action, version| {
            actions
                .send(Command::Navigate {
                    action,
                    version,
                    scroll: 0.0,
                    cancel: Arc::default(),
                })
                .unwrap();
        };
        let serve = |path: &str, html: &str| {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                assert!(Instant::now() < deadline, "waiting for {path}");
                let Ok((mut socket, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut line = String::new();
                BufReader::new(&socket).read_line(&mut line).unwrap();
                if !line.starts_with(&format!("GET {path} ")) {
                    continue;
                }
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).unwrap();
                break;
            }
        };
        let wait = |predicate: &dyn Fn(&View) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let view = views
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap();
                if predicate(&view) {
                    return view;
                }
            }
        };
        navigate(Action::Address(origin.clone(), None), 1);
        serve(
            "/",
            r##"<!doctype html><style>body{margin:0}a{display:block;height:40px}</style>
                <a href="#target">jump</a><div style="height:900px"></div><p id="target">target</p>
                <script>
                function nestedWork() {
                    var until = Date.now() + 450;
                    while (Date.now() < until) {}
                }
                function busy() {
                    fetch('/busy1');
                    document.title = 'started';
                    nestedWork();
                    document.title = 'finished';
                    Promise.resolve().then(function() { document.title = 'checkpoint'; });
                }
                setTimeout(busy, 100);
                setTimeout(function() {
                    fetch('/runaway');
                    while (true) {}
                }, 1200);</script>"##,
        );
        let document = wait(&|v| v.version == 1 && v.committed).document_id;
        serve("/busy1", "");
        let started = Instant::now();
        actions
            .send(Command::Scroll {
                document,
                version: 1,
                x: 4.0,
                y: 8.0,
                delta: [0.0, 40.0],
            })
            .unwrap();
        let scrolled = wait(&|v| v.scroll_delta == [0., 40.0]);
        eprintln!(
            "scroll reply after {:?}, title {:?}",
            started.elapsed(),
            scrolled.title
        );
        assert_eq!(scrolled.title, "checkpoint");
        actions
            .send(Command::Click {
                document,
                version: 2,
                x: 4.0,
                y: 8.0,
                input: PointerClick::default(),
                scroll: 0.0,
                cancel: Arc::default(),
            })
            .unwrap();
        assert!(wait(&|v| v.version == 2 && v.done).url.ends_with("#target"));
        navigate(Action::Back, 3);
        assert_eq!(
            wait(&|v| v.version == 3 && v.done).url,
            format!("{origin}/")
        );
        navigate(Action::Forward, 4);
        assert!(wait(&|v| v.version == 4 && v.done).url.ends_with("#target"));
        serve("/runaway", "");
        navigate(Action::Reload, 5);
        serve("/", "<title>reloaded</title>");
        assert_eq!(wait(&|v| v.version == 5 && v.committed).title, "reloaded");
    }

    #[test]
    fn repeated_history_commands_advance_past_a_cancelled_load() {
        let (sender, _views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        let cancel = AtomicBool::new(false);
        for url in ["hayate:home", "hayate:settings", "hayate:apps"] {
            session.navigate(Action::Address(url.into(), None), 0.0, &cancel);
        }
        assert_eq!(session.current, 2);
        for (action, second, expected) in [
            (Action::Back, Action::Back, 0),
            (Action::Forward, Action::Forward, 2),
            (Action::Back, Action::Forward, 2),
        ] {
            session.handle(Command::Navigate {
                action,
                version: 5,
                scroll: 0.0,
                cancel: Arc::new(AtomicBool::new(true)),
            });
            session.navigate(second, 0.0, &cancel);
            assert_eq!(session.current, expected);
            assert_eq!(session.history.len(), 3);
        }
    }

    #[test]
    fn replacing_a_stalled_navigation_does_not_wait_for_the_server() {
        crate::fonts::initialize();
        for headers in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let (actions, views) =
                start(Network::default().with_interactive_loading(), 100).unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            actions
                .send(Command::Navigate {
                    action: Action::Address(origin, None),
                    version: 1,
                    scroll: 0.0,
                    cancel: cancel.clone(),
                })
                .unwrap();
            let (mut stream, _) = listener.accept().unwrap();
            stream.read(&mut [0; 4096]).unwrap();
            if headers {
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1000\r\n\r\n<p>"
                )
                .unwrap();
                std::thread::sleep(Duration::from_millis(50));
            }
            let start = Instant::now();
            cancel.store(true, Ordering::Relaxed);
            actions
                .send(Command::Navigate {
                    action: Action::Address("hayate:home".into(), None),
                    version: 2,
                    scroll: 0.0,
                    cancel: Arc::default(),
                })
                .unwrap();
            loop {
                let view = views.recv_timeout(Duration::from_secs(2)).unwrap();
                if view.committed {
                    assert_eq!(view.version, 2);
                    assert!(view.home);
                    eprintln!("new page committed in {:?}", start.elapsed());
                    break;
                }
            }
        }
    }

    #[test]
    fn another_link_on_the_visible_page_can_replace_a_pending_navigation() {
        crate::fonts::initialize();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (actions, views) = start(Network::default().with_interactive_loading(), 100).unwrap();
        actions
            .send(Command::Navigate {
                action: Action::Address(origin.clone(), None),
                version: 1,
                scroll: 0.0,
                cancel: Arc::default(),
            })
            .unwrap();
        let (mut page, _) = listener.accept().unwrap();
        page.read(&mut [0; 4096]).unwrap();
        let html = r##"<!doctype html><style>body{margin:0}a{display:block;height:40px}</style><a href="/slow">slow</a><a href="#target">jump</a><div style="height:900px"></div><p id="target">target</p>"##;
        write!(page,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",html.len()).unwrap();
        let next_view = || views.recv_timeout(Duration::from_secs(3)).unwrap();
        let document = loop {
            let view = next_view();
            if view.committed {
                break view.document_id;
            }
        };
        let click = |version, y, cancel| {
            actions
                .send(Command::Click {
                    document,
                    version,
                    x: 4.0,
                    y,
                    input: PointerClick::default(),
                    scroll: 0.0,
                    cancel,
                })
                .unwrap()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        click(2, 8.0, cancel.clone());
        loop {
            let view = next_view();
            if view.version == 2 {
                assert!(view.loading && view.url.ends_with("/slow"));
                break;
            }
        }
        cancel.store(true, Ordering::Relaxed);
        click(3, 48.0, Arc::default());
        loop {
            let view = next_view();
            if view.version == 3 && view.done {
                assert_eq!(view.document_id, document);
                assert_eq!(view.url, format!("{origin}/#target"));
                assert!(view.jump.unwrap() >= 900.0);
                break;
            }
        }
    }

    #[test]
    fn stale_scroll_and_click_do_not_reach_the_next_document() {
        let (sender, views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        session.navigate(
            Action::Address("hayate:home".into(), None),
            0.0,
            &AtomicBool::new(false),
        );
        views.try_iter().for_each(drop);
        let document = session.document - 1;
        let version = session.version;
        session.handle(Command::ViewportOffset {
            position: [150., 500.],
            document,
            version,
        });
        session.handle(Command::Scroll {
            x: 0.0,
            y: 0.0,
            delta: [0.0, 40.0],
            document,
            version,
        });
        assert_eq!(session.viewport_offset, 0.0);
        assert!(views.try_recv().is_err());
        session.handle(Command::Click {
            document,
            version: version + 1,
            x: 4.0,
            y: 8.0,
            input: PointerClick::default(),
            scroll: 500.0,
            cancel: Arc::default(),
        });
        let view = views.recv().unwrap();
        assert!(view.committed && view.done);
        assert_eq!(view.jump, Some(0.0));
        assert_eq!(view.version, version + 1);
    }

    #[test]
    fn rtc_events_follow_live_document_across_click_version_not_navigation() {
        let net = Network::default();
        let (tx, _rx) = mpsc::channel();
        let mut session = Session::new(tx, net.clone(), 100);
        session.page = Some(
            net.load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
                .unwrap(),
        );
        let doc = session.document;
        let p = session.page.as_mut().unwrap().scripts();
        p.enable_rtc_data_bridge().unwrap();
        p.evaluate("document.body.innerHTML='<div>stay</div>';const pc=new RTCPeerConnection();let trackCount=0;pc.ontrack=()=>{trackCount++;};").unwrap();
        session.handle(Command::Click {
            document: doc,
            x: 0.0,
            y: 0.0,
            input: PointerClick::default(),
            version: 42,
            scroll: 0.0,
            cancel: Arc::default(),
        });
        assert_eq!(session.version, 42);
        assert_eq!(session.document, doc);
        session.handle(Command::RtcEvent {
            version: 1,
            document: doc,
            json: r#"{"peer":1,"id":0,"kind":"remoteTrack","value":"camera"}"#.into(),
        });
        session.handle(Command::RtcEvent {
            version: 42,
            document: doc.wrapping_add(1),
            json: r#"{"peer":1,"id":0,"kind":"remoteTrack","value":"microphone"}"#.into(),
        });
        assert_eq!(
            session
                .page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate("trackCount")
                .unwrap(),
            Value::Number(1.0)
        );
    }
    #[test]
    fn forms_picker_cancel_read_failure_and_stale_reply_preserve_existing_files() {
        let network = Network::default();
        let (sender, _) = mpsc::channel();
        let mut session = Session::new(sender, network.clone(), 100);
        session.page = Some(
            network
                .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
                .unwrap(),
        );
        let page = session.page.as_mut().unwrap();
        page.scripts()
            .evaluate("document.body.innerHTML = '<input id=upload type=file>';")
            .unwrap();
        let id = page.document().element_by_id("upload").unwrap();
        page.scripts()
            .select_files(
                id,
                vec![forms::SelectedFile {
                    name: "saved.txt".into(),
                    mime: "text/plain".into(),
                    modified: 0,
                    bytes: b"saved".to_vec().into(),
                }],
            )
            .unwrap();
        page.scripts().evaluate("let events = 0; const input = document.querySelector('#upload'); input.onchange = () => events++;").unwrap();
        session.version = 4;
        session.pending_file_picker = Some(id);
        session.handle(Command::SelectFiles {
            id,
            version: 4,
            files: None,
            error: None,
        });
        assert_eq!(session.pending_file_picker, None);
        session.pending_file_picker = Some(id);
        session.handle(Command::SelectFiles {
            id,
            version: 3,
            files: Some(Vec::new()),
            error: None,
        });
        assert_eq!(session.pending_file_picker, Some(id));
        session.handle(Command::SelectFiles {
            id,
            version: 4,
            files: None,
            error: Some("ファイルの上限を超えています。".into()),
        });
        assert_eq!(session.pending_file_picker, None);
        assert_eq!(session.page.as_mut().unwrap().scripts().evaluate("input.files.length === 1 && input.files[0].name === 'saved.txt' && events === 0").unwrap(), Value::Boolean(true));
    }

    #[test]
    fn discard_protects_input_unload_handlers_and_embedded_active_content() {
        let network = Network::default();
        let (sender, _) = mpsc::channel();
        let mut session = Session::new(sender, network.clone(), 100);
        let home = || {
            network
                .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
                .unwrap()
        };
        session.page = Some(home());
        assert!(session.can_discard(), "a clean idle page is eligible");
        session.loading = true;
        assert!(!session.can_discard());
        session.loading = false;
        session
            .page
            .as_mut()
            .unwrap()
            .scripts()
            .evaluate("document.querySelector('input').value = 'unfinished work'")
            .unwrap();
        assert!(!session.can_discard(), "entered input must survive");
        session.page = Some(home());
        session
            .page
            .as_mut()
            .unwrap()
            .scripts()
            .evaluate("addEventListener('beforeunload', () => {})")
            .unwrap();
        assert!(!session.can_discard(), "unload protection must survive");
        for tag in ["iframe", "audio", "video"] {
            session.page = Some(home());
            session
                .page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate(&format!(
                    "document.body.appendChild(document.createElement('{tag}'))"
                ))
                .unwrap();
            assert!(!session.can_discard(), "{tag} must remain live");
        }
        session.page = Some(home());
        session
            .page
            .as_mut()
            .unwrap()
            .scripts()
            .evaluate("document.body.setAttribute('contenteditable','true')")
            .unwrap();
        assert!(!session.can_discard());
    }

    #[test]
    fn flight_offline_retry_and_settings() {
        crate::fonts::initialize();
        let (sender, _views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        let cancel = AtomicBool::new(false);
        session.navigate(
            Action::Address("hayate:settings?section=games".into(), None),
            0.,
            &cancel,
        );
        let settings = session.page.as_ref().unwrap();
        assert!(
            settings
                .document()
                .element_by_id("setting-group-flight")
                .is_some()
        );

        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target = format!("http://{}/?a=1&b=2", socket.local_addr().unwrap());
        drop(socket);
        session.navigate(Action::Address(target.clone(), None), 0., &cancel);
        let game = session.page.as_mut().unwrap();
        assert!(game.is_flight());
        assert_eq!(session.history[session.current].url.as_str(), target);
        assert_eq!(
            game.scripts()
                .evaluate("document.querySelector('aside a').getAttribute('href')")
                .unwrap(),
            Value::String(target.as_str().into())
        );
        let canvas = game.document().element_by_id("flight").unwrap();
        let (rect, _) = session
            .layout
            .as_ref()
            .unwrap()
            .fragments()
            .find(|(_, fragment)| fragment.node == Some(canvas))
            .unwrap();
        let point = (rect.x + 20., rect.y + 20.);
        session.begin_selection(point);
        assert!(session.page.as_ref().unwrap().next_timer_delay().is_some());
        session.extend_selection(point, true);
        session.handle(Command::RefreshPeriod(0));
        assert!(session.page.as_ref().unwrap().next_timer_delay().is_none());
        session.navigate(Action::Back, 0., &cancel);
        assert_eq!(session.address, "hayate:settings?section=games");
    }

    #[test]
    fn setup_pointer_drags_the_logo_and_width_slider() {
        crate::fonts::initialize();
        let network = Network::default();
        let (sender, _views) = mpsc::channel();
        let mut session = Session::new(sender, network.clone(), 100);
        let url = Url::parse("hayate:settings?setup=1").unwrap();
        session.page = Some(
            network
                .with_viewport(session.viewport)
                .load(url, &AtomicBool::new(false))
                .unwrap(),
        );
        session.render(None, true);
        let eval = |session: &mut Session, expr: &str| {
            session
                .page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate(expr)
                .unwrap()
        };
        let center = |session: &mut Session, selector: &str| {
            let point = |session: &mut Session, axis: &str, size: &str| {
                let expr = format!(
                    "(()=>{{const r=$('{selector}').getBoundingClientRect();return r.{axis}+r.{size}/2}})()"
                );
                let Value::Number(x) = eval(session, &expr) else {
                    panic!()
                };
                x
            };
            (
                point(session, "left", "width"),
                point(session, "top", "height"),
            )
        };
        // A splash must cover its click, not allocate a full-window bitmap.
        // Moving the canvas must also move its drawing origin back to the click.
        assert_eq!(
            eval(
                &mut session,
                r#"
                (()=>{
                    drops=[{x:220,y:180,start:performance.now()}];
                    positionWater();
                    ctx.fillRect(220,180,1,1);
                    const fits=!canvas.hidden && canvas.width<=128 && canvas.height<=128
                        && ctx.getImageData(42,42,1,1).data[3]>0;
                    drops=[];
                    draw();
                    return fits && canvas.hidden;
                })()
            "#
            ),
            Value::Boolean(true)
        );
        let origin = center(&mut session, ".mark");
        let end = (origin.0 + 125., origin.1 + 40.);
        session.begin_selection(origin);
        session.hover(Some(end));
        assert_eq!(
            eval(
                &mut session,
                "!cursor.hidden && $('.mark .bird').style.transform.includes('rotate')"
            ),
            Value::Boolean(true)
        );
        session.extend_selection(end, true);
        assert_eq!(
            eval(
                &mut session,
                "press===null && !$('.mark').classList.contains('dragging')"
            ),
            Value::Boolean(true)
        );
        eval(&mut session, "root.classList.add('still');go(5)");
        session.render(None, true);
        let middle = center(&mut session, "#horizontal_tab_width");
        session.begin_selection(middle);
        session.hover(Some((middle.0 + 500., middle.1)));
        session.extend_selection(middle, true);
        assert_eq!(
            eval(&mut session, "prefs.horizontal_tab_width"),
            Value::Number(420.0)
        );
        let scripts = session.page.as_mut().unwrap().scripts();
        assert!(scripts.errors().is_empty(), "{:?}", scripts.errors());
    }

    #[test]
    fn hovering_an_inline_link_keeps_the_other_link_selectors_valid() {
        crate::fonts::initialize();
        let network = Network::default();
        let (sender, _) = mpsc::channel();
        let mut session = Session::new(sender, network.clone(), 100);
        let mut page = network
            .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
            .unwrap();
        page.scripts()
            .evaluate(r##"document.body.innerHTML = '<style>.links a:link, .links a:visited, .links a:active {background:#dcdfe6;color:black} .links a:hover {background:black;color:#dcdfe6}</style><div class="links"><a id="link" href="https://example.test/">Manual link</a></div>'"##)
            .unwrap();
        network.refresh_assets(&mut page, &AtomicBool::new(false));
        session.page = Some(page);
        session.render(None, true);
        let paint = |session: &Session| {
            session
                .layout
                .as_ref()
                .unwrap()
                .fragments()
                .find_map(|(rect, fragment)| {
                    let crate::layout::FragmentKind::Box(paint) = &fragment.kind else {
                        return None;
                    };
                    paint.inline_box.then_some((rect, paint.background))
                })
                .unwrap()
        };
        let (rect, background) = paint(&session);
        assert_eq!(background, crate::css::Color(220, 223, 230, 255));
        session.hover(Some((rect.x + 2.0, rect.y + 2.0)));
        assert_eq!(
            session.hovered_link.as_deref(),
            Some("https://example.test/")
        );
        assert_eq!(paint(&session).1, background);
        session.begin_selection((rect.x + 1.0, rect.y + 2.0));
        assert!(matches!(
            session.selection_start,
            Some(SelectionStart::Point(_))
        ));
        session.extend_selection((rect.right() - 1.0, rect.y + 2.0), true);
        assert!(session.selected_text.contains("Manual"));
        assert!(session.hover_redraw.is_some());
        session.hover_redraw = Some(Instant::now());
        session.poll_scripts();
        assert_eq!(paint(&session).1, crate::css::Color::BLACK);
        session.hover(None);
        session.hover_redraw = Some(Instant::now());
        session.poll_scripts();
        assert_eq!(paint(&session).1, background);
    }

    #[test]
    fn viewport_scroll_keeps_tiles_hits_and_css_coordinates_in_sync() {
        crate::fonts::initialize();
        let (sender, views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        session.viewport = Viewport {
            width: 360.,
            height: 240.,
        };
        session.navigate(
            Action::Address("hayate:home".into(), None),
            0.,
            &AtomicBool::new(false),
        );
        let eval = |session: &mut Session, script: &str| {
            session
                .page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate(script)
                .unwrap()
        };
        eval(
            &mut session,
            r##"
            document.head.innerHTML = '<style>body{margin:0}main{width:980px;height:900px}a{display:block;width:60px;height:40px}#end{position:absolute;left:920px;top:860px;background:#008000}#pin{position:fixed;top:0;right:0;background:#ff0000}</style>';
            document.body.innerHTML = '<main><a id=end href="https://example.test/end"></a></main><a id=pin href="https://example.test/pin"></a>';
        "##,
        );
        session.render(None, true);
        let view = views.try_iter().last().unwrap();
        assert_eq!(view.page_width, 980.);
        assert_eq!(view.user_scroll, [true, true]);
        session.handle(Command::ViewportOffset {
            position: [1500., 1500.],
            version: session.version,
            document: session.document,
        });
        let position = [session.viewport_left, session.viewport_offset];
        assert_eq!(position, [620., 660.]);
        let frame = views.try_iter().last().unwrap().frame.unwrap();
        let tile = frame.tile_into(360, 240, 1., position, vec![]).unwrap();
        let pixel = |x: usize, y: usize| {
            let i = (360 * y + x) * 4;
            u32::from_ne_bytes(tile.pixels[i..i + 4].try_into().unwrap())
        };
        assert_eq!(pixel(330, 20), 0xffff0000);
        assert_eq!(pixel(330, 220), 0xff008000);
        for (y, name) in [(20., "pin"), (220., "end")] {
            session.hover(Some((position[0] + 330., position[1] + y)));
            assert_eq!(
                session.hovered_link,
                Some(format!("https://example.test/{name}"))
            );
        }
        assert_eq!(
            eval(
                &mut session,
                "[innerWidth, innerHeight,document.getElementById('pin').getBoundingClientRect().left,document.getElementById('pin').getBoundingClientRect().top,document.elementFromPoint(330,20).tagName].join()"
            ),
            crate::js::Value::String("360,240,300,0,A".into())
        );
        assert_eq!(
            eval(
                &mut session,
                "[scrollX,scrollY,document.elementFromPoint(330,20).id].join()"
            ),
            crate::js::Value::String("620,660,pin".into())
        );
        eval(&mut session, "window.scrollBy(-300, -100)");
        session.render(None, true);
        let view = views.try_iter().last().unwrap();
        assert_eq!((view.jump_left, view.jump), (Some(320.), Some(560.)));
        session.handle(Command::Resize {
            viewport: Viewport {
                width: 1280.,
                height: 960.,
            },
            zoom: 100,
            scroll: 560.,
        });
        assert_eq!([session.viewport_left, session.viewport_offset], [0., 0.]);
        assert_eq!(
            eval(&mut session, "scrollX + scrollY"),
            crate::js::Value::Number(0.)
        );
    }

    #[test]
    fn scroll_regions_follow_transformed_popups() {
        let document = crate::html::parse(
            "<!doctype html><style>body{margin:0}</style>
            <div style='position:absolute;left:0;top:0;transform:translate(100px,50px)'>
            <div style='width:200px;height:100px;overflow-y:auto'><div style='height:900px'></div></div></div>",
        );
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let viewport = crate::css::Viewport {
            width: 800.0,
            height: 600.0,
        };
        let layout = crate::layout::layout(&document, viewport, &mut measure);
        let area = Rect {
            x: 100.0,
            y: 50.0,
            width: 200.0,
            height: 100.0,
        };
        assert_eq!(
            frame_scroll_regions(&Some(Arc::new(layout))),
            [(area, [false, true])]
        );
    }

    #[test]
    fn scrolling_the_contents_panel_reveals_a_clickable_section_link() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() != 0 && line != "\r\n" {
                line.clear();
            }
            let html = r##"<!doctype html>
                <style>
                  body { margin: 0 }
                  nav { max-height: 40px; overflow: hidden auto }
                  nav a { display: block; height: 40px }
                  html { height: 100%; overflow-y: auto }
                  #spacer { height: 2400px }
                </style>
                <nav><a href="#top">ページ先頭</a><a href="#概要">概要</a></nav>
                <div id="spacer"></div><h2><span id="概要"></span>概要</h2>"##;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).unwrap();
        });
        crate::fonts::initialize();
        let (sender, views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        let cancel = AtomicBool::new(false);
        session.navigate(Action::Address(origin.clone(), None), 0.0, &cancel);
        assert_eq!(
            session.scroll_regions.len(),
            1,
            "only nav scrolls independently"
        );
        assert_eq!(frame_scroll_regions(&session.layout).len(), 1);
        session.hover(Some((4.0, 8.0)));
        assert_eq!(
            session.hovered_link.as_deref(),
            Some(format!("{origin}/#top").as_str())
        );
        session.scroll(4.0, 8.0, [0.0, 48.0]);
        assert_eq!(
            session.hovered_link.as_deref(),
            Some(format!("{origin}/#%E6%A6%82%E8%A6%81").as_str())
        );
        session.scroll(4.0, 8.0, [0.0, 48.0]);
        assert_eq!(views.try_iter().last().unwrap().scroll_delta, [0., 48.0]);
        session.click(4.0, 8.0, PointerClick::default(), 0.0, &cancel);
        assert_eq!(session.address, format!("{origin}/#%E6%A6%82%E8%A6%81"));
        assert!(views.try_iter().last().unwrap().jump.unwrap() >= 440.0);
        server.join().unwrap();
    }

    #[test]
    fn scripted_form_navigation_sends_one_request_with_the_expected_fields() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (requests, received) = mpsc::channel();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut stream = stream.unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let html = if request.starts_with("GET /start ") {
                    r#"<!doctype html>
                    <form id="form" action="/direct" method="post">
                        <input name="message" required>
                        <button id="send" name="choice" value="yes" formaction="/requested" formnovalidate>Send</button>
                    </form>
                    <script>
                        const form = document.getElementById("form");
                        const button = document.getElementById("send");
                        let count = 0;
                        form.addEventListener("submit", e => {
                            count++;
                            if (count === 1) e.preventDefault();
                            else form.querySelector("input").value = "from listener";
                        });
                    </script>"#
                } else {
                    "<!doctype html><title>Sent</title><p>Received</p>"
                };
                write!(stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()).unwrap();
                requests.send((request, body)).unwrap();
            }
        });

        crate::fonts::initialize();
        let (sender, _views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        let cancel = AtomicBool::new(false);
        let evaluate = |session: &mut Session, source| {
            session
                .page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate(source)
                .unwrap()
        };
        session.navigate(
            Action::Address(format!("{origin}/start"), None),
            0.0,
            &cancel,
        );
        assert!(
            received
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .0
                .starts_with("GET /start ")
        );
        let page = session.page.as_ref().unwrap();
        assert!(
            page.html_source_preview()
                .unwrap()
                .contains("<button id=\"send\"")
        );
        let (_, mut source) = page.save_html_source().unwrap().into_stream();
        let mut saved = String::new();
        source.read_to_string(&mut saved).unwrap();
        assert!(saved.contains("<script>"));
        evaluate(
            &mut session,
            "form.requestSubmit(); form.requestSubmit(button);",
        );
        assert_eq!(evaluate(&mut session, "count"), Value::Number(1.0));
        session.poll_scripts();
        assert!(received.try_recv().is_err());

        evaluate(
            &mut session,
            "form.requestSubmit(button); form.querySelector('input').value = 'changed afterward';",
        );
        assert_eq!(evaluate(&mut session, "count"), Value::Number(2.0));
        session.poll_scripts();
        let (request, body) = received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(request.starts_with("POST /requested "));
        assert_eq!(body, b"message=from+listener&choice=yes");
        session.poll_scripts();
        assert!(received.try_recv().is_err());

        evaluate(
            &mut session,
            r#"
            document.body.innerHTML = '<form action="/direct" method="post"><input name="message" required></form>';
            const direct = document.querySelector("form");
            let events = 0;
            direct.addEventListener("submit", () => events++);
            direct.submit();
        "#,
        );
        assert_eq!(evaluate(&mut session, "events"), Value::Number(0.0));
        session.poll_scripts();
        let (request, body) = received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(request.starts_with("POST /direct "));
        assert_eq!(body, b"message=");
        session.poll_scripts();
        assert!(received.try_recv().is_err());
        server.join().unwrap();
    }

    #[test]
    fn clearing_site_data_preserves_other_origins_and_acknowledges_completion() {
        use crate::browser::storage::{Area, Store};

        let requested = "https://example.test";
        let other = "https://other.example.test";
        let store = Arc::new(Store::default());
        let local = Area::new(Arc::clone(&store), requested.into(), "a".into(), None);
        let unrelated = Area::new(Arc::clone(&store), other.into(), "b".into(), None);
        let key = [u16::from(b'k')];
        local.set(&key, &[1]).unwrap();
        unrelated.set(&key, &[2]).unwrap();
        let (sender, views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default().with_local_storage(store), 100);
        session.handle(Command::ClearData {
            request: 12,
            since: 0,
            origin: Some(requested.into()),
            storage: true,
            cache: true,
        });
        assert_eq!(local.get(&key).unwrap(), None);
        assert_eq!(unrelated.get(&key).unwrap(), Some(vec![2]));
        assert_eq!(
            views.try_iter().find_map(|view| view.data_cleared),
            Some((12, None))
        );
    }

    #[test]
    fn japanese_search_submit_result_click_and_back_at_both_viewport_widths() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let target = line.split_whitespace().nth(1).unwrap().to_owned();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let url = Url::parse(&format!("http://fixture.test{target}")).unwrap();
                let html = match url.path() {
                    "/" => {
                        r#"<form action="/search"><label for="q">検索</label>
                        <input id="q" name="q" required>
                        <button id="submit" name="from" value="search" style="display:inline-block">検索</button></form>"#
                    }
                    "/search" => {
                        assert_eq!(
                            url.query_pairs().collect::<Vec<_>>(),
                            [
                                ("q".into(), "日本語 ブラウザ".into()),
                                ("from".into(), "search".into())
                            ]
                        );
                        r#"<h1>検索結果</h1><a id="result" href="/article" style="display:inline-block">ブラウザの詳細</a>"#
                    }
                    "/article" => "<h1>ブラウザの詳細</h1>",
                    path => panic!("unexpected HTTP request: {path}"),
                };
                write!(stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()).unwrap();
            }
        });

        crate::fonts::initialize();
        let cancel = AtomicBool::new(false);
        for width in [390.0, 1280.0] {
            let (sender, _views) = mpsc::channel();
            let mut session = Session::new(sender, Network::default(), 100);
            session.viewport.width = width;
            session.navigate(Action::Address(origin.clone(), None), 0.0, &cancel);
            let click = |session: &mut Session, element| {
                let node = session
                    .page
                    .as_ref()
                    .unwrap()
                    .document()
                    .element_by_id(element)
                    .unwrap();
                let rect = session
                    .layout
                    .as_ref()
                    .unwrap()
                    .box_rect(node)
                    .unwrap_or_else(|| panic!("{width}px: {element} has no layout box"));
                session.click(
                    rect.x + rect.width / 2.0,
                    rect.y + rect.height / 2.0,
                    PointerClick::default(),
                    0.0,
                    &cancel,
                );
                node
            };
            let input = click(&mut session, "q");
            session.edit(input, "日本語 ブラウザ".into());
            click(&mut session, "submit");
            assert_eq!(session.page.as_ref().unwrap().url().path(), "/search");
            click(&mut session, "result");
            assert_eq!(session.page.as_ref().unwrap().url().path(), "/article");
            session.navigate(Action::Back, 0.0, &cancel);
            assert_eq!(session.page.as_ref().unwrap().url().path(), "/search");
            assert!(
                session
                    .page
                    .as_ref()
                    .unwrap()
                    .document()
                    .element_by_id("result")
                    .is_some()
            );
        }
        server.join().unwrap();
    }

    #[test]
    fn script_history_and_browser_traversal_share_entries_and_restore_state() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (requests, received) = mpsc::channel();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap().to_owned();
                requests.send(path).unwrap();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let html = r#"<!doctype html><title>History fixture</title>
                    <p id="marker">original document</p>
                    <script>
                        const bootState = history.state;
                        let events = [];
                        addEventListener('popstate', e => events.push(e.state && e.state.step));
                        if (location.pathname === '/start') {
                            const state = {step: 1};
                            history.pushState(state, '', '/phase#one');
                            state.step = 99;
                            history.replaceState({step: history.state.step}, '', '/phase#two');
                            history.pushState({step: 2}, '', '/final?q=Hayate');
                            document.querySelector('#marker').textContent = 'preserved';
                        }
                    </script>"#;
                write!(stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()).unwrap();
            }
        });

        crate::fonts::initialize();
        let (sender, _views) = mpsc::channel();
        let mut session = Session::new(sender, Network::default(), 100);
        let cancel = AtomicBool::new(false);
        session.navigate(
            Action::Address(format!("{origin}/start"), None),
            0.0,
            &cancel,
        );
        session.poll_history();
        assert_eq!(session.history.len(), 3);
        assert_eq!(session.address, format!("{origin}/final?q=Hayate"));
        assert_eq!(received.try_recv().unwrap(), "/start");

        let evaluate = |session: &mut Session, script| {
            session
                .page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate(script)
                .unwrap()
        };
        assert_eq!(
            evaluate(
                &mut session,
                "history.length === 3 && history.state.step === 2"
            ),
            Value::Boolean(true)
        );
        assert_eq!(
            evaluate(
                &mut session,
                r#"
            let failures = [];
            try { history.pushState({step: 9}, '', 'https://example.invalid/'); }
            catch (error) { failures.push(error.name); }
            try { history.replaceState(() => {}, '', '/wrong'); }
            catch (error) { failures.push(error.name); }
            failures.join(',') === 'SecurityError,DataCloneError' &&
                history.length === 3 && history.state.step === 2 && location.pathname === '/final'
        "#
            ),
            Value::Boolean(true)
        );
        session.navigate(Action::Back, 0.0, &cancel);
        assert_eq!(session.address, format!("{origin}/phase#two"));
        assert_eq!(
            evaluate(
                &mut session,
                "history.state.step === 1 && events.join(',') === '1' && document.querySelector('#marker').textContent === 'preserved'"
            ),
            Value::Boolean(true)
        );
        evaluate(&mut session, "history.forward()");
        session.poll_history();
        assert_eq!(session.address, format!("{origin}/final?q=Hayate"));
        assert_eq!(
            evaluate(&mut session, "events.join(',')"),
            Value::String("1,2".into())
        );
        assert!(
            received.try_recv().is_err(),
            "same-document traversal fetched the page"
        );

        session.navigate(
            Action::Address(format!("{origin}/other"), None),
            0.0,
            &cancel,
        );
        session.navigate(Action::Back, 0.0, &cancel);
        assert_eq!(received.try_recv().unwrap(), "/other");
        assert_eq!(received.try_recv().unwrap(), "/final?q=Hayate");
        assert_eq!(
            evaluate(&mut session, "bootState.step === 2 && history.length === 4"),
            Value::Boolean(true)
        );
        evaluate(&mut session, "history.pushState({step:3}, '', '/branch')");
        session.poll_history();
        assert_eq!(session.address, format!("{origin}/branch"));
        assert_eq!(session.history.len(), 4);
        assert_eq!(session.history[3].url.path(), "/branch");
        server.join().unwrap();
    }
}

fn reveal_left(rect: Rect, left: f64, width: f64) -> Option<f64> {
    if rect.x < left {
        Some(rect.x.max(0.))
    } else if rect.right() > left + width {
        Some((rect.right() - width).min(rect.x).max(0.))
    } else {
        None
    }
}

fn focus_rect(page: &Page, layout: &LayoutPage, node: NodeId) -> Option<Rect> {
    layout.box_rect(node).or_else(|| {
        layout.fragments().find_map(|(rect, fragment)| {
            let target = fragment.node?;
            (target == node || forms::ancestors(page.document(), target).any(|id| id == node))
                .then_some(rect)
        })
    })
}

fn anchor_rect(page: &Page, layout: &LayoutPage, fragment: &str) -> Option<Rect> {
    if fragment.is_empty() {
        return Some(Rect::default());
    }
    let document = page.document();
    let id = document.element_by_id(fragment).or_else(|| {
        document
            .walk(crate::html::Document::ROOT)
            .find_map(|(id, node)| {
                (node.name() == Some("a") && node.attribute("name") == Some(fragment)).then_some(id)
            })
    })?;
    focus_rect(page, layout, id)
}
