"""Report slow steps and regressions from check_speedometer.py directories."""
import argparse
from pathlib import Path
import re

from release_benchmarks import read, speed_comparison, speed_rows


def steps(log):
    """Wall-clock spans between adjacent progress lines, including frame work."""
    units = {"s": 1, "ms": 1e-3, "µs": 1e-6, "ns": 1e-9}
    start = None
    for line in log.splitlines():
        match = re.match(r"([\d.]+)(s|ms|µs|ns) (\S+) (\d+) / (\d+)", line)
        if match:
            value, unit, suite, index, total = match.groups()
            now = float(value) * units[unit]
            if start and int(index) == start[1] + 1 and total == start[3]:
                yield start[0], start[1], now - start[2]
            start = (suite, int(index), now, total)
        elif start and (end := re.match(r"Completed in ([\d.]+)(s|ms|µs|ns),", line)):
            if start[1] + 1 == int(start[3]):
                yield start[0], start[1], float(end[1]) * units[end[2]] - start[2]
            start = None


def analyze(current, previous):
    speed_rows(current)
    results = read(current / "results.json")
    lines = ["## Speedometer の実行時間", ""]
    failed = [r["suite"] for r in results if r["status"] != "passed"]
    lines.append("未完走は " + "、".join(failed) + " です。" if failed else "個別実行はすべて完走しました。")
    if previous:
        lines.extend(speed_comparison(previous, current))
        before = {r["suite"]: r["seconds"] for r in read(previous / "results.json") if r["status"] == "passed"}
        pairs = [(r["suite"], before[r["suite"]], r["seconds"], r["default"])
                 for r in results if r["status"] == "passed" and r["suite"] in before]
        lines.extend(["", "個別実行の差が大きい順に掲載します。追加スイートは標準一括の対象外です。", "",
                      "| スイート | 区分 | 前回（秒） | 今回（秒） | 増減（秒） |",
                      "| --- | --- | ---: | ---: | ---: |"])
        for name, a, b, default in sorted(pairs, key=lambda x: -abs(x[2]-x[1])):
            lines.append(f'| {name} | {"標準" if default else "追加"} | {a:.3f} | {b:.3f} | {b-a:+.3f} |')
    path = current / "combined.log"
    if path.exists():
        spans = sorted(steps(path.read_text()), key=lambda x: -x[2])
        lines.extend(["", "標準一括の進捗ログで次の記録までに時間を要した上位10区間です。"
                      "描画や次の読み込みを含むため、単一のコールバック時間や点数への寄与率は示しません。", "",
                      "| スイート | ステップ | 経過（秒） |", "| --- | ---: | ---: |"])
        for name, index, elapsed in spans[:10]:
            lines.append(f"| {name} | {index} | {elapsed:.3f} |")
    return "\n".join(lines)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("current", type=Path)
    parser.add_argument("--previous", type=Path)
    args = parser.parse_args()
    print(analyze(args.current, args.previous))
