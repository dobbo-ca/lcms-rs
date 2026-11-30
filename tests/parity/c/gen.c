// Writes the synthetic ICC profiles of the parity gate: every byte is made here, so the files can
// break the rules where that is wanted. Plain C, no lcms2.
//
//   gen synth DIR       the profiles
//   gen unset DIR       the two profiles of the MemorySanitizer proof
//   gen mutate DIR N F... N deterministic mutations of each file F into DIR
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { uint8_t *p; size_t n, cap; } B;

static void put8(B *b, unsigned v) {
    if (b->n == b->cap) {
        b->cap = b->cap ? b->cap * 2 : 256;
        b->p = realloc(b->p, b->cap);
        if (!b->p) exit(3);
    }
    b->p[b->n++] = (uint8_t)v;
}
static void put16(B *b, unsigned v) { put8(b, v >> 8 & 255); put8(b, v & 255); }
static void put32(B *b, uint32_t v) { put16(b, v >> 16); put16(b, v & 65535); }
static void puts4(B *b, const char *s) { for (int i = 0; i < 4; i++) put8(b, (uint8_t)s[i]); }
static void s15(B *b, double v) { put32(b, (uint32_t)(int32_t)lrint(v * 65536.0)); }
static void type(B *b, const char *s) { puts4(b, s); put32(b, 0); }
static void align4(B *b) { while (b->n & 3) put8(b, 0); }

static uint64_t seed = 88172645463325252ull;
static uint32_t rnd(void) { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; return (uint32_t)(seed >> 32); }
static double rnd1(void) { return rnd() / 4294967295.0; }
static double clip(double v) { return v < 0 ? 0 : v > 1 ? 1 : v; }
static unsigned w16(double v) { return (unsigned)lrint(clip(v) * 65535.0); }
static unsigned w8(double v) { return (unsigned)lrint(clip(v) * 255.0); }

typedef struct { char sig[5]; B b; } T;
typedef struct { T t[100]; int n; } P;

static B *tag(P *p, const char *sig) {
    T *t = &p->t[p->n++];
    memcpy(t->sig, sig, 5);
    memset(&t->b, 0, sizeof t->b);
    return &t->b;
}

static const char *dir;
static int written;

// The header, the tag table and the tags (equal tags share their data, as real profiles do).
static void save(P *p, const char *name, uint32_t version, const char *class, const char *space, const char *pcs) {
    B f = {0};
    put32(&f, 0); puts4(&f, "test"); put32(&f, version); puts4(&f, class); puts4(&f, space); puts4(&f, pcs);
    for (int i = 0; i < 12; i++) put8(&f, 0);
    puts4(&f, "acsp");
    while (f.n < 68) put8(&f, 0);
    put32(&f, 0xf6d6); put32(&f, 0x10000); put32(&f, 0xd32d);
    while (f.n < 128) put8(&f, 0);
    put32(&f, (uint32_t)p->n);
    size_t at[100], off = 132 + 12 * (size_t)p->n;
    for (int i = 0; i < p->n; i++) {
        int j = 0;
        while (j < i && (p->t[j].b.n != p->t[i].b.n || memcmp(p->t[j].b.p, p->t[i].b.p, p->t[i].b.n))) j++;
        at[i] = j < i ? at[j] : off;
        if (j == i) off = (off + p->t[i].b.n + 3) & ~(size_t)3;
        puts4(&f, p->t[i].sig); put32(&f, (uint32_t)at[i]); put32(&f, (uint32_t)p->t[i].b.n);
    }
    for (int i = 0; i < p->n; i++) {
        if (at[i] != f.n) continue;
        for (size_t k = 0; k < p->t[i].b.n; k++) put8(&f, p->t[i].b.p[k]);
        align4(&f);
    }
    for (int i = 0; i < 4; i++) f.p[i] = (uint8_t)(f.n >> (24 - 8 * i));
    char path[512];
    snprintf(path, sizeof path, "%s/%s.icc", dir, name);
    FILE *o = fopen(path, "wb");
    if (!o || fwrite(f.p, 1, f.n, o) != f.n || fclose(o)) exit(4);
    free(f.p);
    for (int i = 0; i < p->n; i++) free(p->t[i].b.p);
    p->n = 0;
    written++;
}

// ---- curves

