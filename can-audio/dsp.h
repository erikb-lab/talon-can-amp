// Sample buffer, volume and PWM maths of the amp. No hardware access, so test/ can run it
// on a PC. push() is called from the main loop, step() from the 40 kHz interrupt.
#pragma once
#include "codec.h"

#define SAMPLE_RATE  40000u         // two per PWM period, one for each half
#define HALF         3000           // PWM counts for 100 % duty (20 kHz, centre aligned)
#define MAX_D        2760           // 92 %: the low sides must switch on to recharge the bootstraps
#define DEAD_TICKS   60             // 0.5 us
#define COMP_ZONE    16

// The volume limit. 60 W sine into 6 ohm = 26.8 V peak, for a
// speaker rated 80 W. Enforced here whatever the PC asks.
#define MAX_PEAK_MV  26833u

#define BUF_FRAMES   1024u          // power of two, 179 ms
#define START_FILL   570u           // start after 100 ms

static uint8_t ring[BUF_FRAMES][8];                 // still compressed
static volatile uint16_t head, tail;                // head: next write, tail: being read
static uint8_t at;                                  // next byte of the frame, 0: take a new one
static struct codec decoder;
static volatile uint8_t flowing;                    // 0 until START_FILL is reached
static volatile uint16_t underruns, dry;            // dry: periods in a row without data
static volatile uint16_t gain, gain_target;         // PWM counts at full scale x 16
static uint16_t duck = 4096;                        // current limiter, 4096 = not limiting
static int16_t held;
static int32_t err;

static uint16_t fill(void) { return (uint16_t)(head - tail) & (BUF_FRAMES - 1); }

static void dsp_reset(void) {
    head = tail = 0;
    at = 0;
    decoder.p1 = decoder.p2 = 0;
    flowing = 0;
    underruns = dry = 0;
    gain = gain_target = 0;
    held = 0;
    err = 0;
    duck = 4096;
}

static void push(const uint8_t *frame) {
    uint16_t next = (head + 1) & (BUF_FRAMES - 1);
    if (next == tail) return;                       // full: drop
    for (uint8_t i = 0; i < 8; i++) ring[head][i] = frame[i];
    head = next;
}

// Peak output in mV and supply in mV to gain. Same loudness on any supply, up to clipping.
static uint16_t gain_for(uint16_t peak_mv, uint16_t supply_mv) {
    if (peak_mv > MAX_PEAK_MV) peak_mv = MAX_PEAK_MV;
    if (supply_mv < 5000) return 0;
    uint32_t counts16 = (uint32_t)peak_mv * (HALF / 8) / (supply_mv / 128);     // x 16
    return counts16 > MAX_D * 16UL ? MAX_D * 16u : (uint16_t)counts16;
}

// Heat: full volume up to 70 C, a quarter of the voltage at 85 C, off at 90 C and not back on
// above 75 C. t50 is degrees C + 50. The sensor sits on the board, so the MOSFETs are hotter.
#define HOT_LESS  (70 + 50)
#define HOT_LEAST (85 + 50)
#define HOT_OFF   (90 + 50)
#define HOT_AGAIN (75 + 50)
static uint16_t heat_limit(uint16_t g, uint8_t t50) {
    if (t50 <= HOT_LESS) return g;
    if (t50 >= HOT_LEAST) return g / 4;
    return (uint16_t)((uint32_t)g * (uint16_t)(20 - (t50 - HOT_LESS)) / 20);
}

