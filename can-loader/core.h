// Update protocol and app checks. No hardware access here, so test/ can run this same
// file on a PC. The hw_ functions are supplied by boot.c or by the test.
#pragma once
#include "layout.h"

#define LOADER_VERSION 1

enum { CMD_HELLO = 1, CMD_BEGIN, CMD_PAGE, CMD_COMMIT, CMD_FINISH, CMD_RUN };
enum { OK = 0, ERR_ORDER, ERR_RANGE, ERR_COUNT, ERR_CRC, ERR_FLASH, ERR_NO_APP, ERR_UNKNOWN };
enum { WHY_WINDOW = 0, WHY_BUTTON, WHY_NO_APP, WHY_REQUEST, WHY_CRASH, WHY_MESSAGE };

int hw_erase(uint32_t addr);                                // 1 = ok
int hw_write2(uint32_t addr, uint32_t w0, uint32_t w1);     // two 24-bit words, 1 = ok
uint32_t hw_read(uint32_t addr);                            // 24-bit word
void hw_reply(const uint8_t *d);                            // always 8 bytes
void hw_run(void);

static uint8_t page_buf[3072];
static uint16_t page_count;
static uint8_t cur_page, begun, app_good, why;
static uint16_t crash_count, crash_rcon;

static uint32_t crc_step(uint32_t crc, uint8_t b) {
    static const uint32_t t[16] = {
        0x00000000, 0x1DB71064, 0x3B6E20C8, 0x26D930AC, 0x76DC4190, 0x6B6B51F4, 0x4DB26158, 0x5005713C,
        0xEDB88320, 0xF00F9344, 0xD6D6A3E8, 0xCB61B38C, 0x9B64C2B0, 0x86D3D2D4, 0xA00AE278, 0xBDBDF21C};
    crc = (crc >> 4) ^ t[(crc ^ b) & 15];
    return (crc >> 4) ^ t[(crc ^ (b >> 4)) & 15];
}

// CRC-32 (zlib) of the app from just after its header, 3 bytes per instruction word.
static uint32_t app_crc(uint16_t words) {
    uint32_t crc = 0xFFFFFFFFUL, a = APP_BASE + 8;
    for (uint16_t i = 4; i < words; i++, a += 2) {
        uint32_t w = hw_read(a);
        crc = crc_step(crc, (uint8_t)w);
        crc = crc_step(crc, (uint8_t)(w >> 8));
        crc = crc_step(crc, (uint8_t)(w >> 16));
    }
    return ~crc;
}

static int length_ok(uint16_t words) {
    return words > 0x200 && words <= (uint16_t)((APP_END - APP_BASE) / 2);
}

static int app_valid(void) {
    if (hw_read(APP_BASE) != APP_MAGIC) return 0;
    uint32_t len = hw_read(APP_BASE + 2);
    if (len > 0xFFFF || !length_ok((uint16_t)len)) return 0;
    uint32_t lo = hw_read(APP_BASE + 4), hi = hw_read(APP_BASE + 6);
    if ((lo | hi) > 0xFFFF) return 0;
    return app_crc((uint16_t)len) == (lo | hi << 16);
}

static uint32_t buf_word(uint16_t i) {
    const uint8_t *p = page_buf + i * 3;
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16;
}

static int program_page(uint8_t page) {
    uint32_t base = page * PAGE_STEP;
    // The header is only ever written by CMD_FINISH.
    if (page == FIRST_PAGE) for (int i = 0; i < 12; i++) page_buf[i] = 0xFF;
    for (int attempt = 0; attempt < 3; attempt++) {
        int ok = hw_erase(base);
        for (uint16_t i = 0; ok && i < 1024; i += 2) {
            uint32_t a = buf_word(i), b = buf_word(i + 1);
            if ((a & b) != 0xFFFFFF) ok = hw_write2(base + i * 2UL, a, b);
        }
        for (uint16_t i = 0; ok && i < 1024; i++) ok = hw_read(base + i * 2UL) == buf_word(i);
        if (ok) return 1;
    }
    return 0;
}

