// The reference: lcms2 2.12 (core only). Prints one line per (profile, direction, intent, flags,
// format): the hash of the converted pixels, or ERR. examples/oracle.rs prints the same lines.
//
//   oracle MODE FILE...
//
// Each profile runs in its own process; a crash or a sanitizer report prints CRASH for it.
#include <lcms2.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

// cmsFLAGS_ that the Rust crate supports.
enum { POST = 0x1, PRE = 0x10, NOCACHE = 0x40, NOOPT = 0x100, HIGH = 0x400, LOW = 0x800, BPC = 0x2000 };

static uint64_t hash(const uint8_t *p, size_t n) {
    uint64_t h = 0xcbf29ce484222325ull;
    for (size_t i = 0; i < n; i += 8) {
        uint64_t w = 0;
        size_t k = n - i < 8 ? n - i : 8;
        for (size_t j = 0; j < k; j++) w |= (uint64_t)p[i + j] << (8 * j);
        h = (h ^ w) * 0x9e3779b97f4a7c15ull;
        h ^= h >> 32;
    }
    return h;
}

static uint8_t *pixels, *work;
static size_t npix;

// "full": all 2^24 pixels. "sample": a grid of 18^3, three ramps, the greys and random pixels.
// "small": the ramps, the greys and fewer random pixels.
static void make_pixels(const char *mode) {
    int full = !strncmp(mode, "full", 4), small = !strcmp(mode, "small") || !strncmp(mode, "one:", 4);
    size_t cap = full ? 1u << 24 : 18 * 18 * 18 + 4 * 256 + 32768;
    pixels = malloc(cap * 4);
    work = malloc(cap * 4);
    if (!pixels || !work) exit(3);
    uint8_t *q = pixels;
    if (full) {
        for (uint32_t v = 0; v < 1u << 24; v++) { *q++ = v >> 16; *q++ = v >> 8; *q++ = v; }
    } else {
        if (!small)
            for (int r = 0; r < 256; r += 15) for (int g = 0; g < 256; g += 15) for (int b = 0; b < 256; b += 15) { *q++ = r; *q++ = g; *q++ = b; }
        for (int v = 0; v < 256; v++) {
            uint8_t t[12] = {v, v, v, v, 0, 0, 0, v, 0, 255, 255, v};
            memcpy(q, t, 12);
            q += 12;
        }
        uint64_t s = 88172645463325252ull;
        for (int i = 0; i < (small ? 4096 : 32768); i++) {
            s ^= s << 13; s ^= s >> 7; s ^= s << 17;
            *q++ = s >> 16; *q++ = s >> 32; *q++ = s >> 48;
        }
    }
    npix = (size_t)(q - pixels) / 3;
}

static const char *const FMT[] = {"rgb", "bgr", "rgba", "argb"};
static const cmsUInt32Number TYPE[] = {TYPE_RGB_8, TYPE_BGR_8, TYPE_RGBA_8, TYPE_ARGB_8};

static void one(const char *name, const void *d, size_t n, char way, int intent, unsigned flags, int fmt) {
    cmsHPROFILE p = cmsOpenProfileFromMem(d, (cmsUInt32Number)n), s = cmsCreate_sRGBProfile();
    cmsHTRANSFORM t = NULL;
    if (p) {
        // Two handles for the way P, as the Rust side reads each end on its own.
        cmsHPROFILE p2 = cmsOpenProfileFromMem(d, (cmsUInt32Number)n);
        t = cmsCreateTransform(way == 'F' ? s : p, TYPE[fmt], way == 'S' ? s : way == 'F' ? p : p2, TYPE[fmt], (cmsUInt32Number)intent, flags);
        cmsCloseProfile(p2);
    }
    printf("%s\t%c\t%d\t%04x\t%s\t", name, way, intent, flags, FMT[fmt]);
    if (!t) {
        printf("ERR\n");
    } else {
        size_t bpp = fmt < 2 ? 3 : 4;
        uint8_t *q = work;
        for (size_t i = 0; i < npix; i++) {
            const uint8_t *c = pixels + 3 * i;
            if (fmt == 3) *q++ = (uint8_t)(i * 7);
            if (fmt == 1) { *q++ = c[2]; *q++ = c[1]; *q++ = c[0]; } else { *q++ = c[0]; *q++ = c[1]; *q++ = c[2]; }
            if (fmt == 2) *q++ = (uint8_t)(i * 7);
        }
        // Rows of 4096 pixels, in place.
        for (size_t i = 0; i < npix; i += 4096)
            cmsDoTransform(t, work + i * bpp, work + i * bpp, (cmsUInt32Number)(npix - i < 4096 ? npix - i : 4096));
        printf("%016llx\n", (unsigned long long)hash(work, npix * bpp));
        cmsDeleteTransform(t);
    }
    if (p) cmsCloseProfile(p);
    cmsCloseProfile(s);
}