static double shape(int s, double x) {
    switch (s) {
    case 0: return pow(x, 2.2);
    case 1: return x;
    case 2: return x * x * (3 - 2 * x);
    case 3: return clip(pow(x, 1.8) + (rnd1() - 0.5) * 0.01);
    case 4: return 1 - x;
    case 5: return 0.5;
    case 6: return clip((x - 0.1) / 0.8);
    case 7: return 0.03 + 0.97 * pow(x, 2.2);
    case 8: return rnd1();
    case 9: return clip(x + 0.2 * sin(x * 20));
    case 10: return x < 0.5 ? 0 : 1;
    case 11: return pow(x, 1 / 2.2);
    case 12: return 0.9 * pow(1 - x, 1.5);
    default: return x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4);
    }
}
enum { SHAPES = 14 };

static void curv_gamma(B *b, double g) { type(b, "curv"); put32(b, 1); put16(b, (unsigned)lrint(g * 256)); }
static void curv_table(B *b, unsigned n, int s) {
    type(b, "curv"); put32(b, n);
    for (unsigned i = 0; i < n; i++) put16(b, w16(shape(s, n > 1 ? i / (double)(n - 1) : 0)));
}
static void para(B *b, int t, const double *v) {
    static const int np[] = {1, 3, 4, 5, 7};
    type(b, "para"); put16(b, (unsigned)t); put16(b, 0);
    for (int i = 0; i < np[t]; i++) s15(b, v[i]);
}
static const double PARAMS[][7] = {
    {2.4, 1 / 1.055, 0.055 / 1.055, 1 / 12.92, 0.04045, 0, 0}, // sRGB
    {2.2, 1, 0, 0, 0, 0, 0},
    {1.8, 0.9, 0.1, 0.05, 0.1, 0.02, 0.01},
    {0.45, 1.099, -0.099, 4.5, 0.018, 0, 0},
    {1, 1, 0, 1, 0, 0, 0},
    {3, 1.2, -0.2, 0.5, 0.3, -0.05, 0.02},
    {2, -1, 1, 0.5, 0.5, 0.1, 0},   // descending
    {0, 1, 0, 1, 0.5, 0, 0},        // gamma 0
    {-1, 1, 0.01, 1, 0.2, 0, 0},    // negative gamma
    {20, 30, -5, 100, 0.2, 3, -2},  // extremes
    {2.2, 0, 0.5, 0, 0.1, 0, 0},    // a = 0
    {2.2, 0.00005, 0.5, 1, 0.1, 0, 0},
    {1.0005, 1, 0, 1, 0, 0, 0},     // nearly linear
    {-1, -1, 0, 1, 1, 0, 0},        // -infinity in the inverse
    {-1, -1, 1, 1, 2, 0, 0},
    {-1, -1, 0, 1, 0.5, 0.25, 0},
    {0, -1, -1, -1, 0.5, 0, 0},
};
enum { NPARAMS = sizeof PARAMS / sizeof PARAMS[0] };

// ---- colorants

static void xyz(B *b, double x, double y, double z) { type(b, "XYZ "); s15(b, x); s15(b, y); s15(b, z); }
static const double COLOR[][9] = {
    {0.4361, 0.2225, 0.0139, 0.3851, 0.7169, 0.0971, 0.1431, 0.0606, 0.7141}, // sRGB
    {0.6097, 0.3111, 0.0195, 0.2053, 0.6257, 0.0609, 0.1492, 0.0632, 0.7446}, // Adobe
    {0.7977, 0.2880, 0.0000, 0.1352, 0.7119, 0.0000, 0.0313, 0.0001, 0.8249}, // ProPhoto
    {0.1431, 0.0606, 0.7141, 0.4361, 0.2225, 0.0139, 0.3851, 0.7169, 0.0971}, // rotated
    {0.9642, 1.0, 0.8249, 0.9642, 1.0, 0.8249, 0.9642, 1.0, 0.8249},         // singular
    {1.9, -0.5, 0.2, -0.7, 1.8, -0.3, 0.1, -0.4, 1.7},                       // negative
    {0.01, 0.005, 0.001, 0.005, 0.02, 0.001, 0.001, 0.002, 0.01},            // tiny
    {100, 50, 10, 60, 120, 20, 30, 10, 90},                                   // huge
};
enum { NCOLOR = sizeof COLOR / sizeof COLOR[0] };

