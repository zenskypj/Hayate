#!/usr/bin/env python3
"""Record public YouTube DOM and playback samples in fresh Hayate profiles."""
import argparse
import json
import os
import re
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

PAGES = {
    "watch": "watch?v=jNQXAC9IVRw",
    "home": "",
    "search": "results?search_query=rust+programming",
    "channel": "@YouTube",
    "streams": "@YouTube/streams",
    "videos": "@YouTube/videos",
}

# --eval-before runs after the first pump. Continue sampling during the second
# pump so delayed hydration and transient controls are visible in the record.
SAMPLE = """(() => {
    const count = s => document.querySelectorAll(s).length;
    function rect(node) {
        if (!node) return null;
        const r = node.getBoundingClientRect();
        return [r.x, r.y, r.width, r.height].map(Math.round);
    }
    function centerHits(node) {
        if (!node) return null;
        const r = node.getBoundingClientRect();
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return !!hit && node.contains(hit);
    }
    function sample() {
        const video = document.querySelector('video');
        const section = document.querySelector('ytd-comments ytd-item-section-renderer');
        const items = section?.polymerController?.data?.contents;
        const skip = document.querySelector(
            '.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern');
        console.log('YT_SAMPLE', JSON.stringify({
            ms: Math.round(performance.now()),
            icons: count('yt-icon'), iconsWithSvg: count('yt-icon svg'),
            actions: count('#actions svg'), images: count('img[src]'),
            headers: count('#page-header yt-page-header-view-model'),
            results: count('ytd-video-renderer'), tiles: count('ytd-rich-item-renderer'),
            links: count('a[href*="/watch"]'), metadata: count('ytd-watch-metadata'),
            commentData: items?.filter(item => !!item.commentThreadRenderer).length ?? null,
            comments: count('ytd-comment-thread-renderer'),
            commentBodies: count('ytd-comment-thread-renderer #content-text'),
            player: rect(document.querySelector('#movie_player')), skip: rect(skip),
            skipHit: centerHits(skip), scrollY: window.scrollY,
            media: video && [video.currentTime, video.readyState, video.videoWidth, video.videoHeight]
        }));
    }
    sample();
    setInterval(sample, 3000);
})()"""


def probe(binary, out, name, seconds, watch_id=None, scroll_watch=False):
    path = f"watch?v={watch_id}" if name == "watch" and watch_id else PAGES[name]
    with TemporaryDirectory(dir=out) as temp:
        profile = Path(temp).resolve()
        env = dict(os.environ, HOME=temp, XDG_DATA_HOME=temp, XDG_CACHE_HOME=temp,
                   XDG_CONFIG_HOME=temp, TMPDIR=temp)
        script = profile / "sample.js"
        scroll = ";setTimeout(() => window.scrollTo(0, 610), 3500)"
        script.write_text(SAMPLE + (scroll if name == "watch" and scroll_watch else ""))
        end = profile / "end.js"
        end.write_text("void 0")
        process = subprocess.run(
            [binary, "--probe-url", "https://www.youtube.com/" + path,
             "--seconds", str(seconds), "--eval-before", script, "--eval", end,
             "--shot", out / (name + ".png")],
            env=env, capture_output=True, timeout=seconds * 2 + 100, check=True,
        )
        prefix = b"console: YT_SAMPLE "
        samples = [json.loads(line[len(prefix):]) for line in process.stdout.splitlines()
                   if line.startswith(prefix)]
        if not samples:
            raise RuntimeError(f"No DOM samples for {name}")
        (out / (name + ".json")).write_text(json.dumps(samples, indent=2) + "\n")
        print(name, samples[-1], flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/hayate"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--seconds", type=int, default=25, help="seconds per pump")
    parser.add_argument("--pages", choices=PAGES, nargs="+", default=list(PAGES))
    parser.add_argument("--watch-id", help="public video ID for the watch probe")
    parser.add_argument("--scroll-watch", action="store_true", help="scroll to load comments")
    args = parser.parse_args()
    if args.watch_id and not re.fullmatch(r"[A-Za-z0-9_-]{11}", args.watch_id):
        parser.error("--watch-id must be an 11-character video ID")
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    for name in args.pages:
        probe(args.binary.resolve(), out, name, args.seconds, args.watch_id, args.scroll_watch)


if __name__ == "__main__":
    main()
