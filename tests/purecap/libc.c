/* The parts of the C library which the tests need. */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void *set_bounds(void *ptr, size_t size);

volatile char *uart;
char *heap;

/* Capabilities have to be copied whole. */
void *memcpy(void *restrict to, const void *restrict from, size_t size) {
    char *dst = to;
    const char *src = from;
    size_t step = sizeof(void *);

    if ((size_t)dst % step == 0 && (size_t)src % step == 0) {
        for (; size >= step; size -= step, dst += step, src += step)
            *(void **)dst = *(void *const *)src;
    }
    while (size--) *dst++ = *src++;
    return to;
}

void *memmove(void *to, const void *from, size_t size) {
    char *dst = to;
    const char *src = from;

    if (dst <= src || dst >= src + size) return memcpy(to, from, size);

    size_t step = sizeof(void *);
    if ((size_t)dst % step == 0 && (size_t)src % step == 0) {
        while (size % step) size--, dst[size] = src[size];
        for (; size; size -= step)
            *(void **)(dst + size - step) = *(void *const *)(src + size - step);
    }
    while (size--) dst[size] = src[size];
    return to;
}

void *memset(void *to, int value, size_t size) {
    for (char *dst = to; size--;) *dst++ = value;
    return to;
}

int memcmp(const void *a, const void *b, size_t size) {
    const unsigned char *x = a, *y = b;
    for (; size; size--, x++, y++)
        if (*x != *y) return *x - *y;
    return 0;
}

int strcmp(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return (unsigned char)*a - (unsigned char)*b;
}

size_t strlen(const char *s) {
    size_t len = 0;
    while (s[len]) len++;
    return len;
}

int wcscmp(const int *a, const int *b) {
    while (*a && *a == *b) a++, b++;
    return *a < *b ? -1 : *a > *b;
}

/* Nothing is ever used again. */
void *malloc(size_t size) {
    size = (size + 15) & ~15ul;
    char *ptr = set_bounds(heap, size);
    heap += size;
    return ptr;
}

void free(void *ptr) { (void)ptr; }

int putchar(int c) { return *uart = c; }

struct output {
    char *buf;
    size_t size, len;
};

static void put(struct output *out, char c) {
    if (!out->buf) putchar(c);
    else if (out->len + 1 < out->size) out->buf[out->len] = c;
    out->len++;
}

static int put_number(char *end, unsigned long value, unsigned base) {
    int len = 0;
    do {
        *--end = "0123456789abcdef"[value % base];
        len++;
    } while (value /= base);
    return len;
}

/* Only good enough for small numbers. */
static int put_double(char *text, double value, int precision, int is_short) {
    char *at = text;
    if (value < 0) *at++ = '-', value = -value;

    unsigned long scale = 1;
    for (int i = 0; i < precision; i++) scale *= 10;
    unsigned long scaled = (unsigned long)(value * scale + 0.5);

    char digits[24];
    int len = put_number(digits + 24, scaled / scale, 10);
    memcpy(at, digits + 24 - len, len);
    at += len;
    if (precision) {
        *at++ = '.';
        len = put_number(digits + 24, scaled % scale, 10);
        for (int i = len; i < precision; i++) *at++ = '0';
        memcpy(at, digits + 24 - len, len);
        at += len;
        if (is_short) {
            while (at[-1] == '0') at--;
            if (at[-1] == '.') at--;
        }
    }
    return at - text;
}

static void format_to(struct output *out, const char *format, va_list args) {
    for (; *format; format++) {
        if (*format != '%') {
            put(out, *format);
            continue;
        }

        char text[64];
        const char *from = text;
        int is_left = 0, width = 0, precision = 6, is_long = 0, len = 0;
        if (*++format == '-') is_left = 1, format++;
        while (*format >= '0' && *format <= '9')
            width = width * 10 + *format++ - '0';
        if (*format == '.') {
            precision = 0;
            while (*++format >= '0' && *format <= '9')
                precision = precision * 10 + *format - '0';
        }
        while (*format == 'l') is_long = 1, format++;

        switch (*format) {
            case 'd': {
                long value = is_long ? va_arg(args, long) : va_arg(args, int);
                unsigned long size = value < 0 ? -(unsigned long)value : value;
                len = put_number(text + 64, size, 10);
                from = text + 64 - len;
                if (value < 0) text[64 - ++len] = '-', from--;
                break;
            }
            case 'u':
            case 'x': {
                unsigned long value = is_long ? va_arg(args, unsigned long)
                                              : va_arg(args, unsigned);
                len = put_number(text + 64, value, *format == 'x' ? 16 : 10);
                from = text + 64 - len;
                break;
            }
            case 'c': text[0] = va_arg(args, int), len = 1; break;
            case 's': from = va_arg(args, char *), len = strlen(from); break;
            case 'f':
            case 'g':
                len = put_double(text, va_arg(args, double), precision,
                                 *format == 'g');
                break;
            default: text[0] = *format, len = 1;
        }

        if (!is_left)
            for (int i = len; i < width; i++) put(out, ' ');
        for (int i = 0; i < len; i++) put(out, from[i]);
        if (is_left)
            for (int i = len; i < width; i++) put(out, ' ');
    }
}

int vsnprintf(char *buf, size_t size, const char *format, va_list args) {
    char none[1];
    struct output out = {size ? buf : none, size, 0};
    format_to(&out, format, args);
    if (size) buf[out.len < size ? out.len : size - 1] = 0;
    return out.len;
}

int snprintf(char *buf, size_t size, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int len = vsnprintf(buf, size, format, args);
    va_end(args);
    return len;
}

int sprintf(char *buf, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int len = vsnprintf(buf, ~0ul, format, args);
    va_end(args);
    return len;
}

int printf(const char *format, ...) {
    va_list args;
    struct output out = {0};
    va_start(args, format);
    format_to(&out, format, args);
    va_end(args);
    return out.len;
}

/* Reads %d, %lf and %s. */
int sscanf(const char *text, const char *format, ...) {
    va_list args;
    int nr_read = 0;
    va_start(args, format);
    for (; *format; format++) {
        if (*format != '%') continue;
        while (*text == ' ') text++;

        if (*++format == 's') {
            char *to = va_arg(args, char *);
            while (*text && *text != ' ') *to++ = *text++;
            *to = 0;
        } else {
            long value = 0;
            double scale = 1;
            for (; *text >= '0' && *text <= '9'; text++)
                value = value * 10 + *text - '0';
            if (*format == 'l') {
                format++;
                if (*text == '.')
                    while (*++text >= '0' && *text <= '9')
                        value = value * 10 + *text - '0', scale *= 10;
                *va_arg(args, double *) = value / scale;
            } else {
                *va_arg(args, int *) = value;
            }
        }
        nr_read++;
    }
    va_end(args);
    return nr_read;
}