static void colorants(P *p, int c) {
    const double *v = COLOR[c];
    xyz(tag(p, "rXYZ"), v[0], v[1], v[2]);
    xyz(tag(p, "gXYZ"), v[3], v[4], v[5]);
    xyz(tag(p, "bXYZ"), v[6], v[7], v[8]);
}
static void white(P *p) { xyz(tag(p, "wtpt"), 0.9642, 1.0, 0.8249); }
static void chad(P *p) {
    static const double m[] = {1.0479, 0.0229, -0.0502, 0.0296, 0.9904, -0.0171, -0.0092, 0.0151, 0.7517};
    B *b = tag(p, "chad");
    type(b, "sf32");
    for (int i = 0; i < 9; i++) s15(b, m[i]);
}
static const uint32_t V2 = 0x02400000, V4 = 0x04300000;

static void shapers(void) {
    P p = {0};
    char name[128];
    static const char *TRC[] = {"rTRC", "gTRC", "bTRC"};
    for (int v = 0; v < 2; v++) {
        uint32_t ver = v ? V4 : V2;
        static const double G[] = {1, 1.8, 2.2, 2.4, 0.45, 5, 0.00390625, 255.99, 0};
        for (unsigned g = 0; g < sizeof G / sizeof *G; g++) {
            white(&p); colorants(&p, 0);
            for (int c = 0; c < 3; c++) curv_gamma(tag(&p, TRC[c]), G[g]);
            snprintf(name, sizeof name, "ms-v%d-gamma%u", v ? 4 : 2, g);
            save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        }
        for (int t = 0; t < 5; t++)
            for (int k = 0; k < NPARAMS; k++) {
                if (!v && k) continue;
                white(&p); colorants(&p, k % 3);
                for (int c = 0; c < 3; c++) para(tag(&p, TRC[c]), t, PARAMS[k]);
                snprintf(name, sizeof name, "ms-v%d-para%d-%d", v ? 4 : 2, t, k);
                save(&p, name, ver, "mntr", "RGB ", "XYZ ");
            }
        // Random parametric curves, with extreme and degenerate parameters.
        for (int k = 0; k < 60; k++) {
            static const double E[] = {0, 1, -1, 2, -2, 0.5, -0.5, 2.2, 0.0001, -0.0001, 20, -20, 30000, -32768};
            white(&p); colorants(&p, k % 3);
            for (int c = 0; c < 3; c++) {
                double q[7];
                for (int i = 0; i < 7; i++) q[i] = rnd() % 3 ? E[rnd() % 14] : rnd1() * 6 - 3;
                para(tag(&p, TRC[c]), (int)(rnd() % 5), q);
            }
            snprintf(name, sizeof name, "ms-v%d-rand%d", v ? 4 : 2, k);
            save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        }
        static const unsigned N[] = {2, 3, 5, 16, 255, 256, 257, 1024, 4096, 8191, 32767};
        for (unsigned n = 0; n < sizeof N / sizeof *N; n++) {
            white(&p); colorants(&p, 1);
            for (int c = 0; c < 3; c++) curv_table(tag(&p, TRC[c]), N[n], 0);
            snprintf(name, sizeof name, "ms-v%d-table%u", v ? 4 : 2, N[n]);
            save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        }
        for (int s = 0; s < SHAPES; s++) {
            white(&p); colorants(&p, 0);
            for (int c = 0; c < 3; c++) curv_table(tag(&p, TRC[c]), 1024, (s + c) % SHAPES);
            snprintf(name, sizeof name, "ms-v%d-shape%d", v ? 4 : 2, s);
            save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        }
        for (int c = 0; c < NCOLOR; c++) {
            white(&p); colorants(&p, c);
            for (int k = 0; k < 3; k++) curv_gamma(tag(&p, TRC[k]), 1.8 + 0.2 * k);
            snprintf(name, sizeof name, "ms-v%d-color%d", v ? 4 : 2, c);
            save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        }
        // Linear curves and near-identity matrices: the joined-curve and identity paths.
        white(&p); colorants(&p, 0);
        for (int k = 0; k < 3; k++) { B *b = tag(&p, TRC[k]); type(b, "curv"); put32(b, 0); }
        snprintf(name, sizeof name, "ms-v%d-linear", v ? 4 : 2);
        save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        // Classes and white points: the absolute intent.
        static const char *CLASS[] = {"scnr", "mntr", "prtr", "spac", "xxxx"};
        for (int c = 0; c < 5; c++)
            for (int w = 0; w < 4; w++) {
                static const double W[][3] = {{0.9505, 1, 1.0891}, {0.8, 0.85, 0.6}, {0, 0, 0}, {96.42, 100, 82.49}};
                xyz(tag(&p, "wtpt"), W[w][0], W[w][1], W[w][2]); colorants(&p, 0); chad(&p);
                for (int k = 0; k < 3; k++) curv_gamma(tag(&p, TRC[k]), 2.2);
                snprintf(name, sizeof name, "ms-v%d-class%d-white%d", v ? 4 : 2, c, w);
                save(&p, name, ver, CLASS[c], "RGB ", "XYZ ");
            }
        // Lab PCS matrix-shaper (not conformant, accepted), no wtpt, a missing curve, the two
        // broken types.
        colorants(&p, 1);
        for (int k = 0; k < 3; k++) curv_gamma(tag(&p, TRC[k]), 2.2);
        snprintf(name, sizeof name, "ms-v%d-labpcs", v ? 4 : 2);
        save(&p, name, ver, "mntr", "RGB ", "Lab ");
        colorants(&p, 1);
        for (int k = 0; k < 2; k++) curv_gamma(tag(&p, TRC[k]), 2.2);
        snprintf(name, sizeof name, "ms-v%d-nobtrc", v ? 4 : 2);
        save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        colorants(&p, 1);
        for (int k = 0; k < 3; k++) {
            B *b = tag(&p, TRC[k]);
            curv_gamma(b, 2.2);
            b->p[0] = 0x94; b->p[1] = 0x78; b->p[2] = 0xee; b->p[3] = 0;
        }
        snprintf(name, sizeof name, "ms-v%d-monaco", v ? 4 : 2);
        save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        colorants(&p, 1);
        for (int k = 0; k < 3; k++) curv_gamma(tag(&p, TRC[k]), 2.2);
        for (int k = 0; k < 3; k++) { uint8_t *q = p.t[k].b.p; q[0] = 0x17; q[1] = 0xa5; q[2] = 0x05; q[3] = 0xb8; }
        snprintf(name, sizeof name, "ms-v%d-corbis", v ? 4 : 2);
        save(&p, name, ver, "mntr", "RGB ", "XYZ ");
        // Other spaces: rejected for RGB input.
        static const char *SPACE[] = {"GRAY", "CMYK", "Lab ", "XYZ ", "HSV "};
        for (int s = 0; s < 5; s++) {
            white(&p); colorants(&p, 0);
            for (int k = 0; k < 3; k++) curv_gamma(tag(&p, TRC[k]), 2.2);
            curv_gamma(tag(&p, "kTRC"), 2.2);
            snprintf(name, sizeof name, "ms-v%d-space%d", v ? 4 : 2, s);
            save(&p, name, ver, "mntr", SPACE[s], "XYZ ");
        }
    }
}

