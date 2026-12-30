#!/bin/bash
set -euo pipefail
bin=/Applications/Cratelog.app/Contents/MacOS/Cratelog
if [[ ! -x "$bin" ]]; then echo '找不到 /Applications/Cratelog.app，请先安装。'; exit 1; fi
if ! LC_ALL=C grep -aq 'skipped analyses' "$bin"; then echo '当前安装的版本没有本次诊断功能，请先更新。'; exit 1; fi
if pgrep -f '^/Applications/Cratelog[.]app/Contents/MacOS/Cratelog([[:space:]]|$)' >/dev/null; then
    echo '请先按 Command+Q 退出 Cratelog，再双击本脚本。'
    exit 1
fi
echo '请播放一首曲目至少 15 秒，保持播放器可见。卡顿时记录最近几行统计。按 Command+Q 退出。'
CRATELOG_SPECTRUM_STATS=1 "$bin" 2>&1 | while IFS= read -r line; do
    case "$line" in spectrum:*) printf '%s\n' "$line";; esac
done
