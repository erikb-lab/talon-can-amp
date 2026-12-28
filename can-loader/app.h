// Include this in apps loaded by the CAN loader. Rules for an app:
//  - no #pragma config: the loader owns those words
//  - call ClrWdt() at least once a second, or the loader restarts it
//  - call app_ok() once it is clearly working, or three crashes in a row stop it
//  - call loader_poll() often, so updates work without a power cycle
//  - never write RCON as a whole: that would switch the watchdog off
#pragma once
#include "board.h"

static void app_ok(void) { SHARED.crashes = 0; }

static void enter_loader(void) {
    SHARED.request = REQ_STAY;
    __asm__ volatile("reset");
}

// Any loader command sends us back to the loader. Returns other frames to the caller.
static uint16_t loader_poll(uint8_t d[8], uint8_t *n) {
    uint16_t id = can_receive(d, n);
    if (id == ID_CMD && *n && d[0] == 1) enter_loader();
    return id;
}