// ---- LUTs

static double fl(double t) { return t <= 0.008856451679 ? 841.0 / 108 * t + 16.0 / 116 : cbrt(t); }

enum { M_DISPLAY, M_IDENT, M_RANDOM, M_CHECK, M_INVERT, M_PRINT, M_CONST, MODELS };

// Device to PCS, all in 0..1 of the encoding. `lab`: 0 XYZ, 1 Lab v4, 2 Lab v2.
static void model(int m, int lab, const double in[3], double out[3]) {
    if (m == M_IDENT) { memcpy(out, in, 3 * sizeof *out); return; }
    if (m == M_RANDOM) { for (int i = 0; i < 3; i++) out[i] = rnd1(); return; }
    if (m == M_CHECK) { for (int i = 0; i < 3; i++) out[i] = rnd() & 1; return; }
    if (m == M_CONST) { out[0] = 0.5; out[1] = out[2] = 0.502; return; }
    double v[3];
    for (int i = 0; i < 3; i++) {
        double x = m == M_INVERT ? 1 - in[i] : in[i];
        v[i] = pow(x, 2.2);
        if (m == M_PRINT) v[i] = 0.012 + 0.8 * v[i];
    }
    const double *c = COLOR[0];
    double X = c[0] * v[0] + c[3] * v[1] + c[6] * v[2];
    double Y = c[1] * v[0] + c[4] * v[1] + c[7] * v[2];
    double Z = c[2] * v[0] + c[5] * v[1] + c[8] * v[2];
    if (!lab) {
        out[0] = X * 32768 / 65535; out[1] = Y * 32768 / 65535; out[2] = Z * 32768 / 65535;
        return;
    }
    double fx = fl(X / 0.9642), fy = fl(Y), fz = fl(Z / 0.8249);
    double k = lab == 2 ? 65280.0 / 65535 : 1;
    out[0] = (116 * fy - 16) / 100 * k;
    out[1] = (500 * (fx - fy) + 128) / 255 * k;
    out[2] = (200 * (fy - fz) + 128) / 255 * k;
}

