#ifndef WEAVER_PHONE_IMAGE_H
#define WEAVER_PHONE_IMAGE_H
#include <stdint.h>
/* Baseline JPEG only. RGB565 output is native-endian; capacity is pixels.
 * Width/height are zero on failure; discard any partially written pixels.
 * At most 4 MiB input, 16M source pixels; output fits 480x480
 * (WEAVER_JPEG_MAX_PIXELS); no heap allocation. */
#define WEAVER_JPEG_MAX_PIXELS (480u * 480u)
enum {
    WEAVER_JPEG_OK = 0,
    WEAVER_JPEG_INVALID = 1,
    WEAVER_JPEG_UNSUPPORTED = 2,
    WEAVER_JPEG_TOO_LARGE = 3,
    WEAVER_JPEG_OUTPUT_SMALL = 4,
    WEAVER_JPEG_DECODE_ERROR = 5
};
int weaver_jpeg_decode(const uint8_t *data, uint32_t len, uint16_t *pixels,
    uint32_t capacity, uint32_t *width, uint32_t *height);
#endif
