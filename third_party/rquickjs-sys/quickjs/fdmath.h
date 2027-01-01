/* graviton: what Math has beyond the roots, in the form that Firefox and Chrome
   have it: fdlibm. Scripts get the same last digits there on all systems, while
   the libraries of Windows, Linux and macOS each round in their own way.

   From FreeBSD's msun (e_asin.c, e_acos.c, s_atan.c, e_atan2.c, e_sinh.c,
   e_cosh.c, s_asinh.c, e_acosh.c, e_atanh.c, s_expm1.c, s_log1p.c, s_cbrt.c,
   e_log2.c), shortened.

   ====================================================
   Copyright (C) 1993, 2004 by Sun Microsystems, Inc. All rights reserved.

   Developed at SunSoft, a Sun Microsystems, Inc. business.
   Permission to use, copy, modify, and distribute this
   software is freely granted, provided that this notice
   is preserved.
   ==================================================== */
#ifndef FDMATH_H
#define FDMATH_H
#include <math.h>
#include <stdint.h>
#include <string.h>

static inline uint64_t fd_bits(double x)
{
    uint64_t u;
    memcpy(&u, &x, 8);
    return u;
}
static inline double fd_of(uint64_t u)
{
    double x;
    memcpy(&x, &u, 8);
    return x;
}
static inline int32_t fd_high(double x)
{
    return (int32_t)(fd_bits(x) >> 32);
}
static inline double fd_with_high(double x, uint32_t h)
{
    return fd_of((uint64_t)h << 32 | (uint32_t)fd_bits(x));
}
static inline double fd_cut(double x)
{
    return fd_of(fd_bits(x) & 0xffffffff00000000ull);
}

static const double fd_ln2 = 6.93147180559945286227e-01,
    fd_ln2_hi = 6.93147180369123816490e-01,
    fd_ln2_lo = 1.90821492927058770002e-10,
    fd_pio2_hi = 1.57079632679489655800e+00,
    fd_pio2_lo = 6.12323399573676603587e-17;

static double fd_asin_r(double z)
{
    double p = z * (1.66666666666666657415e-01 + z * (-3.25565818622400915405e-01 +
               z * (2.01212532134862925881e-01 + z * (-4.00555345006794114027e-02 +
               z * (7.91534994289814532176e-04 + z * 3.47933107596021167570e-05)))));
    double q = 1.0 + z * (-2.40339491173441421878e+00 + z * (2.02094576023350569471e+00 +
               z * (-6.88283971605453293030e-01 + z * 7.70381505559019352791e-02)));
    return p / q;
}

static double fd_asin(double x)
{
    int32_t hx = fd_high(x), ix = hx & 0x7fffffff;
    double z, s, r, f, c;

    if (ix >= 0x3ff00000) {
        if (fabs(x) == 1.0)
            return x * fd_pio2_hi + x * fd_pio2_lo;
        return NAN;
    }
    if (ix < 0x3fe00000)
        return ix < 0x3e500000 ? x : x + x * fd_asin_r(x * x);
    z = (1.0 - fabs(x)) * 0.5;
    s = sqrt(z);
    r = fd_asin_r(z);
    if (ix >= 0x3fef3333) {
        x = fd_pio2_hi - (2.0 * (s + s * r) - fd_pio2_lo);
    } else {
        f = fd_cut(s);
        c = (z - f * f) / (s + f);
        x = 0.5 * fd_pio2_hi - (2.0 * s * r - (fd_pio2_lo - 2.0 * c) -
                                (0.5 * fd_pio2_hi - 2.0 * f));
    }
    return hx < 0 ? -x : x;
}

static double fd_acos(double x)
{
    int32_t hx = fd_high(x), ix = hx & 0x7fffffff;
    double z, s, w, df, c;

    if (ix >= 0x3ff00000) {
        if (x == 1.0)
            return 0.0;
        return x == -1.0 ? 2.0 * fd_pio2_hi + 2.0 * fd_pio2_lo : NAN;
    }
    if (ix < 0x3fe00000) {
        if (ix <= 0x3c600000)
            return fd_pio2_hi + fd_pio2_lo;
        return fd_pio2_hi - (x - (fd_pio2_lo - x * fd_asin_r(x * x)));
    }
    if (hx < 0) {
        z = (1.0 + x) * 0.5;
        s = sqrt(z);
        w = fd_asin_r(z) * s - fd_pio2_lo;
        return 2.0 * (fd_pio2_hi - (s + w));
    }
    z = (1.0 - x) * 0.5;
    s = sqrt(z);
    df = fd_cut(s);
    c = (z - df * df) / (s + df);
    w = fd_asin_r(z) * s + c;
    return 2.0 * (df + w);
}

