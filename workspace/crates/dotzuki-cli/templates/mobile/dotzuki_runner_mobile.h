#ifndef DOTZUKI_RUNNER_MOBILE_H
#define DOTZUKI_RUNNER_MOBILE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct MobileRuntime DotzukiMobileRunner;

/* ABI version 1 threading contract:
 * - one game thread owns tick, frame copy, and save calls;
 * - one audio callback may call audio_fill concurrently;
 * - stop the audio callback before destroy.
 * Input bits 0..7 are A, B, Select, Start, Right, Left, Up, Down.
 * Query width/height/frame_len for RGBA8 dimensions. Audio is 44100 Hz stereo interleaved f32.
 */

uint32_t dotzuki_mobile_abi_version(void);
size_t dotzuki_mobile_last_error(uint8_t *output, size_t capacity);

DotzukiMobileRunner *dotzuki_mobile_create(
    const uint8_t *pack,
    size_t pack_len,
    const uint8_t *save,
    size_t save_len);
void dotzuki_mobile_destroy(DotzukiMobileRunner *runner);

uint32_t dotzuki_mobile_width(const DotzukiMobileRunner *runner);
uint32_t dotzuki_mobile_height(const DotzukiMobileRunner *runner);
size_t dotzuki_mobile_frame_len(const DotzukiMobileRunner *runner);
bool dotzuki_mobile_tick(DotzukiMobileRunner *runner, uint8_t input_bits);
/* Optional ABI v1 extension; requires a library exporting these symbols.
 * Call on the serialized game thread. Coordinates are RGBA framebuffer pixels.
 * The zero-Rust runner queues a UI action or a map request for the next tick.
 * False means ignored. Cancel pending input on focus loss or layout changes. */
bool dotzuki_mobile_pointer_click(DotzukiMobileRunner *runner, float x, float y);
void dotzuki_mobile_cancel_pointer_input(DotzukiMobileRunner *runner);
/* Optional window services, serialized with tick. Input is a UTF-8 device
 * event (at most 64 KiB). Read channel 0 for the next platform request,
 * 1 for the UI display list after a revision, 2 for transparent RGBA,
 * or 3 for the next observed gesture. Null/short outputs return the required
 * size without consuming a request or gesture. */
bool dotzuki_mobile_host_event(const DotzukiMobileRunner *runner,
    const uint8_t *input, size_t len);
size_t dotzuki_mobile_copy_host(const DotzukiMobileRunner *runner,
    uint32_t channel, uint32_t after, uint8_t *output, size_t capacity);
/* Optional runner panel extension. First query opts in to host-rendered UI.
 * Pass 0 initially, then the displayed revision. Returns 0 if unchanged,
 * otherwise the JSON byte count. Null/short buffers do not consume updates.
 * Actions are row indices, -1 advance, -2 back, -3 contextual, -4 menu. */
size_t dotzuki_mobile_copy_panel(const DotzukiMobileRunner *runner,
    uint32_t after, uint8_t *output, size_t capacity);
bool dotzuki_mobile_panel_action(const DotzukiMobileRunner *runner,
    uint32_t revision, int32_t action);
/* Logical window units. Safe x,y,w,h, left-handed, HarmonyOS, virtual pad,
 * then up to two active crease rectangles. Output is scene, controls, details. */
bool dotzuki_mobile_touch_layout(const float *input, size_t count, float output[12]);
size_t dotzuki_mobile_copy_frame(
    const DotzukiMobileRunner *runner,
    uint8_t *output,
    size_t capacity);

/* Optional ABI v1 extension for a retained display. rect receives framebuffer
 * coordinates. Pixels are packed (stride = rect.width * 4). Zero means idle.
 * Changes accumulate across ticks; a null/short buffer queries size without
 * consuming them. Request full after creating or losing the display surface. */
typedef struct { uint32_t x, y, width, height; } DotzukiFrameRect;
size_t dotzuki_mobile_copy_frame_update(
    const DotzukiMobileRunner *runner, DotzukiFrameRect *rect,
    uint8_t *output, size_t capacity, bool full);

uint32_t dotzuki_mobile_audio_fill(
    const DotzukiMobileRunner *runner,
    float *output,
    uint32_t frames);

size_t dotzuki_mobile_export_save(
    const DotzukiMobileRunner *runner,
    uint8_t *output,
    size_t capacity);
bool dotzuki_mobile_import_save(
    DotzukiMobileRunner *runner,
    const uint8_t *save,
    size_t save_len);

#ifdef __cplusplus
}
#endif

#endif