// PCS to device: a rough inverse, good enough to be monotonic along the L axis.
static void back(int m, int lab, const double in[3], double out[3]) {
    if (m != M_DISPLAY && m != M_PRINT) { model(m == M_INVERT ? M_IDENT : m, lab, in, out); if (m == M_INVERT) for (int i = 0; i < 3; i++) out[i] = 1 - out[i]; return; }
    if (!lab) {
        for (int i = 0; i < 3; i++) out[i] = pow(clip(in[i] * 65535 / 32768), 1 / 2.2);
        return;
    }
    double L = in[0], a = in[1] - 0.502, b = in[2] - 0.502;
    if (m == M_PRINT) L = clip((L - 0.1) / 0.85);
    out[0] = clip(L + 1.2 * a + 0.3 * b); out[1] = clip(L - 0.6 * a); out[2] = clip(L + 0.1 * a - 1.1 * b);
}

typedef struct { int model, lab, b2a; } M;
static void eval(M m, const double in[3], double out[3]) {
    if (m.b2a) back(m.model, m.lab, in, out); else model(m.model, m.lab, in, out);
}

static void grid3(B *b, const unsigned g[3], int bytes, M m) {
    for (unsigned i = 0; i < g[0]; i++)
        for (unsigned j = 0; j < g[1]; j++)
            for (unsigned k = 0; k < g[2]; k++) {
                double in[3] = {i / (g[0] - 1.0), j / (g[1] - 1.0), k / (g[2] - 1.0)}, out[3];
                eval(m, in, out);
                for (int c = 0; c < 3; c++) if (bytes == 1) put8(b, w8(out[c])); else put16(b, w16(out[c]));
            }
}

