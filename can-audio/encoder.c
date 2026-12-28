// PC side of codec.h. canplay.py compiles and loads this by itself.
#include <math.h>
#include "codec.h"

// in: frames * 7 samples. out: frames * 8 bytes. state: 2 samples, zero at the start.
void encode(int16_t *state, const int16_t *in, uint8_t *out, int frames) {
    struct codec c = {state[0], state[1]};
    for (; frames > 0; frames--, in += FRAME_SAMPLES, out += 8) {
        double best = INFINITY;
        struct codec best_c = c;
        for (int p = 0; p < PREDICTORS; p++) for (int s = 0; s <= MAX_SHIFT; s++) {
            struct codec t = c;
            uint8_t head = (uint8_t)(p << 4 | s), f[8] = {head};
            double e = 0;
            for (int i = 0; i < FRAME_SAMPLES && e < best; i++) {
                int32_t r = in[i] - codec_predict(&t, (uint8_t)p);
                r = (r + (s ? 1 << (s - 1) : 0)) >> s;
                if (r > 127) r = 127;
                if (r < -128) r = -128;
                f[i + 1] = (uint8_t)r;
                double d = in[i] - codec_decode(&t, head, (int8_t)r);
                e += d * d;
            }
            if (e < best) {
                best = e;
                best_c = t;
                for (int i = 0; i < 8; i++) out[i] = f[i];
            }
        }
        c = best_c;
    }
    state[0] = c.p1;
    state[1] = c.p2;
}
