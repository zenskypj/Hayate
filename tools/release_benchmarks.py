#!/usr/bin/env python3
"""Render completed Hayate conformance and headless speed reports for release notes."""
import argparse
from collections import Counter
from datetime import date
import json
import math
from pathlib import Path
import re
from statistics import median


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def ratio(passed, total):
    if not 0 <= passed <= total or total == 0:
        raise ValueError("invalid test counts")
    return f"{passed:,} / {total:,}（{100 * passed / total:.2f}%）"


def validate_counts(counts, total):
    if not all(type(n) is int and n >= 0 for n in counts.values()) or sum(counts.values()) != total:
        raise ValueError("status totals do not match the number of cases")


def revision(value):
    return value[:12] if re.fullmatch("[0-9a-f]{40}", value or "") else "不明"


def positive(value):
    if not isinstance(value, (int, float)) or isinstance(value, bool) or not math.isfinite(value) or value <= 0:
        raise ValueError("expected a positive finite measurement")
    return value


def speed_rows(directory):
    meta = read(directory / "provenance.json")
    results = read(directory / "results.json")
    names = [row["suite"] for row in results]
    defaults = set(meta["default_suites"])
    if (meta["version"] != "3.1" or not meta["headless"] or len(defaults) != 20
            or len(names) not in (20, 32) or len(set(names)) != len(names)
            or names != meta["suites"] or not defaults.issubset(names)
            or any(row["default"] != (row["suite"] in defaults)
                   or row["callback_seconds"] != meta["callback_seconds"]
                   or row["iterations"] != 1 or row["status"] not in ("passed", "failed", "timeout")
                   for row in results)):
        raise ValueError("incomplete or inconsistent Speedometer report")
    passed = [row for row in results if row["status"] == "passed"]
    times = [positive(row["seconds"]) for row in passed]
    standard = sum(row["default"] for row in passed)
    rows = [f"| Speedometer 3.1 標準 | {ratio(standard, 20)} | スイート別に1回ずつ実行 |"]
    if len(names) == 32:
        rows.append(f"| Speedometer 3.1 全体 | {ratio(len(times), 32)} | 標準20件と追加12件 |")
    if times:
        rows.append(f"| 個別実行の所要時間 | 中央値 {median(times):.3f} 秒 | 完走分のみ、最短 {min(times):.3f} 秒、最長 {max(times):.3f} 秒 |")
    measurement = directory / "measurement.json"
    if meta.get("iterations") and not measurement.exists():
        raise ValueError("combined measurement is missing")
    if measurement.exists():
        run = read(measurement)
        if (run["default_suites"] != 20 or not run["headless"]
                or run["iterations"] != meta.get("iterations", run["iterations"]) or run["viewport"] != meta["viewport"]
                or run["callback_seconds"] != meta["callback_seconds"]):
            raise ValueError("inconsistent combined measurement")
        status = run["status"]
        if status == "passed":
            score = f'{positive(run["reported_value"]):g} 点（参考値）'
        elif status in ("failed", "timeout"):
            score = "時間切れ" if status == "timeout" else "未完走"
        else:
            raise ValueError("invalid measurement status")
        rows.append(f'| Speedometer 3.1 標準一括 | {score} | {positive(run["iterations"])} 周設定、経過 {positive(run["seconds"]):.3f} 秒 |')
    else:
        rows.append("| Speedometer 3.1 標準一括 | 未測定 | 個別結果からの推計なし |")
    width, height = meta["viewport"]
    note = (f'Speedometer は {width}×{height} のヘッドレス実行です。コールバック上限は {meta["callback_seconds"]} 秒です。'
            '経過時間にはプロセス起動を含みます。一括実行で表示された値は画面への描画提示を伴わず、他ブラウザーとの比較には使えません。')
    details = ["<details>", "<summary>Speedometer のスイート別実行時間</summary>", "",
               "| スイート | 区分 | 結果 | 経過時間 |", "| --- | --- | --- | ---: |"]
    labels = {"passed": "完走", "failed": "失敗", "timeout": "時間切れ"}
    for row in results:
        name = row["suite"]
        if not re.fullmatch("[A-Za-z0-9-]+", name):
            raise ValueError("invalid suite name")
        group = "標準" if row["default"] else "追加"
        details.append(f'| {name} | {group} | {labels[row["status"]]} | {positive(row["seconds"]):.3f} 秒 |')
    details.extend(["", "</details>"])
    return rows, note, revision(meta["revision"]), details


