//! Run with cargo run --release --example bench_setup. Uses no remote sites.
//! Times CPU-side work through layout, excluding rasterization and presentation.
use hayate::{
    browser::{Network, Page, address},
    css::Viewport,
    raster::RasterMeasurer,
};
use std::{hint::black_box, sync::atomic::AtomicBool, time::Instant};
const VIEW: Viewport = Viewport {
    width: 1152.,
    height: 720.,
};
const CANCEL: AtomicBool = AtomicBool::new(false);
fn run(net: &Network, page: &mut Page, m: &mut RasterMeasurer, label: &str, n: usize, js: &str) {
    let mut results = vec![];
    for i in 0..n + 3 {
        let start = Instant::now();
        if !js.is_empty() {
            page.scripts().evaluate(js).unwrap();
        }
        let script = start.elapsed();
        net.refresh_assets(page, &CANCEL);
        let refresh = start.elapsed();
        black_box(page.render_layout(VIEW, m, 1.));
        let total = start.elapsed();
        if i >= 3 {
            results.push((total, script, refresh - script, total - refresh));
        }
    }
    results.sort_unstable();
    let (total, script, assets, layout) = results[n / 2];
    println!(
        "{label:15} median {total:7.2?}  (script {script:7.2?}, assets {assets:7.2?}, layout {layout:7.2?}) p90 {:7.2?}",
        results[n * 9 / 10].0
    );
    assert!(
        page.scripts().errors().is_empty(),
        "{:?}",
        page.scripts().errors()
    );
}
fn main() {
    hayate::fonts::initialize();
    let net = Network::default();
    let net = net.with_viewport(VIEW);
    let mut m = RasterMeasurer::new().unwrap();
    let mut starts = vec![];
    let mut open = || {
        let start = Instant::now();
        let mut p = net
            .load(address("hayate:settings?setup=1").unwrap(), &CANCEL)
            .unwrap();
        black_box(p.render_layout(VIEW, &mut m, 1.));
        starts.push(start.elapsed());
        p
    };
    for _ in 0..4 {
        open();
    }
    let mut page = open();
    starts.sort_unstable();
    println!("setup load + first layout median {:.2?}", starts[2]);
    run(&net, &mut page, &mut m, "setup idle", 25, "");
    page.scripts().evaluate("let cursorX=100; const move=()=>document.querySelector('#welcome').dispatchEvent(new PointerEvent('pointermove',{pointerId:1,pointerType:'mouse',isPrimary:true,clientX:++cursorX,clientY:230,bubbles:true}));").unwrap();
    run(&net, &mut page, &mut m, "cursor", 48, "move()");
    page.scripts()
        .evaluate("root.classList.add('still');go(1)")
        .unwrap();
    run(
        &net,
        &mut page,
        &mut m,
        "setup step",
        24,
        "go(step===1?5:1)",
    );
    if let Some(site) = std::env::args().nth(1) {
        let mut web = net.load(address(&site).unwrap(), &CANCEL).unwrap();
        web.scripts()
            .evaluate("let i=0;const el=document.getElementById('move');")
            .unwrap();
        run(
            &net,
            &mut web,
            &mut m,
            "web animation",
            50,
            "el.style.transform='translateX('+(++i)+'px)'",
        );
    }
}
