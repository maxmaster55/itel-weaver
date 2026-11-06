/* Host test for the phone JPEG adapter (image.c + TJpgDec).
 * usage: image-test FILE.jpg CODE WIDTH HEIGHT [REF.rgb]
 * Decodes FILE, expects the result CODE and size, optionally compares with a
 * reference RGB24 decode of the same size (mean error per channel), and
 * checks that truncated input and a too-small output buffer are rejected. */
#include "../image.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint8_t *slurp(const char *path, long *size) {
    FILE *f = fopen(path, "rb");
    uint8_t *b;
    if (!f) return NULL;
    fseek(f, 0, SEEK_END); *size = ftell(f); fseek(f, 0, SEEK_SET);
    b = malloc(*size ? *size : 1);
    if (fread(b, 1, *size, f) != (size_t)*size) { fclose(f); free(b); return NULL; }
    fclose(f);
    return b;
}

#define FAIL(...) do { fprintf(stderr, "FAIL %s: ", argv[1]); fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); return 1; } while (0)

int main(int argc, char **argv) {
    static uint16_t pixels[WEAVER_JPEG_MAX_PIXELS];
    uint32_t w, h, ew, eh;
    long size, ref_size;
    int code, expect;
    uint8_t *data, *ref;
    if (argc < 5) { fprintf(stderr, "usage: image-test FILE CODE W H [REF]\n"); return 2; }
    data = slurp(argv[1], &size);
    if (!data) FAIL("cannot read");
    expect = atoi(argv[2]); ew = atoi(argv[3]); eh = atoi(argv[4]);
    code = weaver_jpeg_decode(data, size, pixels, WEAVER_JPEG_MAX_PIXELS, &w, &h);
    if (code != expect) FAIL("result %d, expected %d", code, expect);
    if (code) {
        if (w || h) FAIL("size not cleared on failure");
        printf("PASS %s rejected with %d\n", argv[1], code);
        free(data);
        return 0;
    }
    if (w != ew || h != eh) FAIL("size %ux%u, expected %ux%u", w, h, ew, eh);
    if (argc > 5) {
        double err = 0;
        ref = slurp(argv[5], &ref_size);
        if (!ref || ref_size != (long)(w * h * 3)) FAIL("reference size mismatch");
        for (uint32_t i = 0; i < w * h; i++) {
            uint16_t v = pixels[i];
            int r = (v >> 11) << 3, g = ((v >> 5) & 63) << 2, b = (v & 31) << 3;
            err += abs(r - ref[i * 3]) + abs(g - ref[i * 3 + 1]) + abs(b - ref[i * 3 + 2]);
        }
        err /= w * h * 3.0;
        if (err > 8.0) FAIL("mean channel error %.2f", err);
        printf("  mean channel error vs reference %.2f\n", err);
        free(ref);
    }
    /* A buffer one pixel short must be refused before decoding. */
    if (weaver_jpeg_decode(data, size, pixels, w * h - 1, &w, &h) != WEAVER_JPEG_OUTPUT_SMALL || w || h)
        FAIL("small output buffer accepted");
    /* Losing the tail (and the EOI marker) must not produce a picture. */
    if (weaver_jpeg_decode(data, size - 16, pixels, WEAVER_JPEG_MAX_PIXELS, &w, &h) == WEAVER_JPEG_OK)
        FAIL("truncated input accepted");
    printf("PASS %s %ux%u\n", argv[1], ew, eh);
    free(data);
    return 0;
}
