//! Playback and events of CSS transitions and animations, as scripts see them.
use hayate::js::{Limits, ScriptPage, Value};
use std::time::{Duration, Instant};

fn text(page: &mut ScriptPage, source: &str) -> String {
    match page.evaluate(source).unwrap() {
        Value::String(text) => text.to_string_lossy(),
        other => format!("{other:?}"),
    }
}

/// Runs a page like a window would, until `log` has enough entries.
fn run(html: &str, count: usize) -> String {
    let mut page = ScriptPage::parse(html, Limits::default());
    page.enable_css_animations();
    page.evaluate("window.begin()").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        page.evaluate("getComputedStyle(document.getElementById('a')).opacity; a.offsetWidth")
            .unwrap();
        while page.next_timer_delay() == Some(Duration::ZERO) {
            page.poll_timer();
        }
        let entries = text(&mut page, "String(log.length)");
        if entries.parse::<usize>().unwrap() >= count || Instant::now() > deadline {
            return text(&mut page, "log.join()");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

const LOG: &str = "<!doctype html><script>const log = [];\
    for (const kind of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', \
        'animationstart', 'animationend', 'animationcancel'])\
        document.addEventListener(kind, e => log.push([e.type, e.target.id, e.propertyName || e.animationName, e.elapsedTime].join(' ')));\
    </script>";

#[test]
fn a_transition_from_a_flushed_style_reports_its_end() {
    let log = run(
        &format!(
            "{LOG}<style>#a{{opacity:0;transition:opacity 60ms}}#a.on{{opacity:1}}</style><div id=a>x</div>\
             <script>window.begin = () => {{ a.offsetWidth; a.className = 'on'; }}</script>"
        ),
        3,
    );
    assert_eq!(
        log,
        "transitionrun a opacity 0,transitionstart a opacity 0,transitionend a opacity 0.06"
    );
}

#[test]
fn an_animation_added_later_plays_from_its_start() {
    let log = run(
        &format!(
            "{LOG}<style>@keyframes fade{{from{{opacity:0}}}}.on{{animation:fade 80ms}}</style><div id=a>x</div>\
             <script>window.begin = () => {{\
                 const until = performance.now() + 120; while (performance.now() < until);\
                 a.className = 'on';\
                 log.push(getComputedStyle(a).opacity < 0.5);\
             }}</script>"
        ),
        3,
    );
    assert_eq!(
        log,
        "true,animationstart a fade 0,animationend a fade 0.08"
    );
}