static void lut_head(B *b, const char *t, unsigned grid, int matrix) {
    static const double MAT[][9] = {{1, 0, 0, 0, 1, 0, 0, 0, 1}, {0.9, 0.05, 0.05, 0.1, 0.8, 0.1, 0, 0.1, 0.9}, {-1, 2, 0, 0, 1, 0, 1, 1, 1}};
    type(b, t); put8(b, 3); put8(b, 3); put8(b, grid); put8(b, 0);
    for (int i = 0; i < 9; i++) s15(b, MAT[matrix][i]);
}
static void lut8(B *b, unsigned grid, int matrix, int sin_, int sout, M m) {
    lut_head(b, "mft1", grid, matrix);
    for (int c = 0; c < 3; c++) for (int i = 0; i < 256; i++) put8(b, w8(shape(sin_, i / 255.0)));
    unsigned g[3] = {grid, grid, grid};
    if (grid) grid3(b, g, 1, m);
    for (int c = 0; c < 3; c++) for (int i = 0; i < 256; i++) put8(b, w8(shape(sout, i / 255.0)));
}
static void lut16(B *b, unsigned grid, int matrix, unsigned ie, int sin_, unsigned oe, int sout, M m) {
    lut_head(b, "mft2", grid, matrix); put16(b, ie); put16(b, oe);
    for (int c = 0; c < 3; c++) for (unsigned i = 0; i < ie; i++) put16(b, w16(shape(sin_, ie > 1 ? i / (ie - 1.0) : 0)));
    unsigned g[3] = {grid, grid, grid};
    if (grid) grid3(b, g, 2, m);
    for (int c = 0; c < 3; c++) for (unsigned i = 0; i < oe; i++) put16(b, w16(shape(sout, oe > 1 ? i / (oe - 1.0) : 0)));
}
static void set_curves(B *b, int kind) {
    for (int c = 0; c < 3; c++) {
        if (kind < 5) para(b, kind, PARAMS[c]);
        else if (kind < 5 + SHAPES) curv_table(b, 256 + (unsigned)c, kind - 5);
        else if (kind == 40) { type(b, "curv"); put32(b, 0); }
        else curv_gamma(b, 1.8);
        align4(b);
    }
}
static void patch(B *b, size_t at, size_t v) { for (int i = 0; i < 4; i++) b->p[at + (size_t)i] = (uint8_t)(v >> (24 - 8 * i)); }
// `parts`: 1 B, 2 matrix, 4 M, 8 CLUT, 16 A. In a file the order of the parts is free.
static void mab(B *b, int b2a, int parts, int prec, const unsigned g[3], int cur, M m) {
    type(b, b2a ? "mBA " : "mAB "); put8(b, 3); put8(b, 3); put16(b, 0);
    size_t at = b->n;
    for (int i = 0; i < 5; i++) put32(b, 0);
    if (parts & 1) { patch(b, at, b->n); set_curves(b, cur); }
    if (parts & 2) {
        static const double MAT[] = {0.95, 0.03, 0.02, 0.02, 0.96, 0.02, 0.01, 0.04, 0.95, 0.001, -0.002, 0.003};
        patch(b, at + 4, b->n);
        for (int i = 0; i < 12; i++) s15(b, MAT[i]);
    }
    if (parts & 4) { patch(b, at + 8, b->n); set_curves(b, (cur + 1) % 19); }
    if (parts & 8) {
        patch(b, at + 12, b->n);
        for (int i = 0; i < 16; i++) put8(b, i < 3 ? g[i] : 0);
        put8(b, (unsigned)prec); put8(b, 0); put8(b, 0); put8(b, 0);
        grid3(b, g, prec, m);
        align4(b);
    }
    if (parts & 16) { patch(b, at + 16, b->n); set_curves(b, (cur + 2) % 19); }
}

