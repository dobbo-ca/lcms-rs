# compare.awk C.txt RUST.txt: equal lines, and a table of counts. Exit 1 on a difference, a missing
# line or a C crash. `UNSUPPORTED` and `LIMIT` are differences, except where C rejects too and for the
# profiles with a multiProcessElements tag. With -v soft=1 the differing lines go to /tmp/p/diffs, for
# run.sh to judge.
BEGIN { FS = "\t" }
function group(f) {
    sub(/\.icc$/, "", f)
    sub(/-m[0-9]+$/, "", f)
    if (f ~ /^ms-/) return substr(f, 1, 5) " matrix-shaper"
    if (f ~ /^lut-/) { split(f, p, "-"); return p[1] "-" p[2] "-" p[3] " " p[4] }
    if (f == "mpe") return "multiProcessElements"
    return "public profiles"
}
FNR == 1 { file++ }
NF >= 2 && $2 == "CRASH" { bad++; print "C CRASH " $1 " " $3; next }
NF != 6 { next }
file == 1 { c[$1 FS $2 FS $3 FS $4 FS $5] = $6; inC++; next }
{
    k = $1 FS $2 FS $3 FS $4 FS $5
    g = group($1)
    groups[g] = 1
    inR++
    if (!(k in c)) { bad++; if (bad <= 200) print "missing in C: " k; next }
    if (c[k] == $6) {
        if ($6 == "ERR") { err[g]++; toterr++ } else { eq[g]++; toteq++; combo[$2 " " $3 " " $4]++ }
    } else if (c[k] == "ERR" && ($6 == "UNSUPPORTED" || $6 == "LIMIT")) {
        err[g]++; toterr++
    } else if ($6 == "UNSUPPORTED" && g == "multiProcessElements") {
        uns[g]++; totuns++
    } else {
        if (soft) { print k FS $6 > "/tmp/p/diffs"; open++ } else bad++
        if (bad + open <= 200) print "DIFF " k " C=" c[k] " RUST=" $6
    }
    delete c[k]
}
END {
    for (k in c) { bad++; if (bad <= 200) print "missing in Rust: " k }
    print "| group | equal | both reject | unsupported |"
    print "|---|---|---|---|"
    for (g in groups) print "| " g " | " eq[g] + 0 " | " err[g] + 0 " | " uns[g] + 0 " |" | "sort"
    close("sort")
    print "| all | " toteq + 0 " | " toterr + 0 " | " totuns + 0 " |"
    print ""
    print "Lines: C " inC + 0 ", Rust " inR + 0 ". Differences, missing lines and C crashes: " bad + 0 (soft ? "; differences to explain below: " open + 0 : "") "."
    print ""
    print "Equal, by way (S to sRGB, F from sRGB, P to itself), intent and flags:"
    for (k in combo) print "- " k ": " combo[k] | "sort"
    close("sort")
    exit bad > 0 || toteq == 0 || inC == 0
}
