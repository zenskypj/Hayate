use crate::hash::HashSet;
use std::sync::Arc;

use encoding_rs::Encoding;
use url::Url;

use crate::{
    css::{
        Component, Rule, Stylesheet, Token, import_prelude, layer_block, layer_statement,
        parse_isolated_stylesheet, parse_selector_list, parse_stylesheet, stylesheet_url,
    },
    resources::StylesheetResource,
};

use super::{Kind, Load, resource_address};

const MAX_IMPORT_DEPTH: usize = 12;

struct Imports {
    active: HashSet<Url>,
    secure: bool,
}

impl Load<'_> {
    pub(super) fn load_stylesheet(
        &mut self,
        address: Url,
        encoding: &'static Encoding,
        secure: bool,
    ) -> Option<StylesheetResource> {
        let mut imports = Imports {
            active: HashSet::default(),
            secure,
        };
        let sheet = self.fetch_stylesheet(address, encoding, &mut imports)?;
        Some(StylesheetResource {
            sheet: Arc::new(sheet),
            inline_source: None,
        })
    }

    pub(super) fn inline_stylesheet(
        &mut self,
        text: &str,
        base: &Url,
        encoding: &'static Encoding,
        secure: bool,
    ) -> Option<StylesheetResource> {
        let mut imports = Imports {
            active: HashSet::default(),
            secure,
        };
        let sheet = self.expand_stylesheet(text, base, encoding, &mut imports)?;
        Some(StylesheetResource {
            sheet: Arc::new(sheet),
            inline_source: Some(Arc::from(text)),
        })
    }

    fn fetch_stylesheet(
        &mut self,
        mut address: Url,
        encoding: &'static Encoding,
        imports: &mut Imports,
    ) -> Option<Stylesheet> {
        address.set_fragment(None);
        if imports.active.len() >= MAX_IMPORT_DEPTH || imports.active.contains(&address) {
            return None;
        }
        let mut response = self.fetch(address, Kind::Stylesheet, imports.secure).ok()?;
        if response.media.mime != "text/css" {
            return None;
        }
        response.url.set_fragment(None);
        if !imports.active.insert(response.url.clone()) {
            return None;
        }
        let (source, encoding) = response.media.css(&response.data, encoding);
        let result = self.expand_stylesheet(&source, &response.url, encoding, imports);
        imports.active.remove(&response.url);
        result
    }

    fn expand_stylesheet(
        &mut self,
        source: &str,
        base: &Url,
        encoding: &'static Encoding,
        imports: &mut Imports,
    ) -> Option<Stylesheet> {
        let mut sheet = if self.network.isolate_stylesheets {
            match parse_isolated_stylesheet(source) {
                Ok(sheet) => sheet,
                Err(error) => {
                    eprintln!("Hayate stylesheet worker: {error}");
                    return None;
                }
            }
        } else {
            parse_stylesheet(source)
        };
        let mut imports_allowed = true;
        let mut saw_import = false;
        sheet.rules = sheet
            .rules
            .into_iter()
            .filter_map(|rule| match rule {
                Rule::At {
                    name,
                    prelude,
                    block: None,
                } if name.eq_ignore_ascii_case("import") => {
                    if !imports_allowed {
                        return None;
                    }
                    let import = import_prelude(&prelude)?;
                    saw_import = true;
                    if !import.enabled {
                        return None;
                    }
                    let url = resource_address(base, import.path)?;
                    let sheet = self
                        .fetch_stylesheet(url, encoding, imports)
                        .unwrap_or_default();
                    Some(Rule::Imported {
                        layer: import.layer,
                        media: import.media.to_vec(),
                        sheet: Arc::new(sheet),
                    })
                }
                mut rule => {
                    if ends_imports(&rule, saw_import) {
                        imports_allowed = false;
                    }
                    match &mut rule {
                        Rule::Qualified { block, .. }
                        | Rule::At {
                            block: Some(block), ..
                        } => {
                            resolve_urls(block, base);
                        }
                        _ => {}
                    }
                    Some(rule)
                }
            })
            .collect();
        Some(sheet)
    }
}

fn resolve_urls(values: &mut [Component], base: &Url) {
    for component in values {
        if matches!(component, Component::Token(Token::Url(_)))
            || matches!(component, Component::Function { name, .. } if name.eq_ignore_ascii_case("url"))
        {
            if let Some((url, _)) = stylesheet_url(std::slice::from_ref(component))
                && !url.starts_with('#')
                && let Ok(url) = base.join(url)
            {
                *component = Component::Token(Token::Url(url.into()));
            }
        } else if let Component::Block { values, .. }
        | Component::Function {
            arguments: values, ..
        } = component
        {
            resolve_urls(values, base);
        }
    }
}

