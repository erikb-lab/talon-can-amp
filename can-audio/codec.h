// Sound compression for the bus: 7 samples in one 8-byte CAN frame, instead of 4.
// The same file runs on the controller and on the PC (encoder.c), so both predict alike.
//
// Byte 0: predictor << 4 | shift. Bytes 1-7: how far each sample is from its prediction,
// divided by 2^shift. The predictors forget slowly, so a lost frame heals by itself.
#pragma once
#include <stdint.h>

#define FRAME_SAMPLES 7
#define PREDICTORS    4
#define MAX_SHIFT     9

struct codec { int16_t p1, p2; };               // the last two samples

#ifdef __XC16__
#define MUL16(a, b) __builtin_mulss(a, b)
#else
#define MUL16(a, b) ((int32_t)(a) * (b))
#endif

static inline int32_t codec_predict(const struct codec *c, uint8_t predictor) {
    static const int16_t k1[PREDICTORS] = {0, 60, 122, 115}, k2[PREDICTORS] = {0, 0, -60, -52};
    return (MUL16(c->p1, k1[predictor]) + MUL16(c->p2, k2[predictor])) >> 6;
}

static inline int16_t codec_decode(struct codec *c, uint8_t head, int8_t r) {
    int32_t v = codec_predict(c, head >> 4 & (PREDICTORS - 1)) + MUL16(r, 1 << (head & 15));
    if (v > 32767) v = 32767;
    if (v < -32768) v = -32768;
    c->p2 = c->p1;
    c->p1 = (int16_t)v;
    return (int16_t)v;
}
