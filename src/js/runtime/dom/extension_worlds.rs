use std::{cell::RefCell, mem, rc::Rc, sync::Arc, time::Duration};

use super::{
    ContentScripts, Document, DomState, Limits, NodeId, ObjectId, ParserResources, Realm, RunAt,
    Value,
};
use crate::browser::script_policy::{ScriptAttributes, ScriptDigests, ScriptPolicy};

#[derive(Default)]
pub(crate) struct Worlds(Vec<World>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorldKind {
    Background,
    Content,
}

struct World {
    kind: WorldKind,
    id: Arc<str>,
    realm: Realm,
    pending: Vec<(RunAt, Arc<str>)>,
    initial_steps: usize,
    loader: Option<ExtensionModuleLoader>,
}

/// Shared handle used by the loader to let background `webRequest` listeners
/// veto or redirect subresource requests before they are sent.
#[derive(Clone)]
pub(crate) struct ExtensionRequestFilter(pub(super) Rc<RefCell<Worlds>>);

pub(crate) enum RequestDecision {
    Cancel,
    Redirect(url::Url),
}

impl ExtensionRequestFilter {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.borrow().0.is_empty()
    }

    pub(crate) fn decide(
        &self,
        url: &url::Url,
        request_type: &str,
        method: &str,
    ) -> Option<RequestDecision> {
        self.0
            .borrow_mut()
            .filter_request(url, request_type, method)
    }
}

impl Worlds {
    pub(super) fn new(
        extensions: Vec<ContentScripts>,
        limits: Limits,
        user_agent: &str,
        preferences: Arc<crate::browser::settings::Settings>,
        page_url: &url::Url,
        web: Option<crate::browser::fetch::FetchContext>,
    ) -> Self {
        let worlds = extensions
            .iter()
            .map(|extension| extension.kind_count())
            .sum::<usize>()
            .max(1);
        let steps = limits.steps / worlds;
        let limits = Limits {
            steps,
            allocations: limits.allocations.max(2_000_000),
            wall_clock: Some(Duration::from_secs(60)),
            ..limits
        };
        let mut result = Vec::new();
        for extension in extensions {
            if !extension.background.is_empty() || extension.modules.is_some() {
                let host = crate::extensions::extension_host(&extension.id);
                let manifest: serde_json::Value =
                    serde_json::from_str(&extension.manifest).unwrap_or_default();
                let mut location =
                    url::Url::parse(&format!("moz-extension://{host}/")).expect("extension URL");
                location.set_path(
                    manifest["background"]["page"]
                        .as_str()
                        .unwrap_or("_generated_background_page.html"),
                );
                let mut realm =
                    Self::realm(&limits, user_agent, &preferences, &location, web.as_ref());
                if let Some(html) = extension
                    .modules
                    .as_ref()
                    .and_then(|m| m.page_html.as_ref())
                {
                    realm.dom.as_mut().unwrap().document = crate::html::parse(html);
                }
                realm.extension_context_with_storage(
                    &extension.id,
                    &extension.manifest,
                    extension.storage.clone(),
                );
                realm.reset_budget();
                for (script, source) in &extension.background {
                    if realm.steps == 0 {
                        break;
                    }
                    realm.dom.as_mut().unwrap().current_script = *script;
                    let result = realm.evaluate_with_budget(source);
                    realm.dom.as_mut().unwrap().current_script = None;
                    if let Err(error) = result {
                        realm.dom.as_mut().unwrap().errors.push(error);
                    }
                }
                realm.dom.as_mut().unwrap().ready = super::ReadyState::Interactive;
                let mut loader = extension
                    .modules
                    .as_ref()
                    .map(|modules| ExtensionModuleLoader {
                        files: modules.files.clone(),
                        host,
                    });
                if let (Some(modules), Some(loader)) = (&extension.modules, &mut loader) {
                    for (path, source) in &modules.entries {
                        let url = url::Url::parse(&format!(
                            "moz-extension://{}/{}",
                            loader.host,
                            path.trim_start_matches('/')
                        ))
                        .expect("extension module URL");
                        if let Err(error) = realm.run_module_script(
                            url.clone(),
                            Some(url),
                            Some(source),
                            None,
                            loader,
                        ) {
                            realm.dom.as_mut().unwrap().errors.push(error);
                        }
                    }
                }
                realm.dom.as_mut().unwrap().ready = super::ReadyState::Complete;
                realm.dispatch_listeners(ObjectId::GLOBAL, "load", false);
                let _ = realm.dispatch_extension_event(
                    super::super::extensions_api::EventKind::RuntimeInstalled,
                    Vec::new(),
                );
                let _ = realm.dispatch_extension_event(
                    super::super::extensions_api::EventKind::RuntimeStartup,
                    Vec::new(),
                );
                result.push(World {
                    kind: WorldKind::Background,
                    id: extension.id.clone(),
                    realm,
                    loader,
                    pending: Vec::new(),
                    initial_steps: steps,
                });
            }
            if !extension.scripts.is_empty() {
                let mut realm =
                    Self::realm(&limits, user_agent, &preferences, page_url, web.as_ref());
                realm.extension_context_with_storage(
                    &extension.id,
                    &extension.manifest,
                    extension.storage,
                );
                result.push(World {
                    kind: WorldKind::Content,
                    id: extension.id,
                    realm,
                    loader: None,
                    pending: extension.scripts,
                    initial_steps: steps,
                });
            }
        }
        Self(result)
    }