static void luts(void) {
    P p = {0};
    char name[128];
    for (int v = 0; v < 2; v++)
        for (int lab = 0; lab < 2; lab++) {
            uint32_t ver = v ? V4 : V2;
            const char *pcs = lab ? "Lab " : "XYZ ";
            int l16 = lab ? 2 : 0, l8 = lab ? 1 : 0;
            char pre[32];
            snprintf(pre, sizeof pre, "lut-v%d-%s", v ? 4 : 2, lab ? "lab" : "xyz");
            for (int m = 0; m < MODELS; m++) {
                unsigned g = m == M_RANDOM || m == M_CHECK ? 5 : 17;
                white(&p);
                lut16(tag(&p, "A2B0"), g, 0, 256, 13 - m, 256, 1, (M){m, l16, 0});
                lut16(tag(&p, "B2A0"), g, 0, 2, 1, 2, 1, (M){m, l16, 1});
                snprintf(name, sizeof name, "%s-mft2-model%d", pre, m);
                save(&p, name, ver, "mntr", "RGB ", pcs);
                white(&p);
                lut8(tag(&p, "A2B0"), g, 0, 1, 1, (M){m, l8, 0});
                lut8(tag(&p, "B2A0"), g, 0, 1, 1, (M){m, l8, 1});
                snprintf(name, sizeof name, "%s-mft1-model%d", pre, m);
                save(&p, name, ver, "scnr", "RGB ", pcs);
                unsigned gs[3] = {g, g + 2, 3};
                white(&p);
                mab(tag(&p, "A2B0"), 0, 31, 2, gs, 1 + m, (M){m, l8, 0});
                mab(tag(&p, "B2A0"), 1, 31, 2, gs, 1 + m, (M){m, l8, 1});
                snprintf(name, sizeof name, "%s-mab-model%d", pre, m);
                save(&p, name, ver, "prtr", "RGB ", pcs);
            }
            // Grid and table sizes, matrices, table shapes.
            static const unsigned GR[] = {0, 2, 3, 9, 33, 49};
            for (int i = 0; i < 6; i++) {
                static const unsigned TE[] = {2, 3, 255, 4096, 1023, 0};
                white(&p);
                lut16(tag(&p, "A2B0"), GR[i], i % 3, TE[i], 13, TE[5 - i], 1, (M){M_DISPLAY, l16, 0});
                lut16(tag(&p, "B2A0"), GR[i], i % 3, TE[5 - i], 1, TE[i], 11, (M){M_DISPLAY, l16, 1});
                snprintf(name, sizeof name, "%s-mft2-grid%u", pre, GR[i]);
                save(&p, name, ver, "mntr", "RGB ", pcs);
                if (GR[i] > 33) continue;
                white(&p);
                lut8(tag(&p, "A2B0"), GR[i], i % 3, 13, 1, (M){M_DISPLAY, l8, 0});
                lut8(tag(&p, "B2A0"), GR[i], i % 3, 1, 11, (M){M_DISPLAY, l8, 1});
                snprintf(name, sizeof name, "%s-mft1-grid%u", pre, GR[i]);
                save(&p, name, ver, "mntr", "RGB ", pcs);
            }
            for (int s = 0; s < SHAPES; s++) {
                white(&p);
                lut16(tag(&p, "A2B0"), 9, 0, 256, s, 64, (s + 1) % SHAPES, (M){M_DISPLAY, l16, 0});
                snprintf(name, sizeof name, "%s-mft2-shape%d", pre, s);
                save(&p, name, ver, "mntr", "RGB ", pcs);
            }
            // Three different tables per direction, with and without a matrix-shaper beside them.
            for (int k = 0; k < 2; k++) {
                static const char *A[] = {"A2B0", "A2B1", "A2B2"}, *BA[] = {"B2A0", "B2A1", "B2A2"}, *TRC[] = {"rTRC", "gTRC", "bTRC"};
                xyz(tag(&p, "wtpt"), 0.85, 0.88, 0.7);
                for (int i = 0; i < 3; i++) {
                    lut16(tag(&p, A[i]), 9 + (unsigned)i, 0, 256, 13, 2, 1, (M){i == 1 ? M_PRINT : M_DISPLAY, l16, 0});
                    lut16(tag(&p, BA[i]), 11, 0, 2, 1, 16, 1, (M){i == 0 ? M_PRINT : M_DISPLAY, l16, 1});
                }
                if (k) { colorants(&p, 0); for (int c = 0; c < 3; c++) curv_gamma(tag(&p, TRC[c]), 2.2); }
                snprintf(name, sizeof name, "%s-intents%d", pre, k);
                save(&p, name, ver, k ? "mntr" : "prtr", "RGB ", pcs);
            }
            // mAB and mBA: every subset of the parts, both precisions.
            for (int parts = 0; parts < 32; parts++) {
                unsigned gs[3] = {5, 9, 3};
                white(&p);
                mab(tag(&p, "A2B0"), 0, parts, parts % 2 + 1, gs, parts % 19, (M){M_DISPLAY, l8, 0});
                mab(tag(&p, "B2A0"), 1, parts, 2 - parts % 2, gs, (parts + 3) % 19, (M){M_DISPLAY, l8, 1});
                snprintf(name, sizeof name, "%s-mab-parts%02d", pre, parts);
                save(&p, name, ver, "mntr", "RGB ", pcs);
            }
        }
    // An A2B1 table with 4 inputs, complete and cut, that only the black point detection of a v4
    // matrix-shaper looks at.
    for (int cut = 0; cut < 2; cut++)
        for (int v = 0; v < 2; v++) {
            white(&p);
            lut16(tag(&p, "A2B0"), 9, 0, 256, 13, 2, 1, (M){M_DISPLAY, 0, 0});
            B *b = tag(&p, "A2B1");
            lut_head(b, "mft1", 2, 0);
            b->p[8] = 4;
            for (int i = 0; i < (cut ? 100 : 4 * 256 + 16 * 3 + 3 * 256); i++) put8(b, (unsigned)i & 255);
            if (v) {
                colorants(&p, 0);
                curv_gamma(tag(&p, "rTRC"), 2.2); curv_gamma(tag(&p, "gTRC"), 2.2); curv_gamma(tag(&p, "bTRC"), 2.2);
            }
            snprintf(name, sizeof name, "lut-v%d-xyz-four%d", v ? 4 : 2, cut);
            save(&p, name, v ? V4 : V2, "mntr", "RGB ", "XYZ ");
        }
    // multiProcessElements tag: lcms2 reads it, this port does not.
    white(&p);
    B *b = tag(&p, "D2B0");
    type(b, "mpet"); put16(b, 3); put16(b, 3); put32(b, 0);
    colorants(&p, 0);
    curv_gamma(tag(&p, "rTRC"), 2.2); curv_gamma(tag(&p, "gTRC"), 2.2); curv_gamma(tag(&p, "bTRC"), 2.2);
    save(&p, "mpe", V4, "mntr", "RGB ", "XYZ ");
}

