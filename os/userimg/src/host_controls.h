#ifndef WEAVER_HOST_CONTROLS_H
#define WEAVER_HOST_CONTROLS_H
#include <stdint.h>

/* Both keys must have been held for three seconds. Unsigned elapsed time
 * also handles the stock millisecond counter wrapping. Zero means released. */
static inline int wos_escape_due(uint32_t star, uint32_t hash, uint32_t now) {
    return star && hash && now - star >= 3000u && now - hash >= 3000u;
}

static inline void wos_escape_key(uint32_t *stamp, int down, uint32_t now) {
    if (!down) *stamp = 0;
    else if (!*stamp) *stamp = now ? now : 1u;
}
#endif