    fn realm(
        limits: &Limits,
        user_agent: &str,
        preferences: &Arc<crate::browser::settings::Settings>,
        page_url: &url::Url,
        web: Option<&crate::browser::fetch::FetchContext>,
    ) -> Realm {
        let mut realm = Realm::new_web(*limits);
        realm.install_dom(user_agent, preferences.clone());
        realm.install_timers();
        if let Some(fetch) = web {
            realm.install_fetch(fetch.fork());
            realm
                .evaluate_builtin(&crate::js::runtime::scripts::XHR)
                .expect("built-in XMLHttpRequest definition");
        }
        if let Some(dom) = realm.dom.as_mut() {
            dom.location.clone_from(page_url);
        }
        realm.set_document_location(page_url);
        realm.set_window_origin(page_url);
        realm
    }

    pub(super) fn run_at(&mut self, page: &mut DomState, phase: RunAt) {
        for world in &mut self.0 {
            if world.kind != WorldKind::Content {
                continue;
            }
            let scripts = world
                .pending
                .extract_if(.., |(when, _)| *when == phase)
                .collect::<Vec<_>>();
            if scripts.is_empty() {
                continue;
            }
            let steps = world.initial_steps;
            world.initial_steps = world.with_document(page, |realm| {
                realm.steps = steps;
                for (_, source) in scripts {
                    if realm.steps == 0 {
                        break;
                    }
                    if let Err(error) = realm.evaluate_with_budget(&source) {
                        realm.dom.as_mut().unwrap().errors.push(error);
                    }
                }
                realm.steps
            });
        }
    }

