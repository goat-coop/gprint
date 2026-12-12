#ifndef GPRINT_H
#define GPRINT_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Starts the FreeRTOS LwIP HTTP + WebSocket proxy task on the given TCP port.
 *
 * Returns 0 on success, or a negative error code on failure.
 */
int32_t gprint_freertos_start(uint16_t port);

/**
 * Registers a LAN printer with the proxy state hub.
 *
 * All string arguments must be non-null, NUL-terminated UTF-8 strings.
 * Returns 0 on success, or -1 if any argument is null or invalid UTF-8.
 */
int32_t gprint_register_printer(
    const char *id,
    const char *name,
    const char *model,
    const char *driver_id,
    const char *host,
    uint16_t port
);

#ifdef __cplusplus
}
#endif

#endif /* GPRINT_H */
