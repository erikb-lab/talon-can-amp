// CAN loader for the Talon SRX. Lives in 0x0-0x2FFF and is never erased over CAN.
// See README.md. Interrupts are never enabled here.
#include <xc.h>

#pragma config ICS = PGD1
#pragma config JTAGEN = OFF
#pragma config ALTI2C1 = OFF
#pragma config ALTI2C2 = OFF
#pragma config FWDTEN = OFF         // software controlled
#pragma config WINDIS = OFF
#pragma config WDTPRE = PR32
#pragma config WDTPOST = PS1024     // 1 s
#pragma config PLLKEN = ON
#pragma config POSCMD = XT
#pragma config OSCIOFNC = OFF
#pragma config IOL1WAY = OFF
#pragma config FCKSM = CSECMD
#pragma config FNOSC = FRC          // always starts, crystal or not
#pragma config IESO = OFF
#pragma config PWMLOCK = OFF
#pragma config GWRP = OFF
#pragma config GCP = OFF

#include "board.h"
#include "core.h"

// CPU traps always come here, even while an app runs: record it as a crash and restart.
#define TRAP(name) void __attribute__((interrupt, no_auto_psv)) name(void) { __asm__ volatile("reset"); }
TRAP(_OscillatorFail) TRAP(_AddressError) TRAP(_HardTrapError) TRAP(_StackError)
TRAP(_MathError) TRAP(_DMACError) TRAP(_SoftTrapError) TRAP(_ReservedTrap7)

uint32_t hw_read(uint32_t addr) {
    ClrWdt();                               // a full check is slow if the clock is
    TBLPAG = addr >> 16;
    uint16_t lo = __builtin_tblrdl((uint16_t)addr);
    return lo | (uint32_t)(__builtin_tblrdh((uint16_t)addr) & 0xFF) << 16;
}

// The only place that touches flash. Refuses anything outside the app area.
static int nvm(uint32_t addr, uint16_t op) {
    if (addr < APP_BASE || addr >= APP_END) return 0;
    NVMADRU = addr >> 16;
    NVMADR = (uint16_t)addr;
    NVMCON = op;
    __builtin_write_NVM();
    while (NVMCONbits.WR) {}
    int ok = !NVMCONbits.WRERR;
    NVMCON = 0;
    ClrWdt();
    return ok;
}

int hw_erase(uint32_t addr) {
    LATB ^= 3;
    return nvm(addr, 0x4003);
}

int hw_write2(uint32_t addr, uint32_t w0, uint32_t w1) {
    TBLPAG = 0xFA;
    __builtin_tblwtl(0, (uint16_t)w0);
    __builtin_tblwth(0, w0 >> 16);
    __builtin_tblwtl(2, (uint16_t)w1);
    __builtin_tblwth(2, w1 >> 16);
    return nvm(addr, 0x4001);
}

void hw_reply(const uint8_t *d) { can_send(ID_REPLY, d); }

// Through a reset, so the app starts with every register at its default.
void hw_run(void) {
    ms(5);
    SHARED.request = REQ_RUN;
    __asm__ volatile("reset");
}

int main(void) {
    uint16_t cause = RCON, request = SHARED.request;
    SHARED.request = 0;
    if (request == REQ_RUN) {
        SHARED.running = RUN_MARK;
        RCON = 0;
        wdt_on();                           // an app that hangs is restarted after 1 s
        __asm__ volatile("goto 0x3008");    // APP_ENTRY
    }

    LATB &= ~0x3C03;                        // gate driver inputs low, LEDs off
    TRISB &= ~0x3C03;
    ANSELB = 0;
    CNPUBbits.CNPUB7 = 1;                   // button to ground
    RCON = 0;
    wdt_on();
    clock_init();
    tick_init();

    // Trap, bad instruction, software reset or watchdog while an app ran.
    if (SHARED.running == RUN_MARK && request != REQ_STAY && (cause & 0xC050)) {
        SHARED.crashes++;
        SHARED.last_rcon = cause;
    } else if (SHARED.running != RUN_MARK || !(cause & 0xC050)) {
        SHARED.crashes = 0;                 // power-up or an ordinary reset
        SHARED.last_rcon = 0;
    }
    SHARED.running = 0;
    crash_count = SHARED.crashes;
    crash_rcon = SHARED.last_rcon;

    app_good = (uint8_t)app_valid();
    can_init(ID_CMD, ID_DATA);
    ms(20);
    why = !PORTBbits.RB7 ? WHY_BUTTON
        : !app_good ? WHY_NO_APP
        : request == REQ_STAY ? WHY_REQUEST
        : crash_count >= MAX_CRASHES ? WHY_CRASH : WHY_WINDOW;
    if (why == WHY_CRASH) SHARED.crashes = 0;

    uint16_t last = TMR1, ticks = 0, idle = 0, silent = 0;
    while (1) {
        uint8_t d[8], n;
        uint16_t id = can_receive(d, &n);
        if (id) silent = 0;
        if (id == ID_DATA) on_data(d, n);
        else if (id == ID_CMD && on_command(d, n)) {
            if (why == WHY_WINDOW) why = WHY_MESSAGE;
            idle = 0;
        }
        if ((uint16_t)(TMR1 - last) < 2344) continue;       // 10 ms
        last += 2344;
        ticks++;
        ClrWdt();
        if (++silent >= 200) {                              // 2 s: start CAN afresh, whatever is wrong
            silent = 0;
            can_init(ID_CMD, ID_DATA);
            last = TMR1;
        }
        if (ticks % 25 == 0) {                              // LEDs alternate: loader is active
            LATB = (LATB & ~3) | (ticks / 25 & 1 ? 1 : 2);
            if (idle < 0xFFFF) idle++;
        }
        if (why == WHY_WINDOW && ticks >= 50) hw_run();
        // Told to stay, then nothing for 30 s: carry on with the app.
        if (why == WHY_MESSAGE && idle >= 120 && app_good && !begun) hw_run();
    }
}
