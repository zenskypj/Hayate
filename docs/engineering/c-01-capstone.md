# Lab C1: Find the first broken link in the rendering pipeline

This lab starts from one boring bug report: “I click a button, but the color does not change.” You will collect a tree, a pre-click image, a real coordinate-based click, a post-click script value and a post-click image. A successful result on your machine is evidence about this fixture and this build, not complete browser conformance.

**You should be able to:** distinguish parser output from a live DOM, explain why text and a pixel make different assertions, choose a minimal negative control, and write an actionable regression report without using a public site's HTML, account, or network.

## 1. Decide what would count as a pass

The contract: before a click, the visible status says `ready` and the panel is navy. At viewport coordinate `(30, 24)` a click hits the button. The handler changes a class and writes `updated`. After the click, the status changes and the panel becomes teal. There is no network request beyond fetching the local fixture.

```text
bytes → HTML tree ──→ live DOM and listener registration
               └──→ selector match → geometry → paint
                                       │
                         pointer input hits layout box
                                       ↓
                handler → class and text change → paint again
```

Each arrow is a claim. “The HTML arrived” does not imply that a listener ran. “The DOM changed” does not imply that the right rule matched or the new picture was displayed.

## 2. Build the fixture

In a shell at the repository root, choose the Hayate executable you want to test. Use a fresh temporary directory rather than one that holds private files.

```sh
KAZE_BIN="$PWD/target/debug/hayate"
lab="$(mktemp -d)"
cat > "$lab/index.html" <<'HTML'
<!doctype html>
<title>Hayate rendering lab</title>
<style>
body { margin: 16px; }
#toggle { display: block; width: 160px; height: 60px; }
#flag { width: 80px; height: 36px; background: #19386b; color: white; }
#flag.active { background: #087a72; }
</style>
<button id="toggle" type="button">Change color</button>
<div id="flag">ready</div>
<script>
const flag = document.querySelector("#flag");
document.querySelector("#toggle").addEventListener("click", () => {
  flag.classList.add("active");
  flag.textContent = "updated";
});
</script>
HTML
printf 'document.querySelector("#flag").textContent\n' > "$lab/state.js"
"$KAZE_BIN" --parse-html "$lab/index.html" > "$lab/tree.txt"
"$KAZE_BIN" --render-html "$lab/index.html" "$lab/before.png" 1000 800
```

`--parse-html` is a structural check: inspect whether the button and status element landed where you intended. It is not a screenshot or a post-click value. `--render-html` creates the initial visual observation without using a server; the event listener is installed but no click is sent in this example.

## 3. Exercise the interaction

The following harness binds only to loopback and uses an OS-chosen free port. It creates an isolated temporary data directory for the probe and shuts the test server down when done. Adapt the executable path for your platform; this example uses a Linux-style debug build path.

```sh
python3 - "$lab" "$KAZE_BIN" <<'PY'
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
import os, subprocess, sys, threading

root = Path(sys.argv[1])
with ThreadingHTTPServer(("127.0.0.1", 0),
                         partial(SimpleHTTPRequestHandler, directory=root)) as server:
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        with TemporaryDirectory() as profile:
            env = {**os.environ, "XDG_DATA_HOME": profile, "LOCALAPPDATA": profile}
            url = f"http://127.0.0.1:{server.server_port}/index.html"
            args = [sys.argv[2], "--probe-url", url, "--seconds", "1",
                    "--eval-before", str(root / "state.js"), "--click", "30,24",
                    "--eval", str(root / "state.js"), "--shot", str(root / "after.png")]
            run = subprocess.run(args, env=env, check=True, capture_output=True,
                                 text=True, timeout=20)
            print(run.stdout, end="")
            assert 'Pre-evaluated to String("ready")' in run.stdout
            assert 'Evaluated to String("updated")' in run.stdout
    finally:
        server.shutdown()
        worker.join()
PY
```

The CLI's successful exit alone is not the assertion: check the actual evaluation lines. `--probe-url` loads the document, pumps page work for the requested budget, performs the optional pre-evaluation, routes the click through the page hit-testing path, evaluates the final script, and then writes the screenshot. This executable path does not launch the installed GTK UI or verify the packaged page worker.

**Observed with a Kaze v0.1.92 debug build on Linux x86-64:** pre-evaluation `ready`, post-evaluation `updated`, and pixel `(88,95)` changed from RGB `(25,56,107)` to `(8,122,114)`. Compare the first and last image in a viewer. On an environment with Pillow, read the pixel with `Image.open(path).convert("RGB").getpixel((88,95))`. If result dimensions or coordinates shift elsewhere, inspect the actual panel bounds before adding an exact pixel assertion. Avoid sampling text antialiasing or an edge.

## 4. Diagnosing the result

| First wrong observation | Next comparison | Likely layer to inspect, not yet a conclusion |
| --- | --- | --- |
| No expected response or probe cannot open the URL | Verify harness port and requested path, use the local file path to check parser separately | Test setup, network, URL resolution |
| Tree lacks the expected node | Reduce markup and inspect the tree again | Tokenization or tree construction |
| Geometry looks right but pre-state is wrong | Check script error lines and execution timing; inspect how the script reads the node | Script loading, runtime or DOM binding |
| Pre-state is right and post-state has not changed | Check the target position, then compare with a controlled programmatic click as a diagnostic | Hit test versus event dispatch versus the handler |
| Post-state changed but pixel or placement stayed old | Inspect the class value, computed style, boxes and selected sample coordinate | Cascade, invalidation, layout, paint or an incorrect pixel assertion |
| All headless checks pass but installed GUI fails | Retest the same fixture with the tested package and a clean temporary profile | Worker lifecycle, input mapping, display backend or packaging |

Programmatic invocation and a coordinate click are distinct paths. Switching to programmatic invocation in the regression to make it pass silently removes hit-testing from the contract. Retain both if you need to separate two kinds of failure.

### Negative controls and exercises

1. Move the click outside the button in a copy of the harness. The post-state must remain `ready`, and the status panel must remain navy. Change the expected assertion in that copy instead of suppressing it.
2. Remove only the `#flag.active` rule. Predict both observations: the text updates, but there is no teal panel. This small failure shows why a DOM-only test can miss a visual regression.
3. Restore the rule and change only the test viewport of `--render-html`. Explain why an assertion in the fixed 1000×800 `--probe-url` viewport may no longer be a valid pixel coordinate in the other image.
4. Report the earliest failing boundary, exact build and OS, command, fixture contents and a non-sensitive screenshot. Do not turn a failed setup or server challenge into an engine regression by renaming the result.

Implementation routes: [CLI entry and task pump](../../src/main.rs), [browser document dispatch](../../src/browser/mod.rs), [binding and DOM builders](../../src/js/runtime/dom.rs), [layout](../../src/layout), [PNG output](../../src/raster.rs), and [engine-level integration fixtures](../../tests/rust_engine.rs).

---

[日本語](../../docs-ja/engineering/c-01-capstone.md) · [Engineering contents](README.md)
