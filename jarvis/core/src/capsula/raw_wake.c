#include "raw_wake.h"
#include <stddef.h>

// Same PCM scaling and quantization as send_raw_wake -> send_multi_f32.
// Keep the filter state private to one microphone across consecutive frames.
void capsula_raw_wake(float state[3], int16_t *pcm, size_t count) {
    raw_wake_filter_t filter = { .prev = state[0], .high = state[1], .peak = state[2] };
    for (size_t i = 0; i < count; ++i) {
        pcm[i] = f32_to_s16(raw_wake_sample(&filter, pcm[i] / 32768.0f));
    }
    state[0] = filter.prev;
    state[1] = filter.high;
    state[2] = filter.peak;
}
