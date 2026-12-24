//! Bundled paper-plane game, also offered on failed desktop navigations.
use super::{Page, Settings, internal};
use std::{fs, io::Write, path::Path, sync::Arc};
use url::Url;

pub(super) const URL: &str = "hayate:flight";

pub(super) fn connection_failure(error: &ureq::Error) -> bool {
    use std::io::ErrorKind::*;
    match error {
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound | ureq::Error::Timeout(_) => true,
        ureq::Error::Io(e) => matches!(
            e.kind(),
            ConnectionRefused
                | ConnectionReset
                | NetworkDown
                | NetworkUnreachable
                | HostUnreachable
                | TimedOut
                | NotConnected
        ),
        _ => false,
    }
}

fn best(dir: &Path) -> u32 {
    fs::read_to_string(dir.join("flight.score"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn save(dir: &Path, score: u32) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    // Different tabs can finish at the same time.
    let lock = fs::File::options()
        .create(true)
        .append(true)
        .open(dir.join("flight.lock"))?;
    lock.lock()?;
    if score > best(dir) {
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        write!(temp, "{score}")?;
        temp.persist(dir.join("flight.score"))?;
    }
    Ok(())
}

impl Page {
    pub(crate) fn is_flight(&self) -> bool {
        self.url.as_str() == URL
    }

    pub(crate) fn save_flight_score(&mut self) {
        if !self.is_flight() {
            return;
        }
        let doc = self.document();
        let Some(score) = doc
            .element_by_id("flight")
            .and_then(|id| doc.node(id).attribute("data-record"))
            .and_then(|s| s.parse::<u32>().ok())
        else {
            return;
        };
        let _ = self
            .scripts()
            .evaluate("document.getElementById('flight').removeAttribute('data-record')");
        if let Some(dir) = crate::desktop::page_profile_directory()
            && let Err(error) = save(&dir, score)
        {
            eprintln!("Hayate Flight: {error}");
        }
    }
}

pub(super) fn page(settings: Arc<Settings>, retry: Option<&Url>) -> Page {
    let colors = internal::appearance_palette(&settings);
    let score = crate::desktop::page_profile_directory()
        .as_deref()
        .map_or(0, best);
    let warning = retry.map_or_else(String::new, |url| {
        let href = internal::escape_markup(url.as_str());
        let host = internal::escape_markup(url.host_str().unwrap_or_default());
        crate::ui_format!(
            r#"<aside>{host} に接続できません。ネットワーク接続を確認してください。 <a href="{href}">再試行</a></aside>"#,
            r#"<aside>Could not reach {host}. Check your network connection. <a href="{href}">Retry</a></aside>"#
        )
    });
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><meta charset="utf-8"><title>Hayate Flight</title>
<style>
body{{background:{bg};color:{text};font:16px sans-serif;margin:0;padding:24px}}
main{{max-width:720px;margin:0 auto}} a{{color:{accent}}}
aside{{border:1px solid {border};padding:16px;border-radius:12px;margin-bottom:20px}}
h1{{font-size:28px;margin:20px 0 12px}}
canvas{{background:linear-gradient(180deg,#175b9c,#56bae2 60%,#ffebbd);display:block;width:100%;height:auto;border-radius:18px;cursor:pointer}}
p{{line-height:1.6;margin:12px 0}}#status{{font-weight:bold}}
</style><body><main>{warning}<a href="hayate:settings?section=games">‹ {games}</a>
<h1>Hayate Flight</h1>
<canvas id="flight" width="720" height="360" data-best="{score}" aria-label="Hayate Flight"></canvas>
<p id="status" role="status"></p><p>{help}</p>
</main><script>{script}</script></body></html>"#,
        lang = crate::ui!("ja", "en"),
        bg = colors.background,
        text = colors.text,
        accent = colors.accent,
        border = colors.border,
        games = crate::ui!("ゲーム", "Games"),
        help = crate::ui!(
            "スペースキーか画面を押すと上昇し、離すと下降します。雷雲と上下の端を避け、金色のリングで +50 点。P キーで一時停止。",
            "Hold Space or press the sky to climb. Release to descend. Avoid storm clouds and the edges. Golden rings add 50 points. Press P to pause."
        ),
        script = include_str!("internal/flight.js")
    );
    let mut page = Page::internal(Url::parse(URL).unwrap(), html);
    page.preferences = settings;
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        browser::{Network, address},
        js::Value,
    };
    use std::sync::atomic::AtomicBool;

    #[test]
    fn flight_keeps_the_highest_score() {
        let profile = tempfile::tempdir().unwrap();
        for score in [43, 105, 87] {
            save(profile.path(), score).unwrap();
        }
        assert_eq!(best(profile.path()), 105);
    }

    #[test]
    fn flight_controls_and_restart() {
        crate::fonts::initialize();
        let mut game = Network::default()
            .load(address(URL).unwrap(), &AtomicBool::new(false))
            .unwrap();
        let canvas = game.document().element_by_id("flight").unwrap();
        let js = game.scripts();
        assert!(js.errors().is_empty(), "{:?}", js.errors());
        assert!(js.next_timer_delay().is_none());
        js.pointer_event(canvas, "pointerdown", [100., 100.], true);
        assert!(js.next_timer_delay().is_some(), "{:?}", js.errors());
        js.pointer_event(canvas, "pointerup", [100., 100.], false);
        js.evaluate("window.dispatchEvent(new Event('blur'))")
            .unwrap();
        assert!(js.next_timer_delay().is_none());
        js.evaluate("window.dispatchEvent(new KeyboardEvent('keydown',{key:' '}))")
            .unwrap();
        assert!(js.next_timer_delay().is_some());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Some(delay) = js.next_timer_delay() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(delay);
            js.poll_timer();
        }
        assert!(js.errors().is_empty(), "{:?}", js.errors());
        assert_eq!(
            js.evaluate("const result = document.getElementById('status').textContent; result.includes('点') || result.includes('pts')").unwrap(),
            Value::Boolean(true)
        );
        js.pointer_event(canvas, "pointerdown", [100., 100.], true);
        assert!(js.next_timer_delay().is_some());
    }
}