def render(js, wpt, speed, environment, measured, wpt_label=None):
    counts = js["counts"]
    validate_counts(counts, js["variants"])
    if Counter(r["status"] for r in js["results"]) != Counter(counts):
        raise ValueError("Test262 results disagree with the summary")
    js_scope = "全件" if js.get("full_corpus") and js["run_async"] else "選択範囲"
    validate_counts(wpt["counts"], wpt["cases"])
    kinds = {}
    for key, n in wpt["counts"].items():
        kind, status = key.split("/")
        kinds.setdefault(kind, Counter())[status] += n
    total = sum(kinds.values(), Counter())
    wpt_scope = "選択範囲" if any(wpt[k] for k in ("match", "match_regex", "kinds")) else "マニフェスト全体"
    if wpt_label and wpt_scope == "選択範囲":
        wpt_scope += f"（{wpt_label}）"
    rows, note, speed_revision, details = speed_rows(speed)
    table = [
        "### ベンチマークと互換性",
        "",
        f"{measured} 測定　{environment}",
        "",
        "| 項目 | 結果 | 測定範囲・条件 |",
        "| --- | ---: | --- |",
        *rows,
        f'| Test262 {js_scope} | {ratio(counts["passed"], js["variants"])} | {js["selected_files"]:,} ファイル、実行条件別に集計。制限到達 {counts.get("limit", 0):,} 件、時間切れ {counts.get("timeout", 0):,} 件 |',
    ]
    for name, prefixes in [
        ("Temporal", ("test/built-ins/Temporal/", "test/intl402/Temporal/")),
        ("RegExp Unicode プロパティ", ("test/built-ins/RegExp/property-escapes/",)),
    ]:
        subset = Counter(r["status"] for r in js["results"] if r.get("path", "").startswith(prefixes))
        if subset:
            table.append(f'| Test262 {name} | {ratio(subset["passed"], sum(subset.values()))} | Test262 の内訳 |')
    table += [
        f'| WPT {wpt_scope} | {ratio(total["passed"], wpt["cases"])} | URL ごとに集計、未対応 {total["unsupported"]:,} 件、時間切れ {total["timeout"]:,} 件 |',
    ]
    for kind, statuses in sorted(kinds.items()):
        table.append(f'| WPT {kind} | {ratio(statuses["passed"], sum(statuses.values()))} | WPT の内訳 |')
    table += ["", note, "",
              "合格率の分母には未対応・時間切れ・実行制限を含みます。",
              f'Speedometer `{speed_revision}`、Test262 `{revision(js["test262_revision"])}`、WPT `{revision(wpt["revision"])}` を使用しました。']
    table.extend(["", *details])
    return "\n".join(table) + "\n"


def test262_index(report):
    validate_counts(report["counts"], report["variants"])
    rows = {(r["path"], r["variant"]): r["status"] for r in report["results"]}
    if len(rows) != report["variants"] or Counter(rows.values()) != Counter(report["counts"]):
        raise ValueError("duplicate or inconsistent Test262 variants")
    return rows


def comparisons(previous, current):
    if previous["test262_revision"] != current["test262_revision"]:
        raise ValueError("different Test262 revisions")
    old, new = test262_index(previous), test262_index(current)
    if old.keys() != new.keys():
        raise ValueError("different Test262 selections")
    lines = ["", "#### 前回との比較", "",
             "| 同一の実行条件別テスト | 前回合格率 | 今回合格率 | 合格数の差 | 新規合格 | 合格から除外 |",
             "| --- | ---: | ---: | ---: | ---: | ---: |"]
    for label, prefixes in [
        ("Test262", ("",)),
        ("Temporal", ("test/built-ins/Temporal/", "test/intl402/Temporal/")),
        ("RegExp Unicode プロパティ", ("test/built-ins/RegExp/property-escapes/",)),
    ]:
        keys = [k for k in new if k[0].startswith(prefixes)]
        if not keys:
            continue
        before = sum(old[k] == "passed" for k in keys)
        after = sum(new[k] == "passed" for k in keys)
        lost = sum(old[k] == "passed" and new[k] != "passed" for k in keys)
        lines.append(f"| {label} | {before / len(keys):.2%} | {after / len(keys):.2%} | "
                     f"{after - before:+,} | {after - before + lost:,} | {lost:,} |")
    return lines


