# compare.awk C.txt RUST.txt: equal lines, and a table of counts. Exit 1 on a difference.
# A profile on which the C library crashed is skipped and counted. `UNSUPPORTED` and `LIMIT` are
# counted, and listed by file.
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
NF >= 2 && $2 == "CRASH" { crash[$1] = 1; next }
NF != 6 { next }
file == 1 { c[$1 FS $2 FS $3 FS $4 FS $5] = $6; next }
{
    k = $1 FS $2 FS $3 FS $4 FS $5
    if ($1 in crash) { skipped++; next }
    g = group($1)
    groups[g] = 1
    if (!(k in c)) { print "missing in C: " k; bad++; next }
    seen++
    if (c[k] == $6) {
        if ($6 == "ERR") { err[g]++; toterr++ } else { eq[g]++; toteq++; combo[$2 " " $3 " " $4]++ }
    } else if ($6 == "UNSUPPORTED" || $6 == "LIMIT") {
        uns[g]++; totuns++; which[$1 " " $6]++
    } else {
        bad++
        if (bad <= 200) print "DIFF " k " C=" c[k] " RUST=" $6
    }
    delete c[k]
}
END {
    for (k in c) { split(k, p, FS); if (!(p[1] in crash)) { bad++; if (bad <= 200) print "missing in Rust: " k } }
    print "| group | equal | both reject | unsupported or limit |"
    print "|---|---|---|---|"
    for (g in groups) print "| " g " | " eq[g] + 0 " | " err[g] + 0 " | " uns[g] + 0 " |" | "sort"
    close("sort")
    print "| all | " toteq + 0 " | " toterr + 0 " | " totuns + 0 " |"
    print ""
    n = 0
    for (f in crash) n++
    print "C crashes: " n " profiles (" skipped + 0 " lines skipped). Differences: " bad + 0 "."
    n = 0
    for (w in which) { n++; if (n <= 30) print "unsupported or limit: " w " x" which[w] }
    print ""
    print "Equal, by way (S to sRGB, F from sRGB, P to itself), intent and flags:"
    for (k in combo) print "- " k ": " combo[k] | "sort"
    close("sort")
    exit bad > 0 || toteq == 0
}
