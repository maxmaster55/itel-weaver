/* Bounded device adapter around ChaN's TJpgDec; no framebuffer or USB access. */
#include "image.h"
#include "../vendor/tjpgd/tjpgd.h"
#include <stddef.h>
#include <string.h>

#define INPUT_LIMIT (4u * 1024u * 1024u)
#define SOURCE_PIXEL_LIMIT (16u * 1024u * 1024u)
/* Decoded pictures fit in OUTPUT_MAX x OUTPUT_MAX: enough for the viewer's
 * 2x zoom on a 240x224 area, and at most 450 KiB of RGB565. */
#define OUTPUT_MAX 480u

typedef struct {
    const uint8_t *data;
    size_t length, offset;
    uint16_t *pixels;
    uint32_t capacity;
    uint32_t width, height;     /* decoder output after 1/2^scale */
    uint32_t step;              /* extra integer subsampling after scale */
    uint32_t out_w, out_h;      /* stored picture size */
} ImageInput;

static unsigned be16(const uint8_t *p) { return (unsigned)p[0] * 256u + p[1]; }

/* Validate marker/table bounds before the tiny decoder sees them. Also require
 * EOI: TJpgDec can finish all MCUs without consuming a truncated final marker. */
static int jpeg_header(const uint8_t *data, size_t len) {
    size_t pos = 2;
    unsigned components = 0;
    uint8_t ids[3] = {0};
    if (len < 4 || data[0] != 255 || data[1] != 0xd8) return WEAVER_JPEG_INVALID;
    while (pos < len) {
        unsigned marker, size;
        const uint8_t *p;
        if (data[pos++] != 255) return WEAVER_JPEG_INVALID;
        while (pos < len && data[pos] == 255) pos++;
        if (pos >= len) return WEAVER_JPEG_INVALID;
        marker = data[pos++];
        if (marker == 0xd8 || marker == 0xd9 || !marker || (marker >= 0xd0 && marker <= 0xd7)) return WEAVER_JPEG_INVALID;
        if (len - pos < 2) return WEAVER_JPEG_INVALID;
        size = be16(data + pos);
        if (size < 2 || size > len - pos) return WEAVER_JPEG_INVALID;
        p = data + pos + 2;
        pos += size;
        size -= 2;
        if (marker == 0xc0) {
            unsigned w, h, n;
            if (components || size < 6) return WEAVER_JPEG_INVALID;
            n = p[5];
            if ((n != 1 && n != 3) || p[0] != 8) return WEAVER_JPEG_UNSUPPORTED;
            if (size != 6 + 3 * n) return WEAVER_JPEG_INVALID;
            w = be16(p + 3); h = be16(p + 1);
            if (!w || !h) return WEAVER_JPEG_INVALID;
            if ((uint64_t)w * h > SOURCE_PIXEL_LIMIT) return WEAVER_JPEG_TOO_LARGE;
            for (unsigned i = 0; i < n; i++) {
                unsigned sampling = p[7 + i * 3];
                ids[i] = p[6 + i * 3];
                if (p[8 + i * 3] > 3) return WEAVER_JPEG_UNSUPPORTED;
                if ((i && sampling != 0x11) || (!i && sampling != 0x11 && sampling != 0x21 && sampling != 0x22)) return WEAVER_JPEG_UNSUPPORTED;
                for (unsigned j = 0; j < i; j++) if (ids[i] == ids[j]) return WEAVER_JPEG_INVALID;
            }
            components = n;
        } else if (marker == 0xc4) {
            size_t at = 0;
            while (at < size) {
                unsigned table, count = 0, slots = 1;
                if (size - at < 17) return WEAVER_JPEG_INVALID;
                table = p[at++];
                if (table & 0xee) return WEAVER_JPEG_UNSUPPORTED;
                for (unsigned i = 0; i < 16; i++) {
                    unsigned codes = p[at + i];
                    slots *= 2;
                    if (codes > slots) return WEAVER_JPEG_INVALID;
                    slots -= codes; count += codes;
                }
                at += 16;
                if (!count || count > 256 || count > size - at) return WEAVER_JPEG_INVALID;
                for (unsigned i = 0; i < count; i++) {
                    unsigned symbol = p[at++];
                    if (!(table & 0x10)) { if (symbol > 11) return WEAVER_JPEG_INVALID; }
                    else if ((symbol & 15) > 10 || (!(symbol & 15) && symbol != 0 && symbol != 0xf0)) return WEAVER_JPEG_INVALID;
                }
            }
        } else if (marker == 0xdb) {
            if (!size || size % 65) return WEAVER_JPEG_UNSUPPORTED;
            for (unsigned at = 0; at < size; at += 65) {
                if (p[at] > 3) return WEAVER_JPEG_UNSUPPORTED;
                for (unsigned i = 1; i <= 64; i++) if (!p[at + i]) return WEAVER_JPEG_INVALID;
            }
        } else if (marker == 0xdd) {
            if (size != 2) return WEAVER_JPEG_INVALID;
        } else if (marker == 0xda) {
            if (!components || size != 4 + 2 * components || p[0] != components) return WEAVER_JPEG_INVALID;
            for (unsigned i = 0; i < components; i++) {
                if (p[1 + 2 * i] != ids[i] || p[2 + 2 * i] != (i ? 0x11 : 0)) return WEAVER_JPEG_UNSUPPORTED;
            }
            if (p[1 + 2 * components] || p[2 + 2 * components] != 63 || p[3 + 2 * components]) return WEAVER_JPEG_UNSUPPORTED;
            while (pos < len) {
                if (data[pos++] != 255) continue;
                while (pos < len && data[pos] == 255) pos++;
                if (pos >= len) break;
                marker = data[pos++];
                if (marker == 0xd9) return WEAVER_JPEG_OK;
                if (marker && (marker < 0xd0 || marker > 0xd7)) return WEAVER_JPEG_INVALID;
            }
            return WEAVER_JPEG_INVALID;
        } else if ((marker < 0xe0 || marker > 0xef) && marker != 0xfe) {
            return WEAVER_JPEG_UNSUPPORTED;
        }
    }
    return WEAVER_JPEG_INVALID;
}

