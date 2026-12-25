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
    assert_eq!(log, "true,animationstart a fade 0,animationend a fade 0.08");
}

#[test]
fn streamed_text_reveals_do_not_exhaust_script_timers() {
    use hayate::{css::Viewport, layout::FragmentKind, raster::RasterMeasurer};
    // One short effect per span, as in a progressively rendered answer. The
    // page needs its ordinary timer slots for subsequent network requests.
    let mut page = ScriptPage::parse(
        r#"<!doctype html><body><main></main><script>
        const main = document.querySelector('main');
        let settled = 0, events = 0, next = false, outOfOrder = false;
        for (let i = 0; i < 1024; ++i) {
            const word = document.createElement('span');
            word.style.cssText = 'opacity:0;pointer-events:none';
            word.textContent = i === 1023 ? '回答完了' : '文';
            main.appendChild(word);
            const effect = word.animate([{opacity:0},{opacity:1}], {duration:100,fill:'forwards'});
            let resolved = false;
            effect.finished.then(() => { resolved = true; ++settled; });
            effect.onfinish = () => { if (!resolved) outOfOrder = true; ++events; };
        }
        setTimeout(() => next = true, 0);
        </script>"#,
        Limits {
            steps: 20_000_000,
            allocations: 2_000_000,
            ..Limits::default()
        },
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Some(delay) = page.next_timer_delay() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(delay.min(Duration::from_millis(10)));
        page.poll_timer();
    }
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert_eq!(
        text(&mut page, "[settled,events,next,outOfOrder].join()"),
        "1024,1024,true,false"
    );
    let layout = page.render_layout(
        Viewport {
            width: 1280.,
            height: 800.,
        },
        &mut RasterMeasurer::new().unwrap(),
    );
    assert!(layout.fragments().any(|(_, fragment)| matches!(
        &fragment.kind, FragmentKind::Text(t) if t.color.3 > 0 && t.text.contains("回答完了")
    )));
}

#[test]
fn playback_runs_with_a_full_timer_queue_and_keeps_task_order() {
    let mut page = ScriptPage::parse(
        r#"<body><div></div><script>
        const log = [], timers = [];
        for (let i = 0; i < 255; ++i) timers.push(setTimeout(() => {}, 60000));
        setTimeout(() => log.push("first"), 0);
        try { setTimeout(() => {}, 0); } catch (e) { log.push(e.name); }
        const effect = document.querySelector("div").animate([{opacity:0}, {opacity:1}], 0);
        effect.finished.then(() => log.push("promise"));
        effect.onfinish = () => log.push("event");
        timers.forEach(handle => clearTimeout(handle));
        setTimeout(() => log.push("last"), 0);
        </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    for _ in 0..4 {
        page.poll_timer();
    }
    assert_eq!(
        text(&mut page, "log.join()"),
        "RangeError,promise,first,event,last"
    );
}