static uint32_t get32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static void answer(uint8_t cmd, uint8_t status, uint8_t info) {
    uint8_t d[8] = {(uint8_t)(cmd | 0x80), status, info, app_good, why, (uint8_t)crash_count,
                    (uint8_t)crash_rcon, (uint8_t)(crash_rcon >> 8)};
    hw_reply(d);
}

static uint8_t do_commit(uint8_t page, uint32_t crc) {
    if (!begun) return ERR_ORDER;
    if (page < FIRST_PAGE || page > LAST_PAGE) return ERR_RANGE;
    if (page != cur_page || page_count != sizeof page_buf) return ERR_COUNT;
    uint32_t c = 0xFFFFFFFFUL;
    for (uint16_t i = 0; i < sizeof page_buf; i++) c = crc_step(c, page_buf[i]);
    if (~c != crc) return ERR_CRC;
    page_count = 0;                         // a repeat must send the data again
    return program_page(page) ? OK : ERR_FLASH;
}

// Safe to repeat: flash words must not be programmed twice.
static int write_once(uint32_t a, uint32_t w0, uint32_t w1) {
    return (hw_read(a) == w0 && hw_read(a + 2) == w1)
        || ((hw_read(a) & hw_read(a + 2)) == 0xFFFFFF && hw_write2(a, w0, w1));
}

static uint8_t do_finish(uint16_t words, uint32_t crc) {
    if (!begun) {
        // The first reply may have been lost: agree if exactly this app is already in place.
        return app_good && hw_read(APP_BASE + 2) == words
               && (hw_read(APP_BASE + 4) | hw_read(APP_BASE + 6) << 16) == crc ? OK : ERR_ORDER;
    }
    if (!length_ok(words)) return ERR_RANGE;
    if (app_crc(words) != crc) return ERR_CRC;
    // Magic goes in last, so a power cut here still leaves the app marked invalid.
    if (!write_once(APP_BASE + 4, crc & 0xFFFF, crc >> 16)) return ERR_FLASH;
    if (!write_once(APP_BASE, APP_MAGIC, words)) return ERR_FLASH;
    app_good = (uint8_t)app_valid();
    if (!app_good) return ERR_FLASH;
    begun = 0;
    return OK;
}

// Returns 1 for a valid command, meaning somebody wants the loader to stay.
static int on_command(const uint8_t *d, uint8_t n) {
    if (!n) return 0;
    switch (d[0]) {
    case CMD_HELLO:
        answer(CMD_HELLO, OK, LOADER_VERSION);
        return 1;
    case CMD_BEGIN:
        if (n != 5 || d[1] != 'L' || d[2] != 'O' || d[3] != 'A' || d[4] != 'D') return 0;
        app_good = 0;                       // erasing the header invalidates the old app
        begun = (uint8_t)hw_erase(APP_BASE);
        page_count = 0;
        answer(CMD_BEGIN, begun ? OK : ERR_FLASH, 0);
        return 1;
    case CMD_PAGE:                          // no reply: data frames follow at once
        if (n != 2) return 0;
        cur_page = d[1];
        page_count = 0;
        return 1;
    case CMD_COMMIT:
        if (n != 6) return 0;
        answer(CMD_COMMIT, do_commit(d[1], get32(d + 2)), d[1]);
        return 1;
    case CMD_FINISH:
        if (n != 7) return 0;
        answer(CMD_FINISH, do_finish((uint16_t)(d[1] | d[2] << 8), get32(d + 3)), 0);
        return 1;
    case CMD_RUN:
        answer(CMD_RUN, app_good ? OK : ERR_NO_APP, 0);
        if (app_good) hw_run();
        return 1;
    }
    answer(d[0] & 0x7F, ERR_UNKNOWN, 0);
    return 0;
}

static void on_data(const uint8_t *d, uint8_t n) {
    if (page_count > sizeof page_buf - n) {
        page_count = 0xFFFF;                // too much data: the commit will refuse it
        return;
    }
    for (uint8_t i = 0; i < n; i++) page_buf[page_count++] = d[i];
}