static double fd_atan(double x)
{
    static const double hi[4] = {
        4.63647609000806093515e-01, 7.85398163397448278999e-01,
        9.82793723247329054082e-01, 1.57079632679489655800e+00,
    }, lo[4] = {
        2.26987774529616870924e-17, 3.06161699786838301793e-17,
        1.39033110312309984516e-17, 6.12323399573676603587e-17,
    }, t[11] = {
        3.33333333333329318027e-01, -1.99999999998764832476e-01,
        1.42857142725034663711e-01, -1.11111104054623557880e-01,
        9.09088713343650656196e-02, -7.69187620504482999495e-02,
        6.66107313738753120669e-02, -5.83357013379057348645e-02,
        4.97687799461593236017e-02, -3.65315727442169155270e-02,
        1.62858201153657823623e-02,
    };
    int32_t hx = fd_high(x), ix = hx & 0x7fffffff;
    double z, w, s1, s2;
    int id;

    if (ix >= 0x44100000) {
        if (isnan(x))
            return x;
        return hx < 0 ? -hi[3] - lo[3] : hi[3] + lo[3];
    }
    if (ix < 0x3fdc0000) {
        if (ix < 0x3e400000)
            return x;
        id = -1;
    } else {
        x = fabs(x);
        if (ix < 0x3fe60000) {
            id = 0;
            x = (2.0 * x - 1.0) / (2.0 + x);
        } else if (ix < 0x3ff30000) {
            id = 1;
            x = (x - 1.0) / (x + 1.0);
        } else if (ix < 0x40038000) {
            id = 2;
            x = (x - 1.5) / (1.0 + 1.5 * x);
        } else {
            id = 3;
            x = -1.0 / x;
        }
    }
    z = x * x;
    w = z * z;
    s1 = z * (t[0] + w * (t[2] + w * (t[4] + w * (t[6] + w * (t[8] + w * t[10])))));
    s2 = w * (t[1] + w * (t[3] + w * (t[5] + w * (t[7] + w * t[9]))));
    if (id < 0)
        return x - x * (s1 + s2);
    z = hi[id] - ((x * (s1 + s2) - lo[id]) - x);
    return hx < 0 ? -z : z;
}

static double fd_atan2(double y, double x)
{
    static const double pi = 3.1415926535897931160E+00, pi_lo = 1.2246467991473531772E-16;
    int32_t hx = fd_high(x), hy = fd_high(y), k;
    double z;
    int m;

    /* zeros and infinities are the same everywhere */
    if (isnan(x) || isnan(y) || x == 0.0 || y == 0.0 || isinf(x) || isinf(y))
        return atan2(y, x);
    if (x == 1.0)
        return fd_atan(y);
    m = (hy < 0) | (hx < 0) << 1;
    k = ((hy & 0x7fffffff) - (hx & 0x7fffffff)) >> 20;
    if (k > 60) {
        z = fd_pio2_hi + 0.5 * pi_lo;
        m &= 1;
    } else if (hx < 0 && k < -60) {
        z = 0.0;
    } else {
        z = fd_atan(fabs(y / x));
    }
    switch (m) {
    case 0: return z;
    case 1: return -z;
    case 2: return pi - (z - pi_lo);
    default: return (z - pi_lo) - pi;
    }
}