// Output profiles whose A2B1 tag exists and cannot be read: lcms2 uses an unset black point
// (docs/parity.md, Differences). Not part of `synth`: there is nothing to compare with.
static void unset(void) {
    P p = {0};
    for (int k = 0; k < 2; k++) {
        white(&p);
        lut16(tag(&p, "A2B0"), 9, 0, 256, 13, 2, 1, (M){M_PRINT, 0, 0});
        type(tag(&p, "A2B1"), "mft2");
        lut16(tag(&p, "B2A0"), 9, 0, 2, 1, 2, 1, (M){M_PRINT, 0, 1});
        lut16(tag(&p, "B2A1"), 11, 0, 2, 1, 16, 1, (M){M_PRINT, 0, 1});
        if (k) {
            colorants(&p, 0);
            curv_gamma(tag(&p, "rTRC"), 2.2); curv_gamma(tag(&p, "gTRC"), 2.2); curv_gamma(tag(&p, "bTRC"), 2.2);
        }
        save(&p, k ? "unset1" : "unset0", V2, "prtr", "RGB ", "XYZ ");
    }
}

// ---- mutations

static void mutate(int n, int nf, char **f) {
    for (int i = 0; i < nf; i++) {
        FILE *in = fopen(f[i], "rb");
        if (!in) exit(5);
        static uint8_t d[1 << 20];
        size_t len = fread(d, 1, sizeof d, in);
        fclose(in);
        const char *base = strrchr(f[i], '/') ? strrchr(f[i], '/') + 1 : f[i];
        for (int k = 0; k < n; k++) {
            uint8_t *c = malloc(len ? len : 1);
            if (!c) exit(6);
            memcpy(c, d, len);
            size_t out = len;
            for (unsigned e = 1 + rnd() % 3; e; e--) {
                // Mostly in the header, the directory and the heads of the tags.
                size_t at = rnd() % (rnd() % 4 ? (len < 1024 ? len : 1024) : len);
                static const uint32_t V[] = {0, 1, 2, 3, 0x7fff, 0x8000, 0xffff, 0x10000, 0x7fffffff, 0x80000000u, 0xffffffffu, 0xfffffff0u};
                uint32_t v = V[rnd() % 12];
                switch (rnd() % 6) {
                case 0: c[at] ^= (uint8_t)(1u << rnd() % 8); break;
                case 1: c[at] = (uint8_t)rnd(); break;
                case 2: case 3: at &= ~(size_t)3; for (size_t j = 0; j < 4 && at + j < len; j++) c[at + j] = (uint8_t)(v >> (24 - 8 * j)); break;
                case 4: at &= ~(size_t)3; { size_t from = rnd() % len & ~(size_t)3; for (size_t j = 0; j < 4 && at + j < len && from + j < len; j++) c[at + j] = c[from + j]; } break;
                default: if (!(rnd() % 4)) out = rnd() % len; else c[at] = 0; break;
                }
            }
            char path[600];
            snprintf(path, sizeof path, "%s/%.*s-m%d.icc", dir, (int)(strlen(base) - 4), base, k);
            FILE *o = fopen(path, "wb");
            if (!o || fwrite(c, 1, out, o) != out || fclose(o)) exit(7);
            free(c);
            written++;
        }
    }
}

int main(int argc, char **argv) {
    if (argc >= 3) dir = argv[2];
    if (argc == 3 && !strcmp(argv[1], "synth")) {
        shapers();
        luts();
    } else if (argc == 3 && !strcmp(argv[1], "unset")) {
        unset();
    } else if (argc >= 5 && !strcmp(argv[1], "mutate")) {
        mutate(atoi(argv[3]), argc - 4, argv + 4);
    } else {
        return 2;
    }
    printf("%d files\n", written);
    return 0;
}
