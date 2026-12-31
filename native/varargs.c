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
