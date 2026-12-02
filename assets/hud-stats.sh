#!/usr/bin/env bash
# Prints one field of the game's latest per-second frame line, for MangoHud `exec=`.
# Usage: hud-stats.sh <frame|load|draws|drawn|dropped|cpu|gpu|mem|fg|pipelines> [logs folder holding latest.txt; default: ./logs]
# drawn and dropped print one number each (MangoHud's rows are narrow).
# fg <logs> <multiplier>: frame generation's output, the game's frames times the multiplier.
export LC_ALL=C  # numbers with a decimal point, whatever the language
HERE="$(cd "$(dirname "$0")" && pwd)"
# mem: the game's own memory (resident), not the overlay's: the biggest process running a build's
# exe with the game's (MangoHud's procmem measured mangoapp, beside gamescope, not the game)
if [ "${1:-}" = mem ]; then
  kb=0
  for p in $(pgrep -f '\.exe (run|play) [^ ]*\.exe'); do
    r=$(awk '/^VmRSS:/{print $2}' "/proc/$p/status" 2>/dev/null); [ "${r:-0}" -gt "$kb" ] && kb=$r
  done
  awk -v k="$kb" 'BEGIN { if (k >= 1048576) printf "%.1f GB\n", k/1048576; else printf "%d MB\n", k/1024 }'
  exit 0
fi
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
    cpu)       printf '%.1f ms\n' "$(kv preparing_ms)" ;;
    gpu)       printf '%.1f ms\n' "$(kv gpu_wait_ms)" ;;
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
  cpu)       printf '%.1f ms\n' "$(num '\([0-9.]+ preparing')" ;;
  gpu)       printf '%.1f ms\n' "$(num '[0-9.]+ on the GPU')" ;;
  fg)        printf 'x%s  %.0f fps\n' "$3" "$(awk -v f="$(num '[0-9.]+ fps,')" -v m="$3" 'BEGIN { print f * m }')" ;;
  dropped)   printf '%.0f\n' "$(num 'dropped [0-9]+')" ;;
  pipelines) echo "textures $(num 'textures [0-9.]+ ms') ms  copies $(num 'copies [0-9.]+ ms') ms" ;;
esac
