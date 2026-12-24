use std::{path::PathBuf, sync::OnceLock};
static PROFILE: OnceLock<PathBuf> = OnceLock::new();
pub(crate) fn profile_directory() -> Option<PathBuf> {
    PROFILE.get().cloned()
}
pub(crate) use profile_directory as page_profile_directory;

pub(crate) fn font_directory() -> Option<PathBuf> {
    let directory = profile_directory()?.join("web-fonts");
    std::fs::create_dir_all(&directory).ok()?;
    Some(directory)
}
pub(crate) fn is_private() -> bool {
    false
}

use crate::browser::permissions::{Decision, Kind, Operation, Request, Result as PermissionResult};
use crate::{
    browser::{self, Network, Page, Submission, cookies::CookieJar},
    css::Viewport,
    extensions::registry::{PreparedInstall, Registry},
    html::{
        NodeId,
        forms::{self, Input},
    },
    layout::LayoutPage,
    raster::{DisplayList, RasterMeasurer, VM},
};
use jni::{
    JNIEnv,
    objects::{JObject, JString},
    sys::{jbyteArray, jlong},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};
use url::Url;

pub(crate) fn touch_input() -> bool {
    TOUCH.get()
}
pub(crate) fn set_density(value: f64) {
    DENSITY.set(value.clamp(0.5, 8.));
}
pub(crate) fn density() -> f64 {
    DENSITY.get()
}