    /// Runs extension startup work (fetching packaged lists, timers) before
    /// the document starts parsing, so blocking rules exist for its resources.
    pub(super) fn settle(&mut self, page: &mut DomState, timeout: Duration) {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let mut changed = self.poll_fetch(page);
            changed |= self.poll_timer(page);
            let idle = !changed && !self.has_pending_fetch() && self.next_timer_delay().is_none();
            if idle || std::time::Instant::now() >= deadline {
                break;
            }
            if !changed {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    pub(super) fn has_pending_fetch(&self) -> bool {
        self.0.iter().any(|world| {
            world.realm.has_pending_fetch()
                || (world.loader.is_some() && world.realm.has_pending_module_imports())
        })
    }

    pub(super) fn poll_fetch(&mut self, page: &mut DomState) -> bool {
        let mut changed = false;
        for world in &mut self.0 {
            // Dynamic import() may suspend top-level await. Service one
            // import per turn using only this extension's packaged sources.
            if let Some(loader) = &mut world.loader
                && world.realm.has_pending_module_imports()
            {
                world.realm.reset_budget();
                changed |= world.realm.run_pending_module_import(loader);
            }
            changed |= world.with_document(page, |realm| {
                let (changed, errors) = realm.poll_fetch();
                realm.dom.as_mut().unwrap().errors.extend(errors);
                changed
            });
        }
        changed
    }

    pub(super) fn next_timer_delay(&self) -> Option<Duration> {
        self.0
            .iter()
            .filter_map(|world| world.realm.next_timer_delay())
            .min()
    }

    pub(super) fn resize_viewport(
        &mut self,
        page: &mut DomState,
        viewport: crate::css::Viewport,
        visual: super::super::media::VisualViewport,
    ) {
        if page.viewport == viewport && page.visual_viewport == visual {
            return;
        }
        for world in &mut self.0 {
            world.with_document(page, |realm| realm.resize_viewport(viewport, visual));
        }
    }

    pub(super) fn poll_timer(&mut self, page: &mut DomState) -> bool {
        let mut changed = false;
        for world in &mut self.0 {
            if world
                .realm
                .next_timer_delay()
                .is_some_and(|delay| delay.is_zero())
            {
                changed |= world.with_document(page, Realm::poll_timer);
            }
        }
        changed
    }

    pub(super) fn event(
        &mut self,
        page: &mut DomState,
        id: NodeId,
        name: &str,
        submitter: Option<NodeId>,
        extra: &[(&str, Value)],
    ) -> bool {
        let mut allowed = true;
        for world in &mut self.0 {
            if world.kind != WorldKind::Content {
                continue;
            }
            allowed &= world.with_document(page, |realm| {
                realm.reset_budget();
                let result = (|| {
                    let target = realm.dom_wrapper(id)?;
                    let submitter = submitter.map(|id| realm.dom_wrapper(id)).transpose()?;
                    Ok(realm.dispatch_event_with(target, name, true, submitter, extra))
                })();
                match result {
                    Ok(allowed) => allowed,
                    Err(fault) => {
                        let error = realm.public_error(fault);
                        realm.dom.as_mut().unwrap().errors.push(error);
                        true
                    }
                }
            });
        }
        allowed
    }

    pub(super) fn load(&mut self, page: &mut DomState) {
        for world in &mut self.0 {
            if world.kind != WorldKind::Content {
                continue;
            }
            world.with_document(page, |realm| {
                realm.reset_budget();
                realm.dispatch_listeners(ObjectId::GLOBAL, "load", false);
            });
        }
    }

    fn filter_request(
        &mut self,
        url: &url::Url,
        request_type: &str,
        method: &str,
    ) -> Option<RequestDecision> {
        for world in &mut self.0 {
            if world.kind != WorldKind::Background {
                continue;
            }
            match world.realm.web_request_decision(url, request_type, method) {
                Ok(Some(super::super::extensions_api::WebRequestDecision::Cancel)) => {
                    return Some(RequestDecision::Cancel);
                }
                Ok(Some(super::super::extensions_api::WebRequestDecision::Redirect(target))) => {
                    return Some(RequestDecision::Redirect(target));
                }
                Ok(None) => {}
                Err(fault) => {
                    let error = world.realm.public_error(fault);
                    world.realm.dom.as_mut().unwrap().errors.push(error);
                }
            }
        }
        None
    }
}

impl ContentScripts {
    fn kind_count(&self) -> usize {
        usize::from(!self.background.is_empty() || self.modules.is_some())
            + usize::from(!self.scripts.is_empty())
    }
}

struct ExtensionModuleLoader {
    host: String,
    files: Arc<std::collections::HashMap<String, Arc<str>>>,
}

impl ParserResources for ExtensionModuleLoader {
    fn styles(&mut self, _: &Document) -> crate::resources::Resources {
        crate::resources::Resources::default()
    }

    fn module(
        &mut self,
        url: &url::Url,
        _: &ScriptPolicy,
        _: &ScriptAttributes,
    ) -> Result<(url::Url, String, ScriptDigests), String> {
        if url.scheme() != "moz-extension" || url.host_str() != Some(self.host.as_str()) {
            return Err("module outside extension package".into());
        }
        let path = url.path().trim_start_matches('/');
        let source = self
            .files
            .get(path)
            .ok_or_else(|| format!("extension module {path} is missing"))?;
        Ok((
            url.clone(),
            source.to_string(),
            ScriptDigests::new(source.as_bytes()),
        ))
    }

    fn module_allowed(&self, url: &url::Url, _: &ScriptPolicy, _: &ScriptAttributes) -> bool {
        url.scheme() == "moz-extension" && url.host_str() == Some(self.host.as_str())
    }
}

impl World {
    fn with_document<T>(
        &mut self,
        page: &mut DomState,
        evaluate: impl FnOnce(&mut Realm) -> T,
    ) -> T {
        // Background timers and network callbacks own their document. Only
        // content scripts temporarily share the page tree.
        if self.kind == WorldKind::Background {
            let result = evaluate(&mut self.realm);
            self.drain_errors(page);
            return result;
        }
        let state = self.realm.dom.as_mut().unwrap();
        state.ready = page.ready;
        state.viewport = page.viewport;
        state.visual_viewport = page.visual_viewport;
        state.css_resources = page.css_resources.clone();
        state.geometry = None;
        state.location.clone_from(&page.location);
        // Script objects, listeners, and global bindings stay in their originating realm.
        mem::swap(&mut state.document, &mut page.document);
        mem::swap(&mut state.forms, &mut page.forms);
        let result = evaluate(&mut self.realm);
        let state = self.realm.dom.as_mut().unwrap();
        mem::swap(&mut state.document, &mut page.document);
        mem::swap(&mut state.forms, &mut page.forms);
        self.drain_errors(page);
        result
    }

    fn drain_errors(&mut self, page: &mut DomState) {
        let state = self.realm.dom.as_mut().unwrap();
        page.errors.extend(state.errors.drain(..).map(|mut error| {
            error.message = format!("Extension {}: {}", self.id, error.message);
            error
        }));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::settings::Settings;

    fn worlds(id: &str, background: &str) -> Worlds {
        Worlds::new(
            vec![ContentScripts {
                id: Arc::from(id),
                manifest: Arc::from(
                    r#"{"manifest_version":2,"name":"Test","version":"1","permissions":["webRequest","webRequestBlocking","*://example.test/*"]}"#,
                ),
                scripts: Vec::new(),
                background: vec![(None, Arc::from(background))],
                modules: None,
                storage: None,
            }],
            Limits::default(),
            "Hayate",
            Arc::new(Settings::default()),
            &url::Url::parse("https://example.test/").unwrap(),
            None,
        )
    }

    #[test]
    fn background_web_request_blocks_and_redirects_images() {
        let mut worlds = worlds(
            "test",
            r#"
            browser.webRequest.onBeforeRequest.addListener(details => {
                if (details.url.includes('/blocked.')) return { cancel: true };
                if (details.url.includes('/redirect.')) {
                    return { redirectUrl: 'https://example.test/replacement.png' };
                }
            }, { urls: ['*://example.test/*'], types: ['image'] }, ['blocking']);
            "#,
        );
        let blocked = url::Url::parse("https://example.test/blocked.png").unwrap();
        assert!(matches!(
            worlds.filter_request(&blocked, "image", "GET"),
            Some(RequestDecision::Cancel)
        ));
        let redirected = url::Url::parse("https://example.test/redirect.png").unwrap();
        match worlds.filter_request(&redirected, "image", "GET") {
            Some(RequestDecision::Redirect(target)) => {
                assert_eq!(target.as_str(), "https://example.test/replacement.png");
            }
            _ => panic!("redirect was not applied"),
        }
        let script = url::Url::parse("https://example.test/blocked.js").unwrap();
        assert!(worlds.filter_request(&script, "script", "GET").is_none());
        let outside = url::Url::parse("https://other.test/blocked.png").unwrap();
        assert!(worlds.filter_request(&outside, "image", "GET").is_none());
    }

    #[test]
    fn unsupported_or_empty_url_patterns_never_expand_to_all_requests() {
        let mut worlds = worlds(
            "test",
            r#"
            for (const urls of [[], [browser.runtime.getURL("assets/*")], ["bad:", "*://example.test/ads/*"]]) {
                browser.webRequest.onBeforeRequest.addListener(
                    () => ({cancel:true}), {urls}, ["blocking"]);
            }
        "#,
        );
        let page = url::Url::parse("https://example.test/control.js").unwrap();
        assert!(worlds.filter_request(&page, "script", "GET").is_none());
        let ad = page.join("/ads/ad.js").unwrap();
        assert!(matches!(
            worlds.filter_request(&ad, "script", "GET"),
            Some(RequestDecision::Cancel)
        ));
    }

    #[test]
    fn module_only_background_resumes_after_dynamic_import() {
        use crate::extensions::content_scripts::BackgroundModules;
        let url = url::Url::parse("https://example.test/").unwrap();
        let settings = Arc::new(Settings::default());
        let main: Arc<str> =
            Arc::from("const dep = await import('./dep.js'); globalThis.answer = dep.answer;");
        let mut worlds = Worlds::new(
            vec![ContentScripts {
                id: Arc::from("module-test"),
                manifest: Arc::from(
                    r#"{"manifest_version":3,"background":{"service_worker":"main.js","type":"module"}}"#,
                ),
                scripts: vec![],
                background: vec![],
                modules: Some(Arc::new(BackgroundModules {
                    page_html: None,
                    entries: vec![("main.js".into(), main.clone())],
                    files: Arc::new(std::collections::HashMap::from_iter([
                        ("main.js".into(), main),
                        ("dep.js".into(), Arc::from("export const answer = 42;")),
                    ])),
                })),
                storage: None,
            }],
            Limits::default(),
            "Hayate",
            settings.clone(),
            &url,
            None,
        );
        let mut page = Worlds::realm(&Limits::default(), "Hayate", &settings, &url, None);
        worlds.settle(page.dom.as_mut().unwrap(), Duration::from_secs(1));
        assert!(!worlds.has_pending_fetch());
        assert_eq!(
            worlds.0[0].realm.evaluate("globalThis.answer").unwrap(),
            Value::Number(42.0)
        );
        let loader = worlds.0[0].loader.as_ref().unwrap();
        assert!(!loader.module_allowed(
            &url,
            &ScriptPolicy::default(),
            &ScriptAttributes::default()
        ));
    }

    #[test]
    fn background_page_keeps_its_document_and_classic_script_identity() {
        use crate::extensions::content_scripts::BackgroundModules;
        let html = "<!doctype html><script src='lib.js'></script><p id='own'></p>";
        let doc = crate::html::parse(html);
        let script = doc
            .walk(Document::ROOT)
            .find(|(_, n)| n.name() == Some("script"))
            .unwrap()
            .0;
        let mut worlds = Worlds::new(
            vec![ContentScripts {
                id: Arc::from("test"),
                manifest: Arc::from(
                    r#"{"manifest_version":2,"background":{"page":"background.html"}}"#,
                ),
                scripts: vec![],
                background: vec![(
                    Some(script),
                    Arc::from("globalThis.src = document.currentScript.src"),
                )],
                modules: Some(Arc::new(BackgroundModules {
                    page_html: Some(html.into()),
                    ..Default::default()
                })),
                storage: None,
            }],
            Limits::default(),
            "Hayate",
            Arc::new(Settings::default()),
            &url::Url::parse("https://example.test/").unwrap(),
            None,
        );
        let mut page = Worlds::realm(
            &Limits::default(),
            "Hayate",
            &Arc::new(Settings::default()),
            &url::Url::parse("https://example.test/").unwrap(),
            None,
        );
        let result = worlds.0[0].with_document(page.dom.as_mut().unwrap(), |realm| {
            realm.evaluate_with_budget("src.endsWith('/lib.js') && document.currentScript === null && !!document.querySelector('#own') && location.protocol === 'moz-extension:'").unwrap()
        });
        assert_eq!(result, Value::Boolean(true));
    }

    #[test]
    fn background_scripts_expose_mv2_apis() {
        let mut worlds = worlds(
            "test",
            r#"
            globalThis.result = [
                typeof browser.privacy,
                typeof browser.browserAction.setBadgeText,
                typeof browser.tabs.query,
                typeof browser.i18n.getMessage,
                typeof browser.runtime.onMessage.addListener,
                typeof browser.webRequest.onBeforeRequest.addListener,
            ].join(',');
            "#,
        );
        let world = &mut worlds.0[0];
        let realm = &mut world.realm;
        let value = realm.evaluate_with_budget("result").unwrap();
        assert_eq!(
            value,
            Value::String("undefined,function,function,function,function,function".into())
        );
    }
}
