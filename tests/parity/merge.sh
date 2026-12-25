#!/bin/sh
# The shards of the parity gate as one result: merge.sh DIR, with the report of each shard in
# DIR/parity-PART-OS-SHARD. Fails if a shard failed, if a file of a list was not tested by exactly one
# shard, or if the mutated set has more differences than run.sh explains.
set -u
root=$1
status=0
fail() { echo "FAIL $*"; status=1; }

# merge PART OS SHARD_DIR...
merge() {
    part=$1
    os=$2
    shift 2
    [ -d "$1" ] || { fail "$part $os: no shard report"; return; }
    for d in "$@"; do
        [ "$(cat "$d/status" 2> /dev/null)" = 0 ] || fail "$d: status"
    done
    case $part in
    sample) names=sample ;;
    full) names="full full-noopt" ;;
    mutated) names=small ;;
    esac
    # `few` (information only): run.sh makes it in the sample part, on arm64 only.
    [ "$part $os" != "sample ubuntu-24.04-arm" ] || names="$names few"
    for name in $names; do
        [ -s "$1/all.$name" ] || { fail "$part $os: no list $name"; continue; }
        for d in "$@"; do
            cmp -s "$1/all.$name" "$d/all.$name" || fail "$d: another list $name"
        done
        if [ "$(sort "$1/all.$name")" = "$(for d in "$@"; do cat "$d/tested.$name"; done | sort)" ]; then
            echo "$part $os $name: $(wc -l < "$1/all.$name") files in $# shards"
        else
            fail "$part $os $name: the shards did not test each file once"
        fi
    done
    if [ "$part" = mutated ]; then
        n=0
        for d in "$@"; do
            k=$(cat "$d/ndiffs" 2> /dev/null) || { fail "$d: no ndiffs"; k=0; }
            n=$((n + k))
        done
        [ "$n" -le 100 ] || fail "$part $os: $n differences: too many to explain"
    fi
}

for os in ubuntu-24.04 ubuntu-24.04-arm; do
    for part in sample full mutated; do
        merge "$part" "$os" "$root/parity-$part-$os"-[0-9]*
    done
done
exit $status
