#ifndef BIRO_MOBILE_H
#define BIRO_MOBILE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Starts the embedded Biro Rust cinema-server on 127.0.0.1.
 * Returns the bound port (> 0) on success, or 0 on failure.
 */
uint16_t biro_mobile_start_server(
    const char *data_dir,
    const char *web_root,
    uint16_t preferred_port,
    const char *device_name
);

/**
 * Stops the embedded Biro Rust cinema-server if running.
 */
void biro_mobile_stop_server(void);

/**
 * Returns the last startup error as a null-terminated UTF-8 string (empty on success).
 */
const char *biro_mobile_last_error(void);

#ifdef __cplusplus
}
#endif

#endif /* BIRO_MOBILE_H */