// Limit on what the amp draws from its supply. Call every millisecond with the measured
// current and the limit, both in sensor counts above rest. Turns down fast, up slowly.
static void current_limit(int16_t now, uint16_t limit) {
    if (now > 0 && (uint16_t)now > limit) {
        // The current goes with the square of the volume, so this overshoots a little: good.
        uint16_t d = (uint16_t)((uint32_t)duck * limit / (uint16_t)now);
        duck = d < 128 ? 128 : d;
    } else if (duck < 4096) {
        duck += 1 + (4096 - duck) / 512;            // back up in 1 to 2 s
    }
}
// A short, or a limit that does not hold: 1 = switch off. A bass hit may pass the limit for the
// few milliseconds the limiter needs, so only a big excess (5 A = 18 counts) trips at once.
static uint8_t over_ms;
static uint8_t over_limit(int16_t now, uint16_t limit) {
    if (now <= 0 || (uint16_t)now <= limit + limit / 4 + 4) { over_ms = 0; return 0; }
    return (uint16_t)now > 2 * limit + 18 || ++over_ms >= 40;
}
static uint16_t ducked(uint16_t g) { return (uint16_t)((uint32_t)g * duck >> 12); }

// Battery protection, whatever the PC says. Call every 20 ms, playing or not. Returns 1 once the
// supply has been at 9 V or less for a minute, until it is back at 10 V. Uses a 1.3 s average, and
// time above 9 V counts backwards, so that neither a bass hit nor the pause after it decides.
#define LOW_MV     9000u
#define LOW_BACK   10000u
#define LOW_TICKS  3000u
static uint32_t slow_x64;
static uint16_t low_ticks;
static uint8_t battery_empty;
static uint8_t battery_low(uint16_t mv) {
    if (!slow_x64) slow_x64 = (uint32_t)mv * 64;
    slow_x64 += mv - (slow_x64 >> 6);
    uint16_t slow = (uint16_t)(slow_x64 >> 6);
    if (slow <= LOW_MV) {
        if (low_ticks < LOW_TICKS && ++low_ticks == LOW_TICKS) battery_empty = 1;
    } else if (low_ticks && !battery_empty) {
        low_ticks--;
    }
    if (battery_empty && slow >= LOW_BACK) { battery_empty = 0; low_ticks = 0; }
    return battery_empty;
}

#ifdef __XC16__
#define MUL_SU(a, b) __builtin_mulsu(a, b)
#else
#define MUL_SU(a, b) ((int32_t)(int16_t)(a) * (int32_t)(uint16_t)(b))
#endif

// Half a PWM period: returns the duty difference between the legs, -MAX_D..MAX_D.
static int16_t step(void) {
    if (!flowing && fill() >= START_FILL) flowing = 1;
    if (flowing && tail != head) {
        const uint8_t *f = ring[tail];
        held = codec_decode(&decoder, f[0], (int8_t)f[++at]);
        if (at == FRAME_SAMPLES) {
            at = 0;
            tail = (tail + 1) & (BUF_FRAMES - 1);
        }
        dry = 0;
    } else {
        if (flowing) { flowing = 0; underruns++; }
        if (dry < 0xFFFF) dry++;
        held -= held / 128 + (held > 0) - (held < 0);        // glide to silence, no click
    }
    // Full range in about 0.14 s up and 0.03 s down, so that the limits act in time
    if (gain < gain_target) gain = gain_target - gain > 8 ? gain + 8 : gain_target;
    else if (gain > gain_target) gain = gain - gain_target > 32 ? gain - 32 : gain_target;

    int32_t x = MUL_SU(held, gain);                         // counts x 2^19
    // Give back what the dead time takes away.
    if (x > (int32_t)COMP_ZONE << 19) x += (int32_t)DEAD_TICKS << 19;
    else if (x < -((int32_t)COMP_ZONE << 19)) x -= (int32_t)DEAD_TICKS << 19;
    else x += (x >> 4) * DEAD_TICKS;
    // Carry the rounding error into the next half.
    int32_t y = x + err;
    int16_t d = (int16_t)((y + (1L << 18)) >> 19);
    err = y - (int32_t)((uint32_t)(int32_t)d << 19);
    if (d > MAX_D) d = MAX_D;
    if (d < -MAX_D) d = -MAX_D;
    return d;
}
