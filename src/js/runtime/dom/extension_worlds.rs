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
            if !extension.background.is_empty() {
                let mut realm =
                    Self::realm(&limits, user_agent, &preferences, page_url, web.as_ref());
                realm.extension_context_with_storage(
                    &extension.id,
                    &extension.manifest,
                    extension.storage.clone(),
                );
                realm.reset_budget();
                for source in &extension.background {
                    if realm.steps == 0 {
                        break;
                    }
                    if let Err(error) = realm.evaluate_with_budget(source) {
                        realm.dom.as_mut().unwrap().errors.push(error);
                    }
                }
                let _ = realm.dispatch_extension_event(
                    super::super::extensions_api::EventKind::RuntimeInstalled,
                    Vec::new(),
                );
                let _ = realm.dispatch_extension_event(
                    super::super::extensions_api::EventKind::RuntimeStartup,
                    Vec::new(),
                );
                if let Some(modules) = &extension.modules {
                    if let Some(html) = &modules.page_html {
                        if let Some(dom) = realm.dom.as_mut() {
                            dom.document = crate::html::parse(html);
                            dom.ready = super::ReadyState::Complete;
                        }
                    }
                    let mut loader = ExtensionModuleLoader {
                        files: modules.files.clone(),
                    };
                    let host = crate::extensions::extension_host(&extension.id);
                    for (path, source) in &modules.entries {
                        let url = url::Url::parse(&format!(
                            "moz-extension://{host}/{}",
                            path.trim_start_matches('/')
                        ))
                        .expect("extension module URL");
                        if let Err(error) = realm.run_module_script(
                            url.clone(),
                            Some(url),
                            Some(source),
                            None,
                            &mut loader,
                        ) {
                            realm.dom.as_mut().unwrap().errors.push(error);
                        }
                    }
                }
                result.push(World {
                    kind: WorldKind::Background,
                    id: extension.id.clone(),
                    realm,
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
        self.0.iter().any(|world| world.realm.has_pending_fetch())
    }

    pub(super) fn poll_fetch(&mut self, page: &mut DomState) -> bool {
        let mut changed = false;
        for world in &mut self.0 {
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

    pub(super) fn resize_viewport(&mut self, page: &mut DomState, viewport: crate::css::Viewport) {
        if page.viewport.width == viewport.width && page.viewport.height == viewport.height {
            return;
        }
        for world in &mut self.0 {
            world.with_document(page, |realm| realm.resize_viewport(viewport));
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

    fn module_allowed(&self, _: &url::Url, _: &ScriptPolicy, _: &ScriptAttributes) -> bool {
        true
    }
}

impl World {
    fn with_document<T>(
        &mut self,
        page: &mut DomState,
        evaluate: impl FnOnce(&mut Realm) -> T,
    ) -> T {
        let state = self.realm.dom.as_mut().unwrap();
        state.ready = page.ready;
        state.viewport = page.viewport;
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
        page.errors.extend(state.errors.drain(..).map(|mut error| {
            error.message = format!("Extension {}: {}", self.id, error.message);
            error
        }));
        result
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
                background: vec![Arc::from(background)],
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
    fn background_scripts_expose_mv2_apis() {
        let mut worlds = worlds(
            "test",
            r#"
            globalThis.result = [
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
            Value::String("function,function,function,function,function".into())
        );
    }
}
