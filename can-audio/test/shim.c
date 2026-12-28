#include "../dsp.h"
void t_reset(void) { dsp_reset(); }
void t_push(const uint8_t *f) { push(f); }
int t_step(void) { return step(); }
void t_steps(int n, int16_t *out) { while (n--) { int d = step(); if (out) *out++ = (int16_t)d; } }
int t_fill(void) { return fill(); }
int t_gain(int mv, int supply) { return gain_for((uint16_t)mv, (uint16_t)supply); }
void t_target(int g) { gain_target = (uint16_t)g; }
void t_limit(int now, int limit) { current_limit((int16_t)now, (uint16_t)limit); }
int t_over(int now, int limit) { return over_limit((int16_t)now, (uint16_t)limit); }
int t_battery(int mv) { return battery_low((uint16_t)mv); }
int t_ducked(int g) { return ducked((uint16_t)g); }
int t_heat(int g, int t50) { return heat_limit((uint16_t)g, (uint8_t)t50); }
int t_underruns(void) { return underruns; }
int t_dry(void) { return dry; }
void t_decode(int16_t *state, const uint8_t *f, int16_t *out, int frames) {
    struct codec c = {state[0], state[1]};
    for (; frames--; f += 8) for (int i = 1; i < 8; i++) *out++ = codec_decode(&c, f[0], (int8_t)f[i]);
    state[0] = c.p1; state[1] = c.p2;
}
