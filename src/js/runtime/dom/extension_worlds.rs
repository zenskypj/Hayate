use std::{mem, sync::Arc, time::Duration};

use super::{ContentScripts, DomState, Limits, NodeId, ObjectId, Realm, RunAt, Value};

#[derive(Default)]
pub(super) struct Worlds(Vec<World>);

struct World {
    id: Arc<str>,
    realm: Realm,
    pending: Vec<(RunAt, Arc<str>)>,
    initial_steps: usize,
}

impl Worlds {
    pub(super) fn new(
        extensions: Vec<ContentScripts>, limits: Limits, user_agent: &str,
        preferences: Arc<crate::browser::settings::Settings>,
    ) -> Self {
        let steps = limits.steps / extensions.len().max(1);
        let limits = Limits {
            steps,
            allocations: limits.allocations.min(40_000),
            ..limits
        };
        Self(
            extensions
                .into_iter()
                .map(|extension| {
                    let mut realm = Realm::new(limits);
                    realm.install_dom(user_agent, preferences.clone());
                    realm.install_timers();
                    realm.extension_context_with_storage(
                        &extension.id,
                        &extension.manifest,
                        extension.storage,
                    );
                    World {
                        id: extension.id,
                        realm,
                        pending: extension.scripts,
                        initial_steps: steps,
                    }
                })
                .collect(),
        )
    }

    pub(super) fn run_at(&mut self, page: &mut DomState, phase: RunAt) {
        for world in &mut self.0 {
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
            world.with_document(page, |realm| {
                realm.reset_budget();
                realm.dispatch_listeners(ObjectId(0), "load", false);
            });
        }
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
    use crate::{
        css::Viewport,
        html::Document,
        js::runtime::dom::{ParserResources, ScriptPage},
        resources::Resources,
    };

    struct Loader(Vec<ContentScripts>);
    impl ParserResources for Loader {
        fn script(
            &mut self,
            _: &Document,
            _: &str,
            _: &crate::browser::script_policy::ScriptPolicy,
            _: &crate::browser::script_policy::ScriptAttributes,
        ) -> Option<String> {
            None
        }

        fn styles(&mut self, _: &Document) -> Resources {
            Resources::default()
        }

        fn content_scripts(&self) -> Vec<ContentScripts> {
            self.0
                .iter()
                .map(|data| ContentScripts {
                    id: data.id.clone(),
                    manifest: data.manifest.clone(),
                    scripts: data.scripts.clone(),
                    storage: data.storage.clone(),
                })
                .collect()
        }
    }

    #[test]
    fn extension_worlds_share_dom_and_keep_script_bindings_separate() {
        let loader = Loader(vec![
            ContentScripts {
                id: Arc::from("first"),
                storage: None,
                manifest: Arc::from(r#"{"name":"Test"}"#),
                scripts: vec![
                    (
                        RunAt::DocumentStart,
                        Arc::from(
                            "let secret = 'first'; document.addEventListener('DOMContentLoaded', () => document.querySelector('p').setAttribute('data-start', secret));",
                        ),
                    ),
                    (
                        RunAt::DocumentEnd,
                        Arc::from(
                            "document.querySelector('p').setAttribute('data-end', typeof siteVariable);",
                        ),
                    ),
                    (
                        RunAt::DocumentIdle,
                        Arc::from(
                            "document.querySelector('p').addEventListener('click', () => document.querySelector('p').setAttribute('data-click', browser.runtime.getManifest().name));",
                        ),
                    ),
                ],
            },
            ContentScripts {
                id: Arc::from("second"),
                storage: None,
                manifest: Arc::from("{}"),
                scripts: vec![(
                    RunAt::DocumentIdle,
                    Arc::from(
                        "document.querySelector('p').setAttribute('data-second', typeof secret);",
                    ),
                )],
            },
        ]);
        let mut page = ScriptPage::parse_with_loader(
            "<p id='result'></p><script>let siteVariable = 42; document.querySelector('p').setAttribute('data-site', typeof browser)</script>",
            Limits::default(),
            None,
            None,
            Viewport::default(),
            loader,
        );
        assert!(page.errors().is_empty(), "{:?}", page.errors());
        let id = page.document().element_by_id("result").unwrap();
        assert!(page.click(id).unwrap());
        let node = page.document().node(id);
        assert_eq!(node.attribute("data-start"), Some("first"));
        assert_eq!(node.attribute("data-end"), Some("undefined"));
        assert_eq!(node.attribute("data-second"), Some("undefined"));
        assert_eq!(node.attribute("data-site"), Some("undefined"));
        assert_eq!(node.attribute("data-click"), Some("Test"));
    }
}
