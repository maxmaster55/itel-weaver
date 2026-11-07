#include <assert.h>
#include "../src/host_controls.h"

int main(void) {
    uint32_t star = 0, hash = 0;
    wos_escape_key(&star, 1, 100);
    assert(!wos_escape_due(star, hash, 5000));
    wos_escape_key(&hash, 1, 2500);
    assert(!wos_escape_due(star, hash, 3100));
    assert(!wos_escape_due(star, hash, 5499));
    assert(wos_escape_due(star, hash, 5500));
    wos_escape_key(&hash, 1, 4000); /* repeats must not restart the hold */
    assert(hash == 2500);
    wos_escape_key(&star, 0, 5501);
    assert(!wos_escape_due(star, hash, 6000));
    wos_escape_key(&star, 1, 6001);
    assert(!wos_escape_due(star, hash, 9000));
    assert(wos_escape_due(star, hash, 9001));
    assert(!wos_escape_due(UINT32_MAX - 2000u, UINT32_MAX - 1000u, 1998));
    assert(wos_escape_due(UINT32_MAX - 2000u, UINT32_MAX - 1000u, 1999));
    return 0;
}
