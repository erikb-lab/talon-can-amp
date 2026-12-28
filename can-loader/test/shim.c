// The Talon's real update code (core.h) on simulated flash, for test_loader.py.
#include <string.h>
#include "../core.h"
static uint32_t flash[0x15800 / 2];
static uint8_t out[64][8];
static int out_n, ran, bad;
static long ops_left = -1;                  // flash operations until the power fails, -1 = never
static long ops_done, fail_every;
static int power(void) {
    ops_done++;
    if (ops_left == 0) return 0;
    if (ops_left > 0) ops_left--;
    return 1;
}
int hw_erase(uint32_t a) {
    if (a < 0x3000 || a >= 0x15000 || a % 0x800) { bad = 1; return 0; }
    if (!power()) {                         // cut in the middle: half the page is erased
        if (ops_left == 0) { for (int i = 0; i < 512; i++) flash[a / 2 + i] = 0xFFFFFF; ops_left = -2; }
        return 0;
    }
    for (int i = 0; i < 1024; i++) flash[a / 2 + i] = 0xFFFFFF;
    return 1;
}
int hw_write2(uint32_t a, uint32_t x, uint32_t y) {
    if (a < 0x3000 || a >= 0x15000 || a % 4) { bad = 2; return 0; }
    if (flash[a / 2] != 0xFFFFFF || flash[a / 2 + 1] != 0xFFFFFF) bad = 3;     // written twice
    if (!power()) return 0;
    if (fail_every && ops_done % fail_every == 0) { flash[a / 2] = x & 0xFFFF0F; return 1; }
    flash[a / 2] = x; flash[a / 2 + 1] = y;
    return 1;
}
uint32_t hw_read(uint32_t a) { return flash[a / 2]; }
void hw_reply(const uint8_t *d) { if (out_n < 64 && ops_left != -2 && ops_left != 0) memcpy(out[out_n++], d, 8); }
void hw_run(void) { ran = 1; }

void t_wipe(void) { for (unsigned i = 0; i < sizeof flash / 4; i++) flash[i] = 0xFFFFFF; bad = 0; }
void t_boot(void) {                         // power-up: RAM gone, flash stays
    memset(page_buf, 0x55, sizeof page_buf); page_count = 7; cur_page = 9; begun = 0;
    out_n = ran = 0; ops_left = -1; ops_done = 0; crash_count = crash_rcon = 0; why = 0;
    app_good = (uint8_t)app_valid();
}
void t_frame(int id, const uint8_t *d, int n) { if (id == ID_DATA) on_data(d, n); else on_command(d, n); }
int t_pop(uint8_t *d) { if (!out_n) return 0; memcpy(d, out[0], 8); memmove(out, out[1], (size_t)--out_n * 8); return 1; }
int t_valid(void) { return app_valid(); }
int t_bad(void) { return bad; }
int t_ran(void) { return ran; }
long t_ops(void) { return ops_done; }
void t_cut(long n) { ops_left = n; }
void t_flaky(long n) { fail_every = n; }
uint32_t t_word(uint32_t a) { return flash[a / 2]; }
void t_set(uint32_t a, uint32_t w) { flash[a / 2] = w; }
