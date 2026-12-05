// Manual smoke check for the generated tynra_v2.h ABI header. This file is not
// wired into any build system; compile and run it with a gcc-class compiler:
//   zig cc -std=c11 -Wall -Wextra -Werror -Icrates/tynra_core/include crates/tynra_core/tests/header_smoke.c -o header_smoke && ./header_smoke
// Runtime checks instead of _Static_assert so MSVC (cl.exe) can also compile it.

#include "tynra_v2.h"

#include <stddef.h>
#include <stdint.h>

int tynra_v2_header_smoke(void) {
    TynraBuffer input = {NULL, 0};
    TynraMutableBuffer output = {NULL, 0};
    TynraOwnedBuffer owned = {NULL, 0, 0, 0};
    TynraRuntimeHandle runtime = 0;
    uint64_t written = 0;

    (void)input;
    (void)output;
    (void)owned;
    (void)runtime;
    (void)written;

    int failures = 0;
    if (sizeof(TynraStatus) != 4) {
        failures |= 1;  // TynraStatus must be 32 bits.
    }
    if (sizeof(TynraRuntimeHandle) != 8) {
        failures |= 2;  // Runtime handles must be 64 bits.
    }
    if (sizeof(TynraHandle) != 8) {
        failures |= 4;  // VM handles must be 64 bits.
    }
    if (sizeof(((TynraBuffer *)0)->length) != 8) {
        failures |= 8;  // Buffer length must be 64 bits.
    }
    if (sizeof(((TynraMutableBuffer *)0)->capacity) != 8) {
        failures |= 16;  // Buffer capacity must be 64 bits.
    }
    if (offsetof(TynraOwnedBuffer, owner_token) <= offsetof(TynraOwnedBuffer, capacity)) {
        failures |= 32;  // Owned buffer field order changed.
    }
    if (TYNRA_V2_ABI_VERSION != UINT32_C(0x00020004)) {
        failures |= 64;
    }
    return failures;
}

int main(void) {
    return tynra_v2_header_smoke();
}