def wpt_comparison(previous, current):
    def index(path):
        summary = read(path)
        if not path.name.endswith(".summary.json"):
            raise ValueError("expected a .summary.json with companion .jsonl")
        raw = path.with_name(path.name.removesuffix(".summary.json") + ".jsonl")
        with raw.open(encoding="utf-8") as stream:
            rows = {(r["kind"], r["path"], r["variant"]): r["status"] for r in map(json.loads, stream)}
        counts = Counter(f"{key[0]}/{status}" for key, status in rows.items())
        if len(rows) != summary["cases"] or counts != Counter(summary["counts"]):
            raise ValueError("inconsistent WPT cases or statuses")
        return summary, rows

    before, old = index(previous)
    after, new = index(current)
    for field in ("revision", "manifest_sha256", "server_config_sha256"):
        if before[field] != after[field]:
            raise ValueError(f"different WPT {field}")
    if not old.keys() <= new.keys():
        raise ValueError("WPT comparison would omit previous cases")
    passed = sum(status == "passed" for status in old.values())
    now = sum(new[k] == "passed" for k in old)
    gained = sum(old[k] != "passed" and new[k] == "passed" for k in old)
    lost = sum(old[k] == "passed" and new[k] != "passed" for k in old)
    timeouts = sum(old[k] == "timeout" for k in old)
    current_timeouts = sum(new[k] == "timeout" for k in old)
    lines = ["", f'WPT の前回と共通する {len(old):,} 件では合格が {ratio(passed, len(old))} から '
             f'{ratio(now, len(old))} に変わりました。新規合格 {gained:,} 件、合格から外れたもの '
             f'{lost:,} 件、時間切れは {timeouts:,} 件から {current_timeouts:,} 件です。']
    added = new.keys() - old.keys()
    if added:
        lines.append(f'追加した範囲では {ratio(sum(new[k] == "passed" for k in added), len(added))} が合格しました。')
    return lines


def speed_comparison(previous, current):
    speed_rows(previous)
    speed_rows(current)
    before, after = (read(p / "provenance.json") for p in (previous, current))
    for field in ("revision", "version", "viewport", "callback_seconds", "suites", "default_suites",
                  "iterations", "suite_timeout", "measure_timeout"):
        if not before.get("revision") or before[field] != after[field]:
            raise ValueError(f"different Speedometer {field}")
    old, new = (read(p / "results.json") for p in (previous, current))
    pairs = [(a["seconds"], b["seconds"]) for a, b in zip(old, new)
             if a["status"] == b["status"] == "passed"]
    lines = [""]
    if pairs:
        a, b = map(median, zip(*pairs))
        lines.append(f"Speedometer の両回で完走した {len(pairs)} 件の所要時間の中央値は "
                     f"{a:.3f} 秒から {b:.3f} 秒に変わりました（{b/a-1:+.2%}）。")
    if before["iterations"]:
        a, b = (read(p / "measurement.json") for p in (previous, current))
        if a["status"] == b["status"] == "passed":
            lines.append(f'標準一括の参考値は {a["reported_value"]:g} 点から {b["reported_value"]:g} 点'
                         f'（{b["reported_value"]/a["reported_value"]-1:+.2%}）、経過時間は '
                         f'{a["seconds"]:.3f} 秒から {b["seconds"]:.3f} 秒に変わりました。')
    return lines


def normal_budget(directory, reference):
    rows, _, _, _ = speed_rows(directory)
    info = read(directory / "provenance.json")
    baseline = read(reference / "provenance.json")
    for field in ("revision", "viewport", "adapter_sha256", "suites", "default_suites", "iterations"):
        if not info.get(field) or info[field] != baseline[field]:
            raise ValueError(f"normal callback run has a different {field}")
    if info["callback_seconds"] != 2:
        raise ValueError("expected the normal two-second callback budget")
    failed = [r["suite"] for r in read(directory / "results.json") if r["status"] != "passed"]
    result = ["", "#### 通常のコールバック上限（2秒）", "",
              "| 項目 | 結果 | 測定範囲・条件 |", "| --- | ---: | --- |", *rows]
    if failed:
        result += ["", "未完走のスイートは " + "、".join(failed) + " です。"]
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--normal-speedometer", type=Path)
    parser.add_argument("--previous-wpt", type=Path)
    parser.add_argument("--previous-speedometer", type=Path)
    parser.add_argument("--previous-test262", type=Path)
    parser.add_argument("--test262", required=True, type=Path)
    parser.add_argument("--wpt", required=True, type=Path)
    parser.add_argument("--wpt-label", help="short description of the WPT subset")
    parser.add_argument("--speedometer", required=True, type=Path)
    parser.add_argument("--environment", required=True)
    parser.add_argument("--date", type=date.fromisoformat, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        text = render(read(args.test262), read(args.wpt), args.speedometer, args.environment, args.date, args.wpt_label)
        if args.previous_test262:
            lines = comparisons(read(args.previous_test262), read(args.test262))
            text += "\n".join(lines) + "\n"
        if args.previous_wpt:
            text += "\n".join(wpt_comparison(args.previous_wpt, args.wpt)) + "\n"
        if args.previous_speedometer:
            text += "\n".join(speed_comparison(args.previous_speedometer, args.speedometer)) + "\n"
        if args.normal_speedometer:
            text += "\n".join(normal_budget(args.normal_speedometer, args.speedometer)) + "\n"
        args.output.write_text(text, encoding="utf-8")
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
