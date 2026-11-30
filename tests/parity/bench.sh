#!/bin/sh
# The benchmark, run in CI (bench.yml): lcms2 C, this crate, and in A/B mode this crate at the base
# commit, in turns on the same host, one thread. The best of the rounds counts.
#   bench.sh REPORT
set -eu
report=$1
mkdir -p "$report" /tmp/b
lcms-gen synth /tmp/b > /dev/null
files="/tmp/b/ms-v4-para3-0.icc /tmp/b/ms-v2-table1024.icc /tmp/b/lut-v2-lab-mft2-model0.icc /tmp/b/lut-v4-lab-mab-model0.icc"
bins="c rust"
[ ! -x /usr/local/bin/lcms-bench-base ] || bins="c base rust"
for round in 1 2 3 4; do
    for b in $bins; do lcms-bench-$b 0.25 $files >> /tmp/b/$b.txt; done
done
{
    echo "CPU: $(grep -m1 -E 'model name|CPU part' /proc/cpuinfo | cut -d: -f2-), $(uname -m)"
    echo
    awk -F '\t' -v bins="$bins" '
        { b = FILENAME; sub(/.*\//, "", b); sub(/\.txt$/, "", b)
          if (!($1 in seen)) { seen[$1] = 1; order[++n] = $1 }
          if (!((b, $1) in v) || $2 < v[b, $1]) v[b, $1] = $2 }
        END {
          base = bins ~ /base/
          print "| case (ns per pixel, or ms) | C | " (base ? "base | " : "") "Rust | Rust / C |" (base ? " Rust / base |" : "")
          print "|---|---|---|---|" (base ? "---|---|" : "")
          for (i = 1; i <= n; i++) { k = order[i]
            printf "| %s | %s | %s%s | %.3f |", k, v["c", k], base ? v["base", k] " | " : "", v["rust", k], v["rust", k] / v["c", k]
            if (base) printf " %.3f |", v["rust", k] / v["base", k]
            print "" }
        }' $(for b in $bins; do echo /tmp/b/$b.txt; done)
} > "$report/summary.md"
cat "$report/summary.md"
