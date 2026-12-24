//! The setup UI and the Chrome design preview share the same wizard. Only
//! this page can submit changes, through the normal trusted settings route.
use super::{Settings, SettingsView, escape_markup, groups};
use crate::hash::HashMap;
use crate::{browser::Page, html::Document, resources::RasterImage};
use std::sync::Arc;

const CSS: &str = include_str!("../../../examples/setup/setup.css");
const PREFERENCES: &str = include_str!("../../../examples/setup/preferences.js");
const WIZARD: &str = include_str!("../../../examples/setup/setup.js");
const BIRD: &str = include_str!("../../../examples/setup/bird.js");
const WATER: &str = include_str!("../../../examples/setup/water.js");

pub(super) fn html(view: &SettingsView, saved: &Settings) -> String {
    let mut settings = view.draft.as_ref().unwrap_or(saved).clone();
    if let Some(url) = &view.draft_search_url {
        settings.custom_search_url = Some(url.clone());
    }
    // Never interpolate a profile string into script syntax or HTML.
    let config = serde_json::json!({
        "settings":settings,
        "sets":super::store::sets(),
        "finished":view.setup_finished,
        "error":view.draft.as_ref().and(view.feedback),
        "errorStep":if view.draft_search_url.is_some() {8} else if settings.ui_font != saved.ui_font {3} else {14},
        "localFonts":crate::fonts::installed_names(),
        "googleFonts":crate::fonts::ui::google_names(),
        "zones":jiff::tz::db().available().map(|zone|zone.to_string()).collect::<Vec<_>>(),
    }).to_string().replace('<', "\\u003c");
    let mut fields = String::new();
    if !view.setup_finished {
        // Reuse the ordinary settings controls, including their submitted
        // values and range checks. Keep IDs distinct from the live editors.
        for group in groups(&settings, view.draft_search_url.as_deref(), &[]) {
            if matches!(
                group.id,
                "interface" | "modules" | "data" | "module_extensions" | "reset" | "setup"
            ) {
                continue;
            }
            fields.push_str(&group.body);
        }
        for (name, _, _) in settings.modules.entries() {
            fields.push_str(&format!(r#"<input type="hidden" name="{name}">"#));
        }
        for id in [
            "horizontal_tab_width",
            "vertical_tab_width",
            "language",
            "time_zone",
        ] {
            fields = fields.replace(&format!("id=\"{id}\""), &format!("id=\"stored-{id}\""));
        }
        fields.push_str(r#"<input type="hidden" name="setup_character"><input type="hidden" name="assistant_width">"#);
    }
    use crate::browser::settings::UiLanguage;
    let mut languages =
        String::from(r#"<div class="languages" role="group" aria-label="Language / 日本語">"#);
    for (option, key, label) in [
        (
            UiLanguage::System,
            "system",
            crate::ui!("端末に従う", "Use device language"),
        ),
        (UiLanguage::Ja, "ja", "日本語"),
        (UiLanguage::En, "en", "English"),
    ] {
        let current = settings.ui_language == option;
        languages.push_str(&format!(r#"<a aria-current="{current}" href="hayate:settings?setup=1&amp;ui_language={key}">{label}</a>"#));
    }
    languages.push_str("</div>");
    macro_rules! render {
        ($template:expr) => {
            format!(
                $template,
                lang = crate::ui!("ja", "en"),
                languages = languages,
                style = CSS,
                layout = include_str!("setup/layout.css"),
                fields = fields,
                config = config,
                bridge = crate::ui!(
                    include_str!("setup/bridge.js"),
                    include_str!(concat!(env!("OUT_DIR"), "/bridge.js"))
                ),
                prefs = crate::ui!(
                    PREFERENCES,
                    include_str!(concat!(env!("OUT_DIR"), "/preferences.js"))
                ),
                wizard = crate::ui!(WIZARD, include_str!(concat!(env!("OUT_DIR"), "/setup.js"))),
                bird = BIRD,
                water = crate::ui!(WATER, include_str!(concat!(env!("OUT_DIR"), "/water.js"))),
                title = if view.setup_finished {
                    crate::ui!("セットアップ完了", "Setup complete")
                } else {
                    crate::ui!("Hayate へようこそ", "Welcome to Hayate")
                },
                status = escape_markup(view.feedback.unwrap_or("")),
            )
        };
    }
    crate::ui!(
        render!(include_str!("setup/page.html")),
        render!(include_str!(concat!(env!("OUT_DIR"), "/page.html")))
    )
}

impl Page {
    pub(in crate::browser) fn install_setup_sounds(&mut self) {
        self.document.install_buffers(
            "hayateSounds",
            &[
                ("flight", include_bytes!("setup/flight.wav")),
                ("glow", include_bytes!("setup/glow.wav")),
                ("touch", include_bytes!("setup/touch.wav")),
                ("touch-b", include_bytes!("setup/touch-b.wav")),
                ("touch-c", include_bytes!("setup/touch-c.wav")),
            ],
        );
    }

    // Setup has only bundled images. Associate them with the current DOM nodes
    // without copying image bytes into HTML or resolving URLs during animation.
    pub(in crate::browser) fn refresh_setup_images(&mut self) {
        let doc = self.document.document();
        let images = &mut self.resources.images;
        // Decode the large backgrounds concurrently on first open. Leave the
        // fourth to this thread and fall back to inline decoding if needed.
        let mut backgrounds = HashMap::default();
        if images.is_empty() {
            for key in ["dark", "day_portrait", "night_portrait"] {
                if let Ok(worker) = std::thread::Builder::new().spawn(move || artwork(key)) {
                    backgrounds.insert(key, worker);
                }
            }
        }
        let mut next = HashMap::default();
        let mut changed = false;
        for (node, element) in doc.walk(Document::ROOT) {
            if element.name() != Some("img") {
                continue;
            }
            let Some(key) = element.attribute("data-art") else {
                continue;
            };
            if let Some(image) = images.get(&node) {
                next.insert(node, Arc::clone(image));
                continue;
            }
            let reused = images.iter().chain(next.iter()).find_map(|(id, image)| {
                (doc.node(*id).attribute("data-art") == Some(key)).then(|| Arc::clone(image))
            });
            if let Some(image) = reused.or_else(|| {
                backgrounds
                    .remove(key)
                    .and_then(|worker| worker.join().ok().flatten())
                    .or_else(|| artwork(key))
                    .map(Arc::new)
            }) {
                changed = true;
                next.insert(node, image);
            }
        }
        if changed || images.len() != next.len() {
            *images = next;
            self.document.set_resources(&self.resources);
        }
    }
}

fn artwork(key: &str) -> Option<RasterImage> {
    RasterImage::decode(match key {
        "light" => include_bytes!("setup/light.jpg"),
        "day_portrait" => include_bytes!("setup/light-portrait.jpg"),
        "dark" => include_bytes!("setup/dark.jpg"),
        "night_portrait" => include_bytes!("setup/dark-portrait.jpg"),
        "logo" => include_bytes!("setup/logo.png"),
        "far" => include_bytes!("setup/far.png"),
        "body" => include_bytes!("setup/body.png"),
        "near" => include_bytes!("setup/near.png"),
        "avatar-0" => Settings::avatar(0),
        "avatar-1" => Settings::avatar(1),
        "avatar-2" => Settings::avatar(2),
        _ => return None,
    })
}
