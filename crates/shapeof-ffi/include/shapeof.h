#ifndef SHAPEOF_H
#define SHAPEOF_H

#include <stddef.h>
#include <stdint.h>

#define SHAPEOF_OK 0

#define SHAPEOF_INVALID_UTF8 1

#define SHAPEOF_INVALID_ARGUMENT 2

#define SHAPEOF_INTERNAL 3

#define SHAPEOF_OPENAI 0

#define SHAPEOF_ANTHROPIC 1

#define SHAPEOF_PLAIN 2

#define SHAPEOF_MAX_INPUT_UTF16 1000000

typedef struct shapeof_report {
  uint32_t status;
  uint8_t *data;
  size_t len;
} shapeof_report;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/**
 * The input is borrowed for this call. Null input requires zero length.
 * With valid arguments, a length exceeding three bytes per permitted UTF-16
 * unit yields a `too_large` report before the UTF-8 encoding is checked.
 * A null output is ignored. On return, release the report with
 * `shapeof_report_free`, including before reusing the output for another call.
 *
 * # Safety
 * A non-null input must be readable for `input_len` bytes for this call.
 * A non-null `out` must point to a writable, aligned `shapeof_report`.
 */
void shapeof_infer(const uint8_t *input,
                   size_t input_len,
                   uint32_t target,
                   struct shapeof_report *out);

/**
 * # Safety
 * `report` is null or points to the writable report initialized by
 * `shapeof_infer`. Its data and length must be unmodified. Releasing the
 * same struct again is harmless. A copy must not be released separately.
 */
void shapeof_report_free(struct shapeof_report *report);

const char *shapeof_version(void);

/**
 * Returns storage aligned for a report or input bytes. For zero bytes or an
 * allocation failure, returns null. Release with `shapeof_dealloc`.
 */
uint8_t *shapeof_alloc(size_t len);

/**
 * # Safety
 * `p` is null or came from `shapeof_alloc(len)` and has not been released.
 */
void shapeof_dealloc(uint8_t *p, size_t len);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* SHAPEOF_H */