fn ends_imports(rule: &Rule, saw_import: bool) -> bool {
    match rule {
        Rule::Qualified { prelude, .. } => parse_selector_list(prelude).is_some(),
        Rule::At {
            name,
            block,
            prelude,
        } => {
            let name = name.to_ascii_lowercase();
            match name.as_str() {
                "namespace" => block.is_none() && valid_namespace_prelude(prelude),
                "layer" => match block {
                    Some(_) => layer_block(prelude).is_some(),
                    None => saw_import && layer_statement(prelude).is_some(),
                },
                "media"
                | "supports"
                | "container"
                | "scope"
                | "page"
                | "font-face"
                | "keyframes"
                | "property"
                | "counter-style"
                | "font-feature-values"
                | "font-palette-values"
                | "starting-style" => block.is_some(),
                _ => false,
            }
        }
        Rule::Imported { .. } => false,
    }
}

fn valid_namespace_prelude(prelude: &[Component]) -> bool {
    let next = prelude
        .iter()
        .position(|item| !matches!(item, Component::Token(Token::Whitespace)));
    let Some(next) = next else { return false };
    let start = next + usize::from(matches!(prelude[next], Component::Token(Token::Ident(_))));
    stylesheet_url(&prelude[start..]).is_some_and(|(_, tail)| tail.is_empty())
}

impl Load<'_> {
    /// Fetch distinct linked sheets concurrently. The caller installs them in DOM order.
    pub(super) fn parallel_stylesheets(
        &self,
        _document: &crate::html::Document,
        pending: &[(crate::html::NodeId, super::AssetSource)],
        sheets: &mut crate::hash::HashMap<Url, Option<StylesheetResource>>,
        encoding: &'static Encoding,
        secure: bool,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // Extension callbacks and frame policies belong to the document thread.
        if !self.network.progressive_images
            || self.frame.is_some()
            || self.filter.as_ref().is_some_and(|f| !f.is_empty())
        {
            return;
        }
        let mut seen = HashSet::default();
        let urls: Vec<_> = pending
            .iter()
            .filter_map(|(_, source)| {
                let super::AssetSource::Stylesheet(url) = source else {
                    return None;
                };
                (!sheets.contains_key(url) && seen.insert(url)).then_some(url)
            })
            .collect();
        if urls.len() < 2 {
            return;
        }
        let next = AtomicUsize::new(0);
        let next = &next;
        let urls = &urls;
        let (network, cancel, deadline) = (self.network, self.cancel, self.deadline);
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 0..urls.len().min(4) {
                let (rules, initiator, site, preferences, budget) = (
                    self.rules.clone(),
                    self.initiator.clone(),
                    self.site.clone(),
                    self.preferences.clone(),
                    self.requests_left.clone(),
                );
                if let Ok(worker) = std::thread::Builder::new()
                    .name("hayate-css-load".into())
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        crate::css::set_prefers_dark(matches!(
                            preferences.theme,
                            super::Theme::Dark
                        ));
                        let mut load = Load {
                            network,
                            cancel,
                            deadline,
                            initiator,
                            site,
                            preferences,
                            rules,
                            requests_left: budget,
                            filter: None,
                            #[cfg(any(
                                target_os = "android",
                                windows,
                                all(target_os = "linux", target_arch = "x86_64")
                            ))]
                            media_sources: None,
                            frame: None,
                            image_referrer: super::referrer::Policy::None,
                        };
                        let mut results = Vec::new();
                        while !cancel.load(Ordering::Relaxed)
                            && std::time::Instant::now() < deadline
                        {
                            let Some(&url) = urls.get(next.fetch_add(1, Ordering::Relaxed)) else {
                                break;
                            };
                            results.push((
                                url.clone(),
                                load.load_stylesheet(url.clone(), encoding, secure),
                            ));
                        }
                        results
                    })
                {
                    workers.push(worker);
                }
            }
            // The document thread owns the Pango map used by layout. Use
            // only time we would otherwise spend joining remote CSS loads.
            #[cfg(any(target_os = "linux", windows))]
            if network.interactive
                && !workers.is_empty()
                && urls
                    .iter()
                    .any(|url| matches!(url.scheme(), "http" | "https"))
            {
                crate::raster::prepare_language_fonts(_document, || {
                    cancel.load(Ordering::Relaxed)
                        || std::time::Instant::now() >= deadline
                        || workers.iter().all(|worker| worker.is_finished())
                });
            }
            for worker in workers {
                if let Ok(results) = worker.join() {
                    sheets.extend(results);
                }
            }
        });
    }
}