static double fd_expm1(double x)
{
    static const double q1 = -3.33333333333331316428e-02, q2 = 1.58730158725481460165e-03,
        q3 = -7.93650757867487942473e-05, q4 = 4.00821782732936239552e-06,
        q5 = -2.01099218183624371326e-07;
    int32_t hx = fd_high(x), ix = hx & 0x7fffffff, k;
    double y, hi, lo, c, t, e, hxs, hfx, r1;

    if (ix >= 0x4043687a) {
        if (isnan(x))
            return x;
        if (hx < 0)
            return -1.0;
        if (x > 7.09782712893383973096e+02)
            return INFINITY;
    }
    if (ix > 0x3fd62e42) {
        if (ix < 0x3ff0a2b2) {
            k = hx < 0 ? -1 : 1;
            hi = x - k * fd_ln2_hi;
            lo = k * fd_ln2_lo;
        } else {
            k = (int32_t)(1.44269504088896338700e+00 * x + (hx < 0 ? -0.5 : 0.5));
            t = k;
            hi = x - t * fd_ln2_hi;
            lo = t * fd_ln2_lo;
        }
        x = hi - lo;
        c = (hi - x) - lo;
    } else if (ix < 0x3c900000) {
        return x;
    } else {
        k = 0;
        c = 0.0;
    }
    hfx = 0.5 * x;
    hxs = x * hfx;
    r1 = 1.0 + hxs * (q1 + hxs * (q2 + hxs * (q3 + hxs * (q4 + hxs * q5))));
    t = 3.0 - r1 * hfx;
    e = hxs * ((r1 - t) / (6.0 - x * t));
    if (k == 0)
        return x - (x * e - hxs);
    e = (x * (e - c) - c);
    e -= hxs;
    if (k == -1)
        return 0.5 * (x - e) - 0.5;
    if (k == 1)
        return x < -0.25 ? -2.0 * (e - (x + 0.5)) : 1.0 + 2.0 * (x - e);
    if (k <= -2 || k > 56) {
        y = 1.0 - (e - x);
        if (k == 1024)
            y = y * 2.0 * 0x1p1023;
        else
            y = y * fd_of((uint64_t)(0x3ff + k) << 52);
        return y - 1.0;
    }
    if (k < 20)
        y = (1.0 - fd_of((uint64_t)(0x3ff - k) << 52)) - (e - x);
    else
        y = (x - (e + fd_of((uint64_t)(0x3ff - k) << 52))) + 1.0;
    return y * fd_of((uint64_t)(0x3ff + k) << 52);
}

static double fd_log1p(double x)
{
    static const double l1 = 6.666666666666735130e-01, l2 = 3.999999999940941908e-01,
        l3 = 2.857142874366239149e-01, l4 = 2.222219843214978396e-01,
        l5 = 1.818357216161805012e-01, l6 = 1.531383769920937332e-01,
        l7 = 1.479819860511658591e-01;
    int32_t hx = fd_high(x), ax = hx & 0x7fffffff, hu = 0, k = 1;
    double hfsq, f = 0, c = 0, s, z, r, u;

    if (hx < 0x3fda827a) {
        if (ax >= 0x3ff00000)
            return x == -1.0 ? -INFINITY : NAN;
        if (ax < 0x3e200000)
            return ax < 0x3c900000 ? x : x - x * x * 0.5;
        if (hx > 0 || hx <= (int32_t)0xbfd2bec4) {
            k = 0;
            f = x;
            hu = 1;
        }
    }
    if (hx >= 0x7ff00000)
        return x + x;
    if (k != 0) {
        if (hx < 0x43400000) {
            u = 1.0 + x;
            hu = fd_high(u);
            k = (hu >> 20) - 1023;
            c = k > 0 ? 1.0 - (u - x) : x - (u - 1.0);
            c /= u;
        } else {
            u = x;
            hu = fd_high(u);
            k = (hu >> 20) - 1023;
            c = 0;
        }
        hu &= 0x000fffff;
        if (hu < 0x6a09e) {
            u = fd_with_high(u, hu | 0x3ff00000);
        } else {
            k += 1;
            u = fd_with_high(u, hu | 0x3fe00000);
            hu = (0x00100000 - hu) >> 2;
        }
        f = u - 1.0;
    }
    hfsq = 0.5 * f * f;
    if (hu == 0) {
        if (f == 0.0) {
            if (k == 0)
                return 0.0;
            c += k * fd_ln2_lo;
            return k * fd_ln2_hi + c;
        }
        r = hfsq * (1.0 - 0.66666666666666666 * f);
        if (k == 0)
            return f - r;
        return k * fd_ln2_hi - ((r - (k * fd_ln2_lo + c)) - f);
    }
    s = f / (2.0 + f);
    z = s * s;
    r = z * (l1 + z * (l2 + z * (l3 + z * (l4 + z * (l5 + z * (l6 + z * l7))))));
    if (k == 0)
        return f - (hfsq - s * (hfsq + r));
    return k * fd_ln2_hi - ((hfsq - (s * (hfsq + r) + (k * fd_ln2_lo + c))) - f);
}

