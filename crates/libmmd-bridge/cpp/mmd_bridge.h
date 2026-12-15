#ifndef MODEL_VAULT_MMD_BRIDGE_H_
#define MODEL_VAULT_MMD_BRIDGE_H_

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Status codes returned by the C ABI bridge.
 */
enum MmdBridgeStatus {
    MMD_BRIDGE_OK = 0,
    MMD_BRIDGE_INVALID_ARG = 1,
    MMD_BRIDGE_PARSE_ERROR = 2,
    MMD_BRIDGE_IO_ERROR = 3,
    MMD_BRIDGE_OOM = 4,
    MMD_BRIDGE_EXCEPTION = 5
};

/**
 * Inspect a PMX buffer in memory via libMMD.
 * On success (MMD_BRIDGE_OK), *out_json receives a heap-allocated UTF-8 JSON string
 * and *out_len receives its byte length (excluding NUL).
 * On error, *out_error (if non-null) receives a heap-allocated UTF-8 diagnostic string.
 * Caller MUST free *out_json and *out_error with mmd_bridge_free_string().
 */
int mmd_bridge_analyze_pmx(
    const uint8_t* data,
    size_t size,
    char** out_json,
    size_t* out_len,
    char** out_error
);

/**
 * Inspect a VMD buffer in memory via libMMD.
 */
int mmd_bridge_analyze_vmd(
    const uint8_t* data,
    size_t size,
    char** out_json,
    size_t* out_len,
    char** out_error
);

/**
 * Inspect a PMD file path (UTF-8) via libMMD.
 */
int mmd_bridge_analyze_pmd_file(
    const char* utf8_path,
    char** out_json,
    size_t* out_len,
    char** out_error
);

/**
 * Inspect a VPD file path (UTF-8) via libMMD.
 */
int mmd_bridge_analyze_vpd_file(
    const char* utf8_path,
    char** out_json,
    size_t* out_len,
    char** out_error
);

/**
 * Free a string returned by any mmd_bridge_* function.
 */
void mmd_bridge_free_string(char* ptr);

#ifdef __cplusplus
}
#endif

#endif // MODEL_VAULT_MMD_BRIDGE_H_