static void run(const char *mode, const char *name, const uint8_t *d, size_t n) {
    if (!strcmp(mode, "full")) {
        for (int i = 0; i < 4; i++) { one(name, d, n, 'S', i, HIGH, 0); one(name, d, n, 'S', i, 0, 0); }
    } else if (!strcmp(mode, "full-noopt")) {
        one(name, d, n, 'S', 0, NOOPT, 0);
    } else if (!strcmp(mode, "sample")) {
        static const unsigned S[] = {HIGH, NOOPT, 0, NOCACHE, BPC, HIGH | BPC, LOW, NOOPT | BPC, PRE, POST, PRE | POST, HIGH | PRE | POST};
        for (int i = 0; i < 4; i++) {
            for (unsigned k = 0; k < 12; k++) one(name, d, n, 'S', i, S[k], 0);
            for (unsigned k = 0; k < 5; k++) { one(name, d, n, 'F', i, S[k], 0); one(name, d, n, 'P', i, S[k], 0); }
        }
        for (int f = 1; f < 4; f++) { one(name, d, n, 'S', 0, HIGH, f); one(name, d, n, 'S', 0, NOOPT, f); one(name, d, n, 'S', 1, 0, f); }
    } else if (!strncmp(mode, "one:", 4)) { // one:WAY:INTENT:FLAGS:FORMAT, the pixels of "small"
        char way, fmt[8];
        int intent, f = 0;
        unsigned flags;
        if (sscanf(mode + 4, "%c:%d:%x:%7s", &way, &intent, &flags, fmt) != 4) _exit(7);
        while (f < 3 && strcmp(FMT[f], fmt)) f++;
        one(name, d, n, way, intent, flags, f);
    } else { // small
        static const unsigned S[][2] = {{0, 0}, {0, HIGH}, {0, NOOPT}, {1, BPC}, {3, 0}, {2, PRE | POST}};
        for (unsigned k = 0; k < 6; k++) one(name, d, n, 'S', (int)S[k][0], S[k][1], 0);
        one(name, d, n, 'F', 0, 0, 0);
        one(name, d, n, 'F', 1, BPC, 0);
        one(name, d, n, 'P', 3, NOOPT, 0);
    }
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    make_pixels(argv[1]);
    for (int i = 2; i < argc; i++) {
        const char *name = strrchr(argv[i], '/') ? strrchr(argv[i], '/') + 1 : argv[i];
        fflush(stdout);
        pid_t pid = fork();
        if (pid < 0) return 4;
        if (!pid) {
            alarm(300);
            FILE *f = fopen(argv[i], "rb");
            if (!f) _exit(5);
            static uint8_t d[1 << 24];
            size_t n = fread(d, 1, sizeof d, f);
            fclose(f);
            run(argv[1], name, d, n);
            fflush(stdout);
            _exit(0);
        }
        int st = 0;
        if (waitpid(pid, &st, 0) < 0) return 6;
        if (st) printf("\n%s\tCRASH\t%x\n", name, st);
    }
    return 0;
}