static double fd_sinh(double x)
{
    int32_t ix = fd_high(x) & 0x7fffffff;
    double t, w, h = x < 0 ? -0.5 : 0.5;

    if (ix >= 0x7ff00000)
        return x + x;
    if (ix < 0x40360000) {
        if (ix < 0x3e300000)
            return x;
        t = fd_expm1(fabs(x));
        if (ix < 0x3ff00000)
            return h * (2.0 * t - t * t / (t + 1.0));
        return h * (t + t / (t + 1.0));
    }
    if (ix < 0x40862e42)
        return h * exp(fabs(x));
    if (fabs(x) <= 7.10475860073943863426e+02) {
        w = exp(0.5 * fabs(x));
        t = h * w;
        return t * w;
    }
    return x * INFINITY;
}

static double fd_cosh(double x)
{
    int32_t ix = fd_high(x) & 0x7fffffff;
    double t, w;

    if (ix >= 0x7ff00000)
        return x * x;
    if (ix < 0x3fd62e43) {
        t = fd_expm1(fabs(x));
        w = 1.0 + t;
        if (ix < 0x3c800000)
            return w;
        return 1.0 + (t * t) / (w + w);
    }
    if (ix < 0x40360000) {
        t = exp(fabs(x));
        return 0.5 * t + 0.5 / t;
    }
    if (ix < 0x40862e42)
        return 0.5 * exp(fabs(x));
    if (fabs(x) <= 7.10475860073943863426e+02) {
        w = exp(0.5 * fabs(x));
        t = 0.5 * w;
        return t * w;
    }
    return INFINITY;
}

static double fd_asinh(double x)
{
    int32_t hx = fd_high(x), ix = hx & 0x7fffffff;
    double t, w;

    if (ix >= 0x7ff00000)
        return x + x;
    if (ix < 0x3e300000)
        return x;
    if (ix > 0x41b00000) {
        w = log(fabs(x)) + fd_ln2;
    } else if (ix > 0x40000000) {
        t = fabs(x);
        w = log(2.0 * t + 1.0 / (sqrt(x * x + 1.0) + t));
    } else {
        t = x * x;
        w = fd_log1p(fabs(x) + t / (1.0 + sqrt(1.0 + t)));
    }
    return hx > 0 ? w : -w;
}

static double fd_acosh(double x)
{
    int32_t hx = fd_high(x);
    double t;

    if (!(x >= 1.0))
        return NAN;
    if (hx >= 0x41b00000)
        return hx >= 0x7ff00000 ? x + x : log(x) + fd_ln2;
    if (x == 1.0)
        return 0.0;
    if (hx > 0x40000000) {
        t = x * x;
        return log(2.0 * x - 1.0 / (x + sqrt(t - 1.0)));
    }
    t = x - 1.0;
    return fd_log1p(t + sqrt(2.0 * t + t * t));
}

static double fd_atanh(double x)
{
    double a = fabs(x), t;

    if (!(a <= 1.0))
        return NAN;
    if (a == 1.0)
        return x * INFINITY;
    if ((fd_high(x) & 0x7fffffff) < 0x3e300000)
        return x;
    if (a < 0.5) {
        t = a + a;
        t = 0.5 * fd_log1p(t + t * a / (1.0 - a));
    } else {
        t = 0.5 * fd_log1p((a + a) / (1.0 - a));
    }
    return x < 0 ? -t : t;
}

static double fd_cbrt(double x)
{
    int32_t hx = fd_high(x) & 0x7fffffff;
    uint32_t sign = fd_high(x) & 0x80000000;
    double r, s, t = 0.0, w;

    if (hx >= 0x7ff00000 || x == 0.0)
        return x + x;
    if (hx < 0x00100000) {
        t = 0x1p54 * x;
        t = fd_of((uint64_t)(sign | ((fd_high(t) & 0x7fffffff) / 3 + 696219795)) << 32);
    } else {
        t = fd_of((uint64_t)(sign | (hx / 3 + 715094163)) << 32);
    }
    r = (t * t) * (t / x);
    t = t * ((1.87595182427177009643 + r * (-1.88497979543377169875 + r * 1.621429720105354466140)) +
             ((r * r) * r) * (-0.758397934778766047437 + r * 0.145996192886612446982));
    t = fd_of((fd_bits(t) + 0x80000000) & 0xffffffffc0000000ull);
    s = t * t;
    r = x / s;
    w = t + t;
    r = (r - t) / (w + r);
    return t + t * r;
}

#endif
