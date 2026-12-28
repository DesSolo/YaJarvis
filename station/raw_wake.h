#ifndef JARVIS_RAW_WAKE_H
#define JARVIS_RAW_WAKE_H

#include <math.h>
#include <stdint.h>

static int16_t f32_to_s16(float x) {
    if (x != x) return 0;
    if (x >= 1.0f) return 32767;
    if (x <= -1.0f) return -32768;
    return (int16_t)(x * 32768.0f);
}

/* Raw ALSA lacks the firmware's level control. Give the second wake detector
 * a speech-band signal without changing the primary mic, recording or call. */
typedef struct {
    float prev, high, peak;
} raw_wake_filter_t;

static float raw_wake_sample(raw_wake_filter_t *state, float x) {
    // At 16 kHz: remove DC and low rumble (~100 Hz), track peaks with a 0.5 s release.
    state->high = x - state->prev + 0.96f * state->high;
    state->prev = x;
    state->peak = fmaxf(fabsf(state->high), state->peak * 0.999875f);
    // Boost quiet input by at most 18 dB. Loud speech needs no extra gain.
    float gain = 0.1f / fmaxf(state->peak, 0.0125f);
    return state->high * fmaxf(1.0f, gain);
}

#endif
