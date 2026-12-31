/* Functions with a variable number of arguments, which stable Rust cannot define. */
#include <stdarg.h>
#include <stdio.h>
int rs_android_log(int prio, const char *tag, const char *text);
int __android_log_print(int prio, const char *tag, const char *fmt, ...) {
    char b[1024];
    va_list a;
    va_start(a, fmt);
    vsnprintf(b, sizeof b, fmt, a);
    va_end(a);
    return rs_android_log(prio, tag, b);
}

/* Streams for Android code: the standard ones go to the log (crates/app/src/files.rs). */
void rs_std_write(const void *p, size_t n);
int rs_is_std(void *f);
int rs_vfprintf(void *f, const char *fmt, va_list a) {
    if (!rs_is_std(f)) return vfprintf(f, fmt, a);
    char b[2048];
    int n = vsnprintf(b, sizeof b, fmt, a);
    if (n > 0) rs_std_write(b, n < (int)sizeof b ? n : (int)sizeof b - 1);
    return n;
}
int rs_fprintf(void *f, const char *fmt, ...) {
    va_list a;
    va_start(a, fmt);
    int n = rs_vfprintf(f, fmt, a);
    va_end(a);
    return n;
}
int rs_printf(const char *fmt, ...) {
    char b[2048];
    va_list a;
    va_start(a, fmt);
    int n = vsnprintf(b, sizeof b, fmt, a);
    va_end(a);
    if (n > 0) rs_std_write(b, n < (int)sizeof b ? n : (int)sizeof b - 1);
    return n;
}
int rs_fscanf(void *f, const char *fmt, ...) {
    if (rs_is_std(f)) return EOF;
    va_list a;
    va_start(a, fmt);
    int n = vfscanf(f, fmt, a);
    va_end(a);
    return n;
}

/* `long double` is a 128-bit number on Android x86-64: 1 sign, 15 exponent and 112 fraction bits, in one
 * SSE register. The PS4 compiler target has another type, so the bits are handled here. */
#include <emmintrin.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
typedef unsigned __int128 u128;
static u128 bits(__m128i v) { u128 b; memcpy(&b, &v, 16); return b; }
static __m128i quad(u128 b) { __m128i v; memcpy(&v, &b, 16); return v; }
#define QSIGN ((u128)1 << 127)
/* Halves are rounded away from zero. */
__m128i rs_roundl(__m128i x) {
    u128 b = bits(x), s = b & QSIGN;
    int e = (int)(b >> 112 & 0x7fff) - 16383;
    if (e >= 112) return x; /* whole already, infinite or not a number */
    if (e < -1) return quad(s);
    if (e == -1) return quad(s | (u128)16383 << 112);
    u128 half = (u128)1 << (111 - e);
    b += half; /* a carry moves into the exponent, as it should */
    return quad(b & ~((half << 1) - 1));
}
long long rs_llroundl(__m128i x) {
    u128 b = bits(rs_roundl(x));
    int e = (int)(b >> 112 & 0x7fff) - 16383;
    if (e < 0) return 0;
    if (e > 62) return INT64_MIN;
    long long v = (long long)(((b & (((u128)1 << 112) - 1)) | (u128)1 << 112) >> (112 - e));
    return b & QSIGN ? -v : v;
}
static __m128i widen(double d) {
    uint64_t b;
    memcpy(&b, &d, 8);
    u128 s = (u128)(b >> 63) << 127;
    int e = b >> 52 & 0x7ff;
    uint64_t f = b & 0xfffffffffffffull;
    if (e == 0x7ff) return quad(s | (u128)0x7fff << 112 | (u128)f << 60);
    if (e == 0) {
        if (!f) return quad(s);
        e = 1;
        while (!(f >> 52)) { f <<= 1; e--; }
        f &= 0xfffffffffffffull;
    }
    return quad(s | (u128)(e - 1023 + 16383) << 112 | (u128)f << 60);
}
/* Has the precision of `double`. */
__m128i rs_strtold(const char *s, char **end, void *locale) { return widen(strtod(s, end)); }
int rs_quad_test(void) {
    static const struct { double in, out; } t[] = {{0.25, 0}, {0.5, 1}, {-0.5, -1}, {1.5, 2}, {2.4999, 2}, {-3.75, -4}, {1023.5, 1024}, {1e15, 1e15}, {0, 0}};
    for (int i = 0; i < 9; i++) {
        if (bits(rs_roundl(widen(t[i].in))) << 1 != bits(widen(t[i].out)) << 1) return i + 1;
        if (rs_llroundl(widen(t[i].in)) != (long long)t[i].out) return i + 101;
    }
    return 0;
}

/* Stops with a message, as Android does. */
void rs_abort_message(const char *text);
void rs_android_assert(const char *cond, const char *tag, const char *fmt, ...) {
    char b[1024];
    if (fmt) {
        va_list a;
        va_start(a, fmt);
        vsnprintf(b, sizeof b, fmt, a);
        va_end(a);
    } else snprintf(b, sizeof b, "assertion failed: %s", cond ? cond : "?");
    rs_android_log(7, tag ? tag : "", b);
    rs_abort_message(b);
}
void rs_syslog(int prio, const char *fmt, ...) {
    char b[1024];
    va_list a;
    va_start(a, fmt);
    vsnprintf(b, sizeof b, fmt, a);
    va_end(a);
    rs_android_log(prio, "syslog", b);
}