static size_t image_read(JDEC *decoder, uint8_t *out, size_t count) {
    ImageInput *input = decoder->device;
    size_t left = input->length - input->offset;
    if (count > left) count = left;
    if (out && count) memcpy(out, input->data + input->offset, count);
    input->offset += count;
    return count;
}
static int image_output(JDEC *decoder, void *bitmap, JRECT *rect) {
    ImageInput *input = decoder->device;
    const uint16_t *source = bitmap;
    uint32_t columns, rows, step = input->step;
    if (rect->left > rect->right || rect->top > rect->bottom || rect->right >= input->width || rect->bottom >= input->height) return 0;
    columns = (uint32_t)rect->right - rect->left + 1;
    rows = (uint32_t)rect->bottom - rect->top + 1;
    for (uint32_t row = 0; row < rows; row++) {
        uint32_t y = (uint32_t)rect->top + row;
        if (y % step) continue;
        for (uint32_t col = 0; col < columns; col++) {
            uint32_t x = (uint32_t)rect->left + col, offset;
            if (x % step) continue;
            offset = (y / step) * input->out_w + x / step;
            if (offset >= input->capacity) return 0;
            input->pixels[offset] = source[row * columns + col];
        }
    }
    return 1;
}
int weaver_jpeg_decode(const uint8_t *data, uint32_t len, uint16_t *pixels,
    uint32_t capacity, uint32_t *width, uint32_t *height) {
    uint32_t work[896]; /* 3.5 KiB pool, naturally aligned for decoder tables. */
    JDEC decoder;
    ImageInput input;
    JRESULT result;
    unsigned scale;
    uint32_t big;
    int error;
    if (width) *width = 0;
    if (height) *height = 0;
    if (!data || !pixels || !width || !height || !len) return WEAVER_JPEG_INVALID;
    if (len > INPUT_LIMIT) return WEAVER_JPEG_TOO_LARGE;
    error = jpeg_header(data, len);
    if (error) return error;
    memset(&input, 0, sizeof input);
    input.data = data; input.length = len; input.pixels = pixels; input.capacity = capacity;
    result = jd_prepare(&decoder, image_read, work, sizeof work, &input);
    if (result != JDR_OK) return result == JDR_FMT2 || result == JDR_FMT3 ? WEAVER_JPEG_UNSUPPORTED : WEAVER_JPEG_DECODE_ERROR;
    /* Let the decoder shrink by up to 8 (cheap: 1/8 skips the IDCT), then
     * drop whole rows/columns for anything still too big. */
    for (scale = 0; scale < 3; scale++)
        if (((uint32_t)decoder.width >> scale) <= OUTPUT_MAX && ((uint32_t)decoder.height >> scale) <= OUTPUT_MAX) break;
    input.width = (uint32_t)decoder.width >> scale;
    input.height = (uint32_t)decoder.height >> scale;
    if (!input.width || !input.height) return WEAVER_JPEG_TOO_LARGE;
    big = input.width > input.height ? input.width : input.height;
    input.step = (big + OUTPUT_MAX - 1) / OUTPUT_MAX;
    input.out_w = (input.width + input.step - 1) / input.step;
    input.out_h = (input.height + input.step - 1) / input.step;
    if ((uint64_t)input.out_w * input.out_h > capacity) return WEAVER_JPEG_OUTPUT_SMALL;
    result = jd_decomp(&decoder, image_output, scale);
    if (result != JDR_OK) return WEAVER_JPEG_DECODE_ERROR;
    *width = input.out_w; *height = input.out_h;
    return WEAVER_JPEG_OK;
}
