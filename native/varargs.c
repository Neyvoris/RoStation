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
