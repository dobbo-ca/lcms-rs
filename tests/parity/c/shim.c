// The C side of the differential fuzz target: one transform, in place, RGB_8. Returns 0 if lcms2
// makes no transform. `way`: 0 to sRGB, 1 from sRGB, 2 from the profile to itself.
#include <lcms2.h>

int lcms_shim(const void *icc, unsigned n, int way, int intent, unsigned flags, void *px, unsigned count) {
    cmsHPROFILE p = cmsOpenProfileFromMem(icc, n), q = cmsOpenProfileFromMem(icc, n), s = cmsCreate_sRGBProfile();
    cmsHTRANSFORM t = NULL;
    if (p && q && s)
        t = cmsCreateTransform(way == 1 ? s : p, TYPE_RGB_8, way == 0 ? s : q, TYPE_RGB_8, (cmsUInt32Number)intent, flags);
    if (t) {
        cmsDoTransform(t, px, px, count);
        cmsDeleteTransform(t);
    }
    if (p) cmsCloseProfile(p);
    if (q) cmsCloseProfile(q);
    if (s) cmsCloseProfile(s);
    return t != NULL;
}
