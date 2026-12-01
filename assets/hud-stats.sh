#!/usr/bin/env bash
# Prints one field of the game's latest per-second frame line, for MangoHud `exec=`.
# Usage: hud-stats.sh <frame|load|draws|drawn|dropped|pipelines> [logs folder holding latest.txt; default: ./logs]
# drawn and dropped print one number each (MangoHud's rows are narrow).
# fg <logs> <multiplier>: frame generation's output, the game's frames times the multiplier.
export LC_ALL=C  # numbers with a decimal point, whatever the language
HERE="$(cd "$(dirname "$0")" && pwd)"
LOG="$(cat "${2:-$HERE/logs}/latest.txt" 2>/dev/null)"
[ -f "$LOG" ] || { echo "-"; exit 0; }
line="$(tail -c 200000 "$LOG" | sed 's/\x1b\[[0-9;]*m//g' | grep -aE ' fps, | frame fps=' | tail -1)"
[ -n "$line" ] || { echo "starting"; exit 0; }
num() { grep -oE "$1" <<<"$line" | head -1 | grep -oE '[0-9]+(\.[0-9]+)?' | head -1; }
kv() { grep -oE "(^| )$1=[0-9.]+" <<<"$line" | head -1 | cut -d= -f2; }
# xmem's frame line is key=value (tracing fields): "frame fps=.. frame_ms=.. preparing_ms=.. ..."
if grep -q ' frame fps=' <<<"$line"; then
  case "${1:-frame}" in
    frame)     echo "$(kv fps) fps  $(kv frame_ms) ms" ;;
    load)      echo "cpu prep $(kv preparing_ms) ms  gpu $(kv gpu_wait_ms) ms  copy $(kv copy_ms) ms" ;;
    draws)     echo "$(kv draws) draws  $(kv dropped) dropped" ;;
    drawn)     printf '%.0f\n' "$(kv draws)" ;;
    fg)        printf 'x%s  %.0f fps\n' "$3" "$(awk -v f="$(kv fps)" -v m="$3" 'BEGIN { print f * m }')" ;;
    dropped)   printf '%.0f\n' "$(kv dropped)" ;;
    pipelines) echo "textures $(kv texture_ms) ms  $(kv texture_mb) MB" ;;
  esac
  exit 0
fi
case "${1:-frame}" in
  frame)     echo "$(num '[0-9.]+ fps,') fps  $(num '[0-9.]+ ms/frame') ms" ;;
  load)      echo "cpu prep $(num '\([0-9.]+ preparing') ms  gpu $(num '[0-9.]+ on the GPU') ms  back $(num '[0-9.]+ copying back') ms" ;;
  draws)     echo "$(num '[0-9]+ draws/frame') draws  $(num 'dropped [0-9]+') dropped" ;;
  drawn)     printf '%.0f\n' "$(num '[0-9]+ draws/frame')" ;;
  fg)        printf 'x%s  %.0f fps\n' "$3" "$(awk -v f="$(num '[0-9.]+ fps,')" -v m="$3" 'BEGIN { print f * m }')" ;;
  dropped)   printf '%.0f\n' "$(num 'dropped [0-9]+')" ;;
  pipelines) echo "textures $(num 'textures [0-9.]+ ms') ms  copies $(num 'copies [0-9.]+ ms') ms" ;;
esac