pub(crate) static PROTECT: AtomicBool = AtomicBool::new(true);
pub(crate) static BLOCKED: AtomicUsize = AtomicUsize::new(0);
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Tab {
    network: Network,
    page: Option<Page>,
    layout: Option<LayoutPage>,
    field: Option<NodeId>,
    download: Option<browser::download::Download>,
    scroll: f64,
    visual: crate::js::VisualViewport,
    layout_width: Option<f64>,
    retry_layout: bool,
    document_id: usize,
    permissions: std::collections::VecDeque<Request>,
}
struct Session {
    network: Network,
    cookies: Arc<CookieJar>,
    tabs: HashMap<i64, Tab>,
    pending: Option<PreparedInstall>,
}
thread_local! {
    // A single JVM worker owns every DOM. No native pointers cross JNI.
    static TOUCH: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static DENSITY: std::cell::Cell<f64> = const { std::cell::Cell::new(1.) };
    static SESSION: RefCell<Option<Session>>=const { RefCell::new(None) };
}
static ACTIVE: Mutex<Option<(i64, Arc<AtomicBool>)>> = Mutex::new(None);
// WebView calls this on its request threads. Use only the bundled rules,
// never the installed extensions or the thread-local browsing session.
#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_kaze_browser_ui_NativeEngine_blockedRequest(
    mut env: JNIEnv,
    _: JObject,
    target: JString,
    origin: JString,
    method: JString,
) -> jni::sys::jboolean {
    use crate::extensions::network_rules::{Decision, Kind, Rules};
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<bool> {
        let target: String = env.get_string(&target).ok()?.into();
        let origin: String = env.get_string(&origin).ok()?.into();
        let method: String = env.get_string(&method).ok()?.into();
        let target = Url::parse(&target).ok()?;
        let origin = Url::parse(&origin).ok()?;
        Some(
            Rules::default().decide(&target, Some(&origin), Kind::Fetch, &method)
                == Decision::Block,
        )
    }))
    .ok()
    .flatten()
    .unwrap_or(false) as jni::sys::jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_kaze_browser_ui_NativeEngine_cancel(
    _: JNIEnv,
    _: JObject,
    id: jlong,
) {
    if let Ok(active) = ACTIVE.lock()
        && let Some((tab, flag)) = &*active
        && *tab == id
    {
        flag.store(true, Ordering::Relaxed)
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_kaze_browser_ui_NativeEngine_dispatch(
    mut env: JNIEnv,
    _: JObject,
    id: jlong,
    input: JString,
) -> jbyteArray {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Vec<u8>> {
        if VM.get().is_none() {
            let _ = VM.set(env.get_java_vm()?);
        }
        let data: String = env.get_string(&input)?.into();
        let req: Value = serde_json::from_str(&data)?;
        let cancel = Arc::new(AtomicBool::new(false));
        *ACTIVE.lock().unwrap() = Some((id, cancel.clone()));
        SESSION.with_borrow_mut(|session| {
            if session.is_none() {
                let path = PathBuf::from(req["profile"].as_str().ok_or("profile")?);
                PROFILE.get_or_init(|| path.clone());
                let cookies = CookieJar::persistent(&path.join("cookies.sqlite3"))?;
                let network = Network::with_storage_profile(path.join("storage.sqlite3"))
                    .with_cookies(cookies.clone())
                    .with_extension_profile(&path)
                    .with_interactive_loading();
                *session = Some(Session {
                    network,
                    cookies,
                    tabs: HashMap::new(),
                    pending: None,
                });
            }
            session.as_mut().unwrap().execute(id, &req, &cancel)
        })
    }));
    if let Ok(mut active) = ACTIVE.lock() {
        *active = None
    }
    let bytes = match result {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => packet(json!({"error":error.to_string()}), None),
        Err(_) => packet(json!({"error":"ページの処理に失敗しました"}), None),
    };
    env.byte_array_from_slice(&bytes)
        .map(|a| a.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn packet(mut meta: Value, layout: Option<&LayoutPage>) -> Vec<u8> {
    meta["blocked"] = json!(BLOCKED.load(Ordering::Relaxed));
    if let Some(layout) = layout {
        // Only intercept drags starting over a scrollable axis. The engine
        // checks the actual hit and ancestor chain before applying the delta.
        meta["panels"] = layout
            .fragments()
            .filter_map(|(rect, fragment)| {
                let crate::layout::FragmentKind::Box(paint) = &fragment.kind else {
                    return None;
                };
                let [x, y] = paint.user_scroll_max();
                (x > 0. || y > 0.)
                    .then(|| json!([rect.x, rect.y, rect.right(), rect.bottom(), x > 0., y > 0.]))
            })
            .take(512)
            .collect::<Vec<_>>()
            .into();
        meta["width"] = json!(layout.container.width);
        meta["contentWidth"] = json!(layout.content_width().min(16384.));
        meta["userScroll"] = json!(layout.viewport_scroll.user);
    }
    let header = meta.to_string();
    let mut out = DisplayList::default();
    out.int(header.len() as u32);
    out.0.extend(header.as_bytes());
    if let Some(layout) = layout {
        out.paint(layout)
    }
    out.0
}

impl Session {
    fn execute(&mut self, id: i64, req: &Value, cancel: &AtomicBool) -> Result<Vec<u8>> {
        let op = req["op"].as_str().ok_or("op")?;
        PROTECT.store(req["protect"].as_bool().unwrap_or(true), Ordering::Relaxed);
        let value = req["value"].as_str().unwrap_or_default();
        match op {
            "preferences" => return Ok(packet(json!({}), None)),
            "close" => {
                self.tabs.remove(&id);
                return Ok(vec![]);
            }
            "clear" => {
                self.tabs.clear();
                self.network.clear_http_cache();
                self.network
                    .clear_web_storage(0)
                    .map_err(|_| "ストレージを削除できません")?;
                self.cookies.clear_since(0)?;
                BLOCKED.store(0, Ordering::Relaxed);
                return Ok(packet(json!({}), None));
            }
            "extensions" | "prepare" | "confirm" | "decline" | "toggle" | "remove" => {
                let mut registry = Registry::open_default()?;
                let store = req["store"].as_str().unwrap_or_default();
                match op {
                    "prepare" => {
                        self.pending = None;
                        let install = self.network.prepare_extension_install(
                            &Url::parse(value)?,
                            &mut registry,
                            cancel,
                        )?;
                        let response = packet(json!({"install":install.request}), None);
                        self.pending = Some(install);
                        return Ok(response);
                    }
                    "confirm" => {
                        registry.confirm_install(
                            self.pending.take().ok_or("確認期限切れ")?,
                            true,
                            cancel,
                        )?;
                    }
                    "decline" => self.pending = None,
                    "toggle" => {
                        registry.set_enabled(store, value, req["enabled"] == true)?;
                    }
                    "remove" => {
                        registry.remove(store, value)?;
                    }
                    _ => {}
                }
                let entries:Vec<_>=registry.entries()?.iter().map(|e|json!({"name":e.name,"id":e.id,"store":e.store,"enabled":e.enabled,"version":e.version})).collect();
                return Ok(packet(json!({"extensions":entries}), None));
            }
            _ => {}
        }
        let desktop = req["desktop"] == true;
        TOUCH.set(!desktop);
        set_density(req["density"].as_f64().unwrap_or(1.));
        let device = Viewport {
            width: req["w"].as_f64().unwrap_or(360.).clamp(1., 16384.),
            height: req["h"].as_f64().unwrap_or(640.).clamp(1., 16384.),
        };
        let tab = self.tabs.entry(id).or_insert_with(|| Tab {
            network: self.network.new_tab(),
            page: None,
            layout: None,
            field: None,
            download: None,
            scroll: 0.,
            visual: Default::default(),
            layout_width: None,
            retry_layout: false,
            document_id: 0,
            permissions: Default::default(),
        });
        if matches!(op, "load" | "resize") {
            tab.layout_width = None;
            tab.visual = Default::default();
        }
        let mut viewport =
            crate::layout::mobile::viewport(device, tab.layout_width.unwrap_or(device.width));
        let mut network = tab
            .network
            .with_viewport(viewport)
            .mobile_preferences(desktop, req["provider"].as_str());
        network.site_permissions = true;
        if op == "resolve" {
            let url = browser::address_with_search(value, &network.preferences())?;
            return Ok(packet(json!({"url":url}), None));
        }
        if op == "save" || op == "discard" {
            let download = tab.download.take().ok_or("保存期限切れ")?;
            if op == "save" {
                download.save(std::path::Path::new(value), true, cancel, |_| {})?;
            }
            return Ok(packet(json!({}), None));
        }
        let mut link = None;
        let mut submission: Option<Submission> = None;
        let mut meta = json!({});
        if op == "load" {
            let url = browser::address_with_search(value, &network.preferences())?;
            tab.scroll = 0.;
            tab.download = None;
            tab.page = None;
            tab.layout = None;
            tab.field = None;
            tab.page = Some(
                match network.browse(browser::Browse::Address(url), None, cancel)? {
                    browser::BrowseResult::Page(page) => page,
                    browser::BrowseResult::Download(download) => {
                        meta["download"] = json!(download.name);
                        tab.download = Some(download);
                        return Ok(packet(meta, None));
                    }
                },
            );
        }
        let page = tab.page.as_mut().ok_or("ページを再読み込みしてください")?;
        // Request IDs are local to a JS realm. Never resolve a reply in a replacement page.
        if op == "permission" {
            if req["document"] != tab.document_id
                || tab.permissions.front().is_none_or(|r| req["id"] != r.id)
            {
                return Ok(packet(json!({"pending": true}), None));
            }
            let request = tab.permissions.pop_front().unwrap();
            let result = match (&request.operation, value) {
                (Operation::AskNotifications | Operation::Query(_), "allow") => {
                    PermissionResult::Decision(Decision::Allow)
                }
                (Operation::AskNotifications | Operation::Query(_), "ask") => {
                    PermissionResult::Decision(Decision::Ask)
                }
                (Operation::Notify { .. } | Operation::ClipboardWrite(_), "done") => {
                    PermissionResult::Complete
                }
                _ => PermissionResult::Denied,
            };
            page.scripts().resolve_site_permission(request.id, result);
        }
        if op == "saveSource" {
            let download = page.save_html_source().ok_or("HTML を保存できません")?;
            meta["download"] = json!(download.name);
            tab.download = Some(download);
            return Ok(packet(meta, None));
        }
        if op == "source" {
            return Ok(packet(json!({"source":page.html_source_preview()}), None));
        }
        if !desktop && matches!(op, "load" | "resize") {
            tab.layout_width = crate::layout::mobile::width_hint(page.document(), device.width);
            viewport =
                crate::layout::mobile::viewport(device, tab.layout_width.unwrap_or(device.width));
        }
        // A confirmed tap can arrive while the worker still has an older
        // viewport. Hit test against the position shown by the UI thread.
        let hit = matches!(op, "tap" | "context") && req["hitViewport"] == true;
        if op == "scroll" || hit {
            let pan = [
                req["scrollX"].as_f64().unwrap_or_default(),
                req["scroll"].as_f64().unwrap_or_default(),
            ];
            let extent = tab
                .layout
                .as_ref()
                .map_or([viewport.width, viewport.height], |layout| {
                    [
                        if pan[0] > 0. {
                            layout.content_width()
                        } else {
                            viewport.width
                        },
                        layout.container.height,
                    ]
                });
            let zoom = req["zoom"].as_f64().unwrap_or(1.).clamp(1., 5.);
            let (scroll, offset) = crate::layout::mobile::pan_position(viewport, extent, pan, zoom);
            tab.scroll = scroll[1];
            page.scripts().set_viewport_position(scroll);
            tab.visual.zoom = zoom;
            tab.visual.offset = offset;
            if hit && let Some(layout) = &mut tab.layout {
                layout.position_viewport(viewport, scroll);
            }
        } else if op == "resize" {
            tab.visual.zoom = req["zoom"].as_f64().unwrap_or(1.).clamp(1., 5.);
        }
        if op == "context" {
            let x = req["x"].as_f64().unwrap_or_default();
            let y = req["y"].as_f64().unwrap_or_default();
            let url = tab
                .layout
                .as_ref()
                .and_then(|layout| layout.node_at(x, y))
                .and_then(|id| page.link(id))
                .filter(|url| {
                    matches!(url.scheme(), "http" | "https")
                        && url.username().is_empty()
                        && url.password().is_none()
                });
            return Ok(packet(json!({"link": url}), None));
        }
        tab.visual.scale = tab.visual.zoom * device.width / viewport.width;
        let revision = page.scripts().visual_revision();
        page.set_viewports(viewport, tab.visual);
        let view_changed = revision != page.scripts().visual_revision();
        let previous = page.url().clone();
        if op == "pan"
            && let Some(layout) = &mut tab.layout
        {
            let [x, y, dx, dy] =
                ["x", "y", "dx", "dy"].map(|k| req[k].as_f64().unwrap_or_default());
            let regions = layout.scroll_regions().collect();
            let Some((id, next)) = page.scroll_target(layout, &regions, x, y, [dx, dy]) else {
                return Ok(packet(
                    json!({"bubble":true,"pending":tab.retry_layout || pending(page)}),
                    None,
                ));
            };
            let current = page.element_scroll(id);
            page.scripts().set_element_scroll(id, next);
            let delta = [0, 1].map(|axis| next[axis] - current[axis]);
            layout.offset_scroll_contents(|node| (node == id).then_some(delta));
            layout.position_viewport(viewport, [page.viewport_left(), tab.scroll]);
            page.prioritize_images(&network, Some(layout), viewport, tab.scroll);
            page.scripts()
                .sample_viewport_intersections(layout, viewport);
            return Ok(packet(
                json!({"pending":tab.retry_layout || pending(page),"title":page.title(),"url":page.url(),
                "height":layout.container.height.max(viewport.height)}),
                Some(layout),
            ));
        }
        if op == "scroll" && !view_changed {
            page.prioritize_images(&network, tab.layout.as_ref(), viewport, tab.scroll);
            if let Some(layout) = &mut tab.layout {
                let repaint =
                    layout.position_viewport(viewport, [page.viewport_left(), tab.scroll]);
                page.scripts()
                    .sample_viewport_intersections(layout, viewport);
                return Ok(packet(
                    json!({"pending":tab.retry_layout || pending(page), "title":page.title(), "url":page.url(), "height":layout.container.height}),
                    (repaint && req["localScroll"] != true).then_some(layout),
                ));
            }
        }
        match op {
            "follow" => {
                link =
                    Some(browser::resource_address(page.url(), value).ok_or("無効なリンクです")?);
            }
            "tap" => {
                let x = req["x"].as_f64().unwrap_or_default();
                let y = req["y"].as_f64().unwrap_or_default();
                if let Some(id) = tab.layout.as_ref().and_then(|l| l.node_at(x, y)) {
                    let target = std::iter::once(id)
                        .chain(forms::ancestors(page.document(), id))
                        .find(|&i| {
                            let node = page.document().node(i);
                            forms::input(node).is_some()
                                || forms::is_submitter(page.document(), i)
                                || forms::is_html(node, "summary")
                                || forms::is_html(node, "label")
                                || forms::is_html(node, "select")
                                || forms::is_html(node, "video")
                                || forms::is_html(node, "audio")
                        })
                        .unwrap_or(id);
                    let target = if forms::is_html(page.document().node(target), "label") {
                        forms::label_control(page.document(), target).unwrap_or(target)
                    } else {
                        target
                    };
                    let page_scroll_x = page.scripts().viewport_scroll_x();
                    if !forms::disabled(page.document(), target)
                        && page
                            .scripts()
                            .pointer_click(
                                id,
                                crate::js::PointerClick {
                                    viewport_point: Some([x - page_scroll_x, y - tab.scroll]),
                                    ..Default::default()
                                },
                            )
                            .unwrap_or(false)
                    {
                        let node = page.document().node(target);
                        if forms::is_html(node, "audio") || forms::is_html(node, "video") {
                            match page.android_media(target, &network, cancel) {
                                Ok(download) => {
                                    meta["media"] = json!(download.name);
                                    tab.download = Some(download);
                                    return Ok(packet(meta, None));
                                }
                                Err(error) => meta["notice"] = json!(error.to_string()),
                            }
                        } else if forms::is_html(node, "select") {
                            let doc = page.document();
                            let options = forms::select_options(doc, target);
                            let selected = page.forms().selection(doc, target, &options);
                            let selected: std::collections::HashSet<_> =
                                selected.into_iter().collect();
                            tab.field = Some(target);
                            meta["multiple"] = json!(node.attribute("multiple").is_some());
                            meta["options"] = Value::Array(
                                options
                                    .into_iter()
                                    .map(|option| {
                                        json!({
                                            "text":forms::option_label(doc,option),
                                            "selected":selected.contains(&option),
                                            "disabled":forms::option_disabled(doc,option,target)
                                        })
                                    })
                                    .collect(),
                            );
                        } else if forms::input(node) == Some(Input::File) {
                            tab.field = Some(target);
                            meta["upload"] = json!(true);
                        } else if let Some((text, kind)) = page.editable_value(target) {
                            meta["inputType"] = json!(forms::input_type(node.attribute("type")));
                            meta["autocomplete"] =
                                json!(node.attribute("autocomplete").unwrap_or_default());
                            tab.field = Some(target);
                            let _ = page.scripts().focus_element(Some(target));
                            meta["field"] = json!(text);
                            meta["password"] = json!(kind == Input::Password);
                            meta["multiline"] = json!(kind == Input::Textarea);
                        } else if let Some(details) =
                            forms::details_for_summary(page.document(), target)
                        {
                            page.scripts().toggle_details(details);
                        } else if forms::is_submitter(page.document(), target)
                            && let Some(form) = forms::owner(page.document(), target)
                        {
                            submission = page.form_submission(form, Some(target))?;
                        } else {
                            link = page.link(id);
                            // Only a real, uncancelled tap may offer app handoff.
                            // Resume the normal Link navigation after the user's choice.
                            if req["checkApps"] == true && !page.scripts().has_navigation() {
                                let app_link = link
                                    .as_ref()
                                    .filter(|url| {
                                        matches!(url.scheme(), "http" | "https")
                                            && url[..url::Position::AfterQuery]
                                                != page.url()[..url::Position::AfterQuery]
                                    })
                                    .map(|url| url.as_str())
                                    .or_else(|| {
                                        std::iter::once(id)
                                            .chain(forms::ancestors(page.document(), id))
                                            .map(|i| page.document().node(i))
                                            .find(|node| forms::is_html(node, "a"))?
                                            .attribute("href")
                                            .map(str::trim)
                                            .filter(|href| href.starts_with("intent://"))
                                    });
                                if let Some(href) = app_link {
                                    return Ok(packet(
                                        json!({"appLink":href,"pending":tab.retry_layout || pending(page)}),
                                        None,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            "choose" => {
                if let Some(id) = tab.field.take() {
                    let doc = page.document();
                    let options = forms::select_options(doc, id);
                    let chosen: Vec<_> = req["chosen"]
                        .as_array()
                        .ok_or("選択内容が無効です")?
                        .iter()
                        .filter_map(|n| options.get(n.as_u64()? as usize).copied())
                        .collect();
                    if doc.node(id).attribute("multiple").is_some() {
                        page.scripts()
                            .choose_options(id, chosen)
                            .map_err(|e| e.to_string())?;
                    } else if let Some(&option) = chosen.first() {
                        page.scripts()
                            .choose_option(id, option)
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
            "upload" => {
                if let Some(id) = tab.field.take() {
                    let path = std::path::Path::new(value);
                    let root = profile_directory().ok_or("profile")?.join("uploads");
                    if path.parent() != Some(root.as_path())
                        || !path.symlink_metadata()?.is_file()
                        || path.metadata()?.len() > forms::MAX_FILE_BYTES as u64
                    {
                        return Err("ファイルを添付できません".into());
                    }
                    let file = forms::SelectedFile {
                        name: req["name"].as_str().unwrap_or("upload").to_string(),
                        mime: req["mime"]
                            .as_str()
                            .unwrap_or("application/octet-stream")
                            .to_string(),
                        modified: 0,
                        bytes: std::fs::read(path)?.into(),
                    };
                    page.scripts()
                        .select_files(id, vec![file])
                        .map_err(|e| e.to_string())?;
                }
            }
            "edit" => {
                if let Some(id) = tab.field.take()
                    && page.editable_value(id).is_some()
                {
                    let _ = page.scripts().edit_control(id, value.into());
                    let _ = page.scripts().change_control(id);
                    if req["submit"] == true
                        && let Some(form) = forms::owner(page.document(), id)
                    {
                        submission = page.form_submission(form, None)?;
                    }
                }
            }
            "tick" => {
                let (changed, finished, paint) = page.poll_images();
                let fetch = page.scripts().poll_fetch();
                let embedded = page.poll_embedded_tasks(cancel);
                let animation = page.animation_frame_delay() == Some(std::time::Duration::ZERO);
                let intersection =
                    page.intersection_sample_delay() == Some(std::time::Duration::ZERO);
                let timers = page.scripts().poll_timer_batch(Instant::now(), false);
                if !(tab.retry_layout
                    || embedded
                    || animation
                    || intersection
                    || changed
                    || finished
                    || paint
                    || fetch
                    || timers
                    || page.scripts().has_site_permission_requests()
                    || page.scripts().has_navigation())
                {
                    return Ok(packet(
                        json!({"pending":tab.retry_layout || pending(page)}),
                        None,
                    ));
                }
                if fetch || timers {
                    network.refresh_assets(page, cancel)
                }
            }
            _ => {}
        }
        if submission.is_none() {
            submission = page.take_scripted_form_submission(&network.preferences())?;
        }
        if let Some(url) = page.scripts().take_navigation() {
            link = Some(page.url().join(&url)?)
        }
        if submission.is_some() || link.is_some() {
            meta = json!({});
            tab.field = None;
        }
        let navigated = submission.is_some() || link.is_some();
        if let Some(form) = submission {
            *page = network.submit(form, cancel)?;
            tab.field = None;
        } else if let Some(url) = link {
            if !matches!(url.scheme(), "https" | "http") {
                return Err("このリンクは開けません".into());
            }
            *page =
                match network.browse(browser::Browse::Link(url, page.url(), None), None, cancel)? {
                    browser::BrowseResult::Page(page) => page,
                    browser::BrowseResult::Download(download) => {
                        meta["download"] = json!(download.name);
                        tab.download = Some(download);
                        return Ok(packet(meta, None));
                    }
                };
            tab.field = None;
        }
        if navigated {
            tab.layout_width = if desktop {
                None
            } else {
                crate::layout::mobile::width_hint(page.document(), device.width)
            };
            viewport =
                crate::layout::mobile::viewport(device, tab.layout_width.unwrap_or(device.width));
            tab.visual = crate::js::VisualViewport {
                scale: device.width / viewport.width,
                ..Default::default()
            };
            page.set_viewports(viewport, tab.visual);
        }
        // A media-dependent <picture> or sizes list can change on rotation
        // without any timer or script activity. Refresh at the final layout
        // width, while keeping ordinary scroll and pinch frames inexpensive.
        if op == "resize"
            || (op == "load" || navigated) && viewport != device
            || view_changed && page.scripts().needs_script_resources()
        {
            network.refresh_assets(page, cancel);
        }
        page.sync_script_url();
        if *page.url() != previous {
            tab.scroll = 0.;
        }
        let requested = page.scripts().take_viewport_scroll();
        // Start the same clock as the desktop shell. A delayed opacity
        // transition must keep scheduling layouts even after the last fetch.
        page.enable_css_animations();
        let mut measurer = RasterMeasurer::new()?;
        let (mut layout, mut retry) = page.render_layout(viewport, &mut measurer, density());
        if !desktop
            && tab.layout_width.is_none()
            && let Some(w) = layout.legacy_width()
        {
            tab.layout_width = Some(w);
            viewport = crate::layout::mobile::viewport(device, w);
            tab.visual.scale = tab.visual.zoom * device.width / viewport.width;
            page.set_viewports(viewport, tab.visual);
            network.refresh_assets(page, cancel);
            (layout, retry) = page.render_layout(viewport, &mut measurer, density());
        }
        if !desktop && crate::layout::mobile::search::compact(&mut layout, page.document(), page.url()) {
            meta["repeatedOverview"] = json!(true);
        }
        let position = layout.clamp_scroll(
            viewport,
            requested.unwrap_or([page.viewport_left(), tab.scroll]),
        );
        tab.scroll = position[1];
        page.scripts().set_viewport_position(position);
        if requested.is_some() {
            meta["scrollX"] = json!(position[0]);
            meta["scroll"] = json!(position[1]);
        }
        layout.position_viewport(viewport, position);
        page.prioritize_images(&network, Some(&layout), viewport, tab.scroll);
        meta["title"] = json!(page.title());
        meta["url"] = json!(page.url());
        meta["height"] = json!(layout.container.height.max(viewport.height));
        if op == "load" || navigated {
            static NEXT_DOCUMENT: AtomicUsize = AtomicUsize::new(1);
            tab.document_id = NEXT_DOCUMENT.fetch_add(1, Ordering::Relaxed);
            tab.permissions.clear();
        }
        tab.permissions
            .extend(page.scripts().take_site_permission_requests());
        if let Some(request) = tab.permissions.front() {
            let operation = match &request.operation {
                Operation::AskNotifications => json!({"kind":"request"}),
                Operation::Notify { title, body } => {
                    json!({"kind":"notify","title":title,"body":body})
                }
                Operation::ClipboardWrite(text) if text.len() <= 65536 => {
                    json!({"kind":"copy","text":text})
                }
                Operation::Query(Kind::Notifications) => json!({"kind":"query"}),
                Operation::Query(Kind::ClipboardWrite) => json!({"kind":"queryCopy"}),
                _ => json!({"kind":"deny"}),
            };
            meta["site"] =
                json!({"id":request.id,"document":tab.document_id,"operation":operation});
        }
        tab.retry_layout = retry;
        meta["pending"] = json!(retry || pending(page));
        if op == "tick"
            && !navigated
            && *page.url() == previous
            && !page.scripts().errors().is_empty()
        {
            meta["checkBlank"] = json!(true);
        }
        tab.layout = Some(layout);
        Ok(packet(meta, tab.layout.as_ref()))
    }
}
fn pending(page: &mut Page) -> bool {
    page.has_pending_images()
        || page.has_pending_fetch()
        || page.next_timer_delay().is_some()
        || page.next_embedded_task_delay().is_some()
        || page.animation_frame_delay().is_some()
        || page.intersection_sample_delay().is_some()
        || page.scripts().has_site_permission_requests()
}

// stacker 0.1.25 uses its fallback backend on Android and otherwise moves
// even a shallow layout onto an alternate stack. ART only allows JNI calls
// from the thread's original stack. Keep deep recursion protection for JS
// and layout while reserving enough headroom for the Java callbacks.
thread_local! {
    static THREAD_STACK: Option<std::ops::Range<usize>> = {
        let mut attr = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
        let mut base = std::ptr::null_mut();
        let mut len = 0;
        // SAFETY: pthread_getattr_np initializes attr on success. Both output
        // pointers live through the query and the attributes are destroyed once.
        unsafe {
            if libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()) != 0 {
                None
            } else {
                let ok = libc::pthread_attr_getstack(attr.as_ptr(), &mut base, &mut len) == 0;
                libc::pthread_attr_destroy(attr.as_mut_ptr());
                ok.then(|| base as usize .. base as usize + len)
            }
        }
    };
}

pub(crate) fn on_thread_stack() -> bool {
    let marker = 0u8;
    let sp = std::ptr::addr_of!(marker) as usize;
    THREAD_STACK.with(|range| {
        range
            .as_ref()
            .is_some_and(|r| r.contains(&sp) && sp - r.start > 512 * 1024)
    })
}
