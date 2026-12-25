#!/bin/sh
# One part of the parity gate, run in CI (see docs/parity.md).
#   run.sh sample|full|mutated REPORT [SHARD SHARDS]
# Shard SHARD of SHARDS takes every SHARDS-th file of each list; merge.sh checks the shards together.
# Needs in /usr/local/bin: lcms-gen, lcms-oracle (Rust), lcms-oracle-c and its -default, -asan, -msan
# and -zero builds; and /corpus with the public profiles.
set -eu
part=$1
report=$2
shard=${3:-1}
shards=${4:-1}
mkdir -p "$report" /tmp/p/synth /tmp/p/mut
summary=$report/summary.md
echo "# $part $shard/$shards, $(uname -m), $(grep -m1 -E 'model name|CPU part' /proc/cpuinfo | cut -d: -f2-)" > "$summary"
# The CLUT kernel of the Rust side depends on it.
echo "CPUs with AVX-512: $(grep -cw avx512f /proc/cpuinfo || true)" >> "$summary"
lcms-gen synth /tmp/p/synth
cp /corpus/*.icc /tmp/p/synth/
ls /tmp/p/synth/*.icc > /tmp/p/all.list
status=0
# The subset for the slow unoptimised path.
few='-(gamma2|para0-0|table1024|shape9|color1|grid9|model0|model2|model5|parts31|intents0)\.icc$'

# each BIN MODE OUT: runs BIN on the files of stdin, each process with a time limit. 4 files per
# process; 1 for the slow full modes, where a shard has too few files to fill every CPU with batches.
each() {
    rm -rf "$3.d" && mkdir "$3.d"
    t0=$(date +%s)
    batch=4
    case $2 in full*) batch=1 ;; esac
    xargs -P "$(nproc)" -n "$batch" sh -c 'bin=$0; mode=$1; out=$2; shift 2; timeout 1200 "$bin" "$mode" "$@" > "$out/$(basename "$1").txt" 2> /dev/null' "$1" "$2" "$3.d" \
        || { echo "a process of $1 $2 failed or ran too long" >> "$summary"; status=1; }
    cat "$3.d"/*.txt > "$3"
    rm -rf "$3.d"
    echo "$1 $2: $(($(date +%s) - t0)) s" >> "$summary"
}

# take LIST NAME: this shard's files of LIST, into LIST.shard. merge.sh reads both report files.
take() {
    awk -v i="$shard" -v n="$shards" '(NR - 1) % n == i - 1' "$1" > "$1.shard"
    cp "$1" "$report/all.$2"
    cp "$1.shard" "$report/tested.$2"
}

# gate TITLE MODE CBIN LIST [soft]: `soft` collects the differences in /tmp/p/diffs for `explain`.
gate() {
    echo "## $1" >> "$summary"
    take "$4" "$2"
    each "$3" "$2" /tmp/p/c.txt < "$4.shard"
    each lcms-oracle "$2" /tmp/p/r.txt < "$4.shard"
    : > /tmp/p/diffs
    echo "$(wc -l < "$4.shard") of $(wc -l < "$4") profiles" >> "$summary"
    awk -v soft="${5:-}" -f tests/parity/compare.awk /tmp/p/c.txt /tmp/p/r.txt >> "$summary" || status=1
    echo >> "$summary"
}

# The only excuse for a difference, rule `unset-destination-black-point`: MemorySanitizer stops the C
# library for exactly this profile and combination, in ComputeConversion, on the variable
# BlackPointOut that cmsDetectDestinationBlackPoint left unset; and the Rust result equals the result
# of a C build in which such a variable is 0. Anything else fails the gate.
unset_black_point() {
    mode="one:$2:$3:$4:$5"
    lcms-oracle-c-msan "$mode" "$1" > /dev/null 2> /tmp/p/msan.txt || true
    zero=$(lcms-oracle-c-zero "$mode" "$1" | cut -f6)
    echo "$1 $2 $3 $4 $5: C with 0 $zero, Rust $6" >> "$summary"
    grep -q 'use-of-uninitialized-value' /tmp/p/msan.txt \
        && grep -m1 '#0 ' /tmp/p/msan.txt | grep -q 'in ComputeConversion .*cmscnvrt\.c' \
        && grep -q "allocation of 'BlackPointOut' in the stack frame" /tmp/p/msan.txt \
        && [ "$zero" = "$6" ]
}
explain() {
    n=$(wc -l < /tmp/p/diffs)
    echo "$n" > "$report/ndiffs"
    [ "$n" -le 100 ] || { echo "$n differences: too many to explain" >> "$summary"; status=1; return; }
    ok=0
    tab=$(printf '\t')
    while IFS="$tab" read -r file way intent flags fmt rust; do
        if unset_black_point "/tmp/p/mut/$file" "$way" "$intent" "$flags" "$fmt" "$rust"; then
            ok=$((ok + 1))
        else
            status=1
            echo "UNEXPLAINED" >> "$summary"
            head -12 /tmp/p/msan.txt >> "$summary"
        fi
        cp "/tmp/p/mut/$file" "$report/"
    done < /tmp/p/diffs
    echo "Differences: $n, excused by the rule unset-destination-black-point: $ok." >> "$summary"
}

case $part in
sample)
    gate "Sample of the cube, all intents and flags" sample lcms-oracle-c /tmp/p/all.list
    echo "## The same lines without SIMD" >> "$summary"
    LCMS_SIMD=scalar
    export LCMS_SIMD
    each lcms-oracle sample /tmp/p/s.txt < /tmp/p/all.list.shard
    unset LCMS_SIMD
    if [ -s /tmp/p/s.txt ] && cmp /tmp/p/r.txt /tmp/p/s.txt >> "$summary"; then
        echo "equal: $(wc -l < /tmp/p/s.txt) lines" >> "$summary"
    else
        status=1
    fi
    # Not a gate: how often a C build with the compiler's default contraction (fused multiply-add on
    # arm64) differs from the reference build. Skipped on x86_64: its baseline has no fused
    # multiply-add.
    if [ "$(uname -m)" != x86_64 ]; then
        echo "## Information: gcc default -ffp-contract against off" >> "$summary"
        grep -E -- "$few" /tmp/p/all.list > /tmp/p/few.list
        take /tmp/p/few.list few
        for mode in sample full; do
            each lcms-oracle-c $mode /tmp/p/a.txt < /tmp/p/few.list.shard
            each lcms-oracle-c-default $mode /tmp/p/b.txt < /tmp/p/few.list.shard
            sort /tmp/p/a.txt > /tmp/p/a.sorted && sort /tmp/p/b.txt > /tmp/p/b.sorted
            echo "$mode: $(comm -23 /tmp/p/a.sorted /tmp/p/b.sorted | wc -l) of $(wc -l < /tmp/p/a.sorted) lines differ" >> "$summary"
        done
    fi
    ;;
full)
    gate "All 2^24 colours to sRGB: HIGHRESPRECALC and no flags, all intents" full lcms-oracle-c /tmp/p/all.list
    grep -E -- "$few|/sRGB-v|/Rec2020-v" /tmp/p/all.list > /tmp/p/noopt.list
    gate "All 2^24 colours to sRGB: NOOPTIMIZE, perceptual" full-noopt lcms-oracle-c /tmp/p/noopt.list
    ;;
mutated)
    # Mutations of the small profiles. The C side runs with AddressSanitizer.
    find /tmp/p/synth -name '*.icc' -size -40k | sort > /tmp/p/small.list
    xargs lcms-gen mutate /tmp/p/mut 12 < /tmp/p/small.list
    find /tmp/p/mut -name '*.icc' | sort > /tmp/p/mut.list
    ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1:max_allocation_size_mb=1024
    export ASAN_OPTIONS
    gate "Mutated profiles" small lcms-oracle-c-asan /tmp/p/mut.list soft
    explain
    # The proof that the unset variable is real: MemorySanitizer stops the C library on these two. The
    # MemorySanitizer of this clang does not start on the arm64 runners, so the proof is x86_64 only,
    # and on arm64 no difference can be excused. It reads no list, so only shard 1 runs it.
    { [ "$(uname -m)" = x86_64 ] && [ "$shard" = 1 ]; } || { cat "$summary"; exit $status; }
    echo "## MemorySanitizer on the unset destination black point" >> "$summary"
    mkdir -p /tmp/p/unset && lcms-gen unset /tmp/p/unset
    for f in /tmp/p/unset/*.icc; do
        unset_black_point "$f" F 1 2000 rgb "$(lcms-oracle one:F:1:2000:rgb "$f" | cut -f6)" \
            || { status=1; echo "NOT CONFIRMED" >> "$summary"; }
        cat /tmp/p/msan.txt >> "$summary"
    done
    ;;
*)
    exit 2
    ;;
esac
cat "$summary"
exit $status
