// The lcms2 side of the benchmark; examples/bench.rs does the same work. Prints
// `case<TAB>ns per pixel` (or `case<TAB>ms` for the creation of a transform), best of the rounds.
//
//   bench SECONDS PROFILE...
#define _GNU_SOURCE
#include <lcms2.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec * 1e9 + (double)t.tv_nsec;
}

// "photo": smooth gradients with a little noise. "random": every pixel different.
static void image(uint8_t *p, int size, int photo, int alpha) {
    uint64_t s = 88172645463325252ull;
    for (int y = 0; y < size; y++)
        for (int x = 0; x < size; x++) {
            s ^= s << 13; s ^= s >> 7; s ^= s << 17;
            if (photo) {
                unsigned n = (unsigned)(s >> 40);
                *p++ = (uint8_t)(x * 200 / size + 20 + n % 4);
                *p++ = (uint8_t)(y * 200 / size + 30 + n / 4 % 4);
                *p++ = (uint8_t)((x + y) * 100 / size + 25 + n / 16 % 4);
            } else {
                *p++ = (uint8_t)(s >> 16); *p++ = (uint8_t)(s >> 32); *p++ = (uint8_t)(s >> 48);
            }
            if (alpha) *p++ = 255;
        }
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    double seconds = atof(argv[1]);
    static const struct { const char *name; unsigned flags; } F[] = {{"highres", cmsFLAGS_HIGHRESPRECALC}, {"noopt", cmsFLAGS_NOOPTIMIZE}};
    for (int a = 2; a < argc; a++) {
        FILE *f = fopen(argv[a], "rb");
        if (!f) return 3;
        static uint8_t d[1 << 22];
        size_t n = fread(d, 1, sizeof d, f);
        fclose(f);
        const char *base = strrchr(argv[a], '/') ? strrchr(argv[a], '/') + 1 : argv[a];
        for (int k = 0; k < 2; k++) {
            cmsHPROFILE s = cmsCreate_sRGBProfile();
            double best = 1e18, end = now() + seconds * 1e9 / 2;
            do {
                double t0 = now();
                cmsHPROFILE p = cmsOpenProfileFromMem(d, (cmsUInt32Number)n);
                cmsHPROFILE q = cmsCreate_sRGBProfile();
                cmsHTRANSFORM t = cmsCreateTransform(p, TYPE_RGB_8, q, TYPE_RGB_8, 0, F[k].flags);
                double e = now() - t0;
                if (!t) return 4;
                cmsDeleteTransform(t); cmsCloseProfile(p); cmsCloseProfile(q);
                if (e < best) best = e;
            } while (now() < end);
            printf("%s %s create (ms)\t%.4f\n", base, F[k].name, best / 1e6);
            for (int c = 0; c < 5; c++) {
                int size = c == 1 ? 512 : 256, photo = c != 2, alpha = c >= 3;
                if (k && c) break;
                cmsUInt32Number type = c == 3 ? TYPE_RGBA_8 : c == 4 ? TYPE_ARGB_8 : TYPE_RGB_8, bpp = alpha ? 4 : 3;
                cmsHPROFILE p = cmsOpenProfileFromMem(d, (cmsUInt32Number)n);
                cmsHTRANSFORM t = cmsCreateTransform(p, type, s, type, 0, F[k].flags);
                size_t len = (size_t)size * (size_t)size * bpp;
                uint8_t *src = malloc(len), *buf = malloc(len);
                if (!t || !src || !buf) return 5;
                image(src, size, photo, alpha);
                best = 1e18;
                end = now() + seconds * 1e9;
                do {
                    memcpy(buf, src, len);
                    double t0 = now();
                    cmsDoTransformLineStride(t, buf, buf, (cmsUInt32Number)size, (cmsUInt32Number)size, (cmsUInt32Number)size * bpp, (cmsUInt32Number)size * bpp, 0, 0);
                    double e = now() - t0;
                    if (e < best) best = e;
                } while (now() < end);
                printf("%s %s %s %s %d\t%.4f\n", base, F[k].name, c == 3 ? "rgba" : c == 4 ? "argb" : "rgb", photo ? "photo" : "random", size, best / ((double)size * size));
                free(src); free(buf);
                cmsDeleteTransform(t); cmsCloseProfile(p);
            }
            cmsCloseProfile(s);
        }
    }
    return 0;
}
