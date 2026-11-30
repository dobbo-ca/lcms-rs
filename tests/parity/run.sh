#!/bin/sh
# The parity gate, run in CI (see docs/parity.md).
#   run.sh full REPORT     synthetic and public profiles, and mutations
# Needs /usr/local/bin: lcms-gen, lcms-oracle-c, lcms-oracle-c-asan, lcms-oracle; /corpus: profiles.
set -eu
report=$2
mkdir -p "$report" /tmp/p/synth /tmp/p/mut
summary=$report/summary.md
: > "$summary"
lcms-gen synth /tmp/p/synth
cp /corpus/*.icc /tmp/p/synth/
status=0

# each BIN MODE OUT: runs BIN on the files of stdin, 4 files per process.
each() {
    rm -rf "$3.d" && mkdir "$3.d"
    xargs -P "$(nproc)" -n 4 sh -c 'bin=$0; mode=$1; out=$2; shift 2; "$bin" "$mode" "$@" > "$out/$(basename "$1").txt"' "$1" "$2" "$3.d" \
        || echo "a process of $1 $2 failed" >> "$summary"
    cat "$3.d"/*.txt > "$3"
    rm -rf "$3.d"
}

# gate TITLE MODE CBIN LIST
gate() {
    echo "## $1" >> "$summary"
    date
    each "$3" "$2" /tmp/p/c.txt < "$4"
    date
    each lcms-oracle "$2" /tmp/p/r.txt < "$4"
    date
    echo "$(wc -l < "$4") profiles" >> "$summary"
    awk -f tests/parity/compare.awk /tmp/p/c.txt /tmp/p/r.txt >> "$summary" || status=1
    echo >> "$summary"
}

ls /tmp/p/synth/*.icc > /tmp/p/all.list
gate "Sample of the cube, all intents and flags" sample lcms-oracle-c /tmp/p/all.list
gate "All 2^24 colours to sRGB: HIGHRESPRECALC and no flags, all intents" full lcms-oracle-c /tmp/p/all.list
grep -E -- '-(gamma2|para0-0|table1024|shape9|color1|grid9|model0|model2|model5|parts31|intents0)\.icc$|sRGB-v|Rec2020-v' /tmp/p/all.list > /tmp/p/noopt.list
gate "All 2^24 colours to sRGB: NOOPTIMIZE, perceptual" full-noopt lcms-oracle-c /tmp/p/noopt.list

# Mutations of small profiles. The C side runs with AddressSanitizer: where it reads or writes out
# of bounds there is nothing to compare with.
find /tmp/p/synth -name '*.icc' -size -40k | sort > /tmp/p/small.list
xargs lcms-gen mutate /tmp/p/mut 12 < /tmp/p/small.list
find /tmp/p/mut -name '*.icc' | sort > /tmp/p/mut.list
ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1:max_allocation_size_mb=1024
export ASAN_OPTIONS
gate "Mutated profiles" small lcms-oracle-c-asan /tmp/p/mut.list

if [ -x /usr/local/bin/lcms-oracle-c-default ]; then
    # Not a gate: how often a C build with the compiler's default contraction (fused multiply-add
    # on arm64) differs from the reference build.
    echo "## Information: gcc default -ffp-contract against off" >> "$summary"
    grep -E -- '-(gamma2|para0-0|table1024|shape9|color1|grid9|model0|model2|model5|parts31|intents0)\.icc$' /tmp/p/all.list > /tmp/p/fp.list
    each lcms-oracle-c sample /tmp/p/a.txt < /tmp/p/fp.list
    each lcms-oracle-c-default sample /tmp/p/b.txt < /tmp/p/fp.list
    sort /tmp/p/a.txt > /tmp/p/a.sorted && sort /tmp/p/b.txt > /tmp/p/b.sorted
    echo "$(comm -23 /tmp/p/a.sorted /tmp/p/b.sorted | wc -l) of $(wc -l < /tmp/p/a.sorted) lines differ" >> "$summary"
fi
cat "$summary"
exit $status
