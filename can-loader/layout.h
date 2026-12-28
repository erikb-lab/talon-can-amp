// Flash and RAM layout shared by the loader, the apps and (as numbers) canload.py.
// CHANGING THIS NEEDS THE CASE OPEN: the loader can only be replaced over ICSP.
#pragma once
#include <stdint.h>

#define PAGE_STEP    0x800UL        // PC addresses per erase page (1024 instructions)
#define FIRST_PAGE   6u             // app pages; everything outside is never erased
#define LAST_PAGE    41u
#define APP_BASE     (FIRST_PAGE * PAGE_STEP)           // 0x3000
#define APP_END      ((LAST_PAGE + 1) * PAGE_STEP)      // 0x15000
#define APP_ENTRY    (APP_BASE + 8) // jump table slot 0 is GOTO app start
#define APP_MAGIC    0x5AC3A5UL     // header: magic, length in words, CRC low, CRC high

// Last 32 bytes of RAM, outside both programs' linker scripts. Survives resets.
#define SHARED_ADDR  0x4FE0
struct shared {
    uint16_t request;               // REQ_*, cleared when read
    uint16_t running;               // RUN_MARK while an app is running
    uint16_t crashes;               // in a row; the app clears it once it works
    uint16_t last_rcon;             // reset cause of the last crash
};
#define REQ_RUN      0xA55Au
#define REQ_STAY     0x5AA5u
#define RUN_MARK     0x1D3Cu
#define MAX_CRASHES  3u

// Standard 11-bit CAN IDs. CTRE devices only use 29-bit ones.
#define ID_CMD       0x5A0u         // PC to Talon: commands
#define ID_DATA      0x5A1u         // PC to Talon: page data
#define ID_REPLY     0x5A2u         // Talon to PC
