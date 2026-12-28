// CAN amplifier: plays 40 kHz mono sound from the bus. Loaded with ../can-loader.
// PC side: canplay.py. Pins and the reasons for the PWM settings: ../PINS.md.
#include "../can-loader/app.h"
#include "dsp.h"

#define ID_CTRL   0x5A8u            // PC: [1 start | 2 volume, peak mV lo, hi] or [3 stop]
#define ID_STAT   0x5A9u            // Talon, every 20 ms
#define ID_AUDIO  0x5B1u            // PC: one frame of codec.h, 7 samples
#define PROTOCOL  0x10              // sent with the state, so that canplay.py notices a mismatch

#define SUPPLY_NUM  29              // RC0 counts x 29 = mV: divider of 9, 3.3 V, 10 bits
#define TRIP_COUNTS 30              // RA1 rise that means a short; about 1 A per 4.5 counts
#define DRY_LIMIT   12000u          // 0.3 s without data: outputs off

enum { OFF = 0, ON = 1, TRIPPED = 2, BAD_SUPPLY = 3 };
static uint8_t state = OFF;
static uint16_t peak_mv, supply_mv, amps_base, amps_now;

void __attribute__((interrupt, no_auto_psv)) _PWMSpEventMatchInterrupt(void) {
    IFS3bits.PSEMIF = 0;
    // Runs at both ends of the up-down count. The duty written here takes effect at the
    // next end, so each half of the pulse gets its own sample (test/hw_double.c).
    int16_t d = step(), h = (d + 1) >> 1;
    PDC2 = HALF / 2 + h;
    PDC3 = HALF / 2 - (d - h);
}

// 1 = both low sides on, 0 = everything off. No voltage across the speaker either way.
static void force(unsigned hl) {
    IOCON2bits.OVRDAT = hl;
    IOCON3bits.OVRDAT = hl;
    IOCON2bits.OVRENH = 1; IOCON2bits.OVRENL = 1;
    IOCON3bits.OVRENH = 1; IOCON3bits.OVRENL = 1;
}

static void pwm_init(void) {
    IOCON2 = 0x0001; IOCON3 = 0x0001;           // complementary; OSYNC = 1 avoids erratum 44
    force(0);
    IOCON2bits.PENH = 1; IOCON2bits.PENL = 1;
    IOCON3bits.PENH = 1; IOCON3bits.PENL = 1;
    PTCON = 0; PTCON2 = 0;
    PTPER = HALF;                               // interrupt every half period
    PWMCON2 = 0; PWMCON3 = 0;
    PWMCON2bits.ITB = 1; PWMCON2bits.CAM = 1;
    PWMCON3bits.ITB = 1; PWMCON3bits.CAM = 1;
    PHASE2 = HALF; PHASE3 = HALF;
    PDC2 = HALF / 2; PDC3 = HALF / 2;
    DTR2 = DTR3 = ALTDTR2 = ALTDTR3 = DEAD_TICKS;
    FCLCON2 = 3; FCLCON3 = 3;
    SEVTCMP = 0;
    PTCONbits.SEIEN = 1;
    PTCONbits.PTEN = 1;
    IPC14bits.PSEMIP = 5;
}

// The A4957 has to be woken; one of these pins does it. Never RC9: that is CAN receive.
static void driver(int on) {
    if (on) {
        LATA |= 0x0680; LATB |= 0x0200; LATC |= 0x0008;
        TRISA &= ~0x0680; TRISB &= ~0x0200; TRISC &= ~0x0008;
    } else {
        TRISA |= 0x0680; TRISB |= 0x0200; TRISC |= 0x0008;
        LATA &= ~0x0680; LATB &= ~0x0200; LATC &= ~0x0008;
    }
}

static void adc_init(void) {
    ANSELAbits.ANSA1 = 1;                       // RA1 / AN1: bridge current
    ANSELCbits.ANSC0 = 1;                       // RC0 / AN6: supply
    AD1CON1 = 0x00E4;                           // auto sample, auto convert
    AD1CON2 = 0;
    AD1CON3 = 0x9F00;
    AD1CON4 = 0;
    AD1CHS0 = 1;
    AD1CON1bits.ADON = 1;
}

// Never waits. Alternates between the two inputs, each averaged over about 64 readings.
static void adc_poll(void) {
    static uint8_t ch, skip = 1;
    static uint16_t amps_x64, volts_x64;
    if (!AD1CON1bits.DONE) return;
    uint16_t v = ADC1BUF0;
    AD1CON1bits.DONE = 0;
    if (skip) { skip = 0; return; }             // first reading after switching inputs
    if (ch) volts_x64 += v - (volts_x64 >> 6); else amps_x64 += v - (amps_x64 >> 6);
    supply_mv = (volts_x64 >> 6) * SUPPLY_NUM;
    amps_now = amps_x64 >> 6;
    ch ^= 1;
    AD1CHS0 = ch ? 6 : 1;
    skip = 1;
}

static void amp_off(uint8_t why) {
    if (state == ON) {
        gain_target = 0;
        if (why == OFF) ms(160);                // fade; a trip switches off at once
        IEC3bits.PSEMIE = 0;
        force(why == OFF ? 1 : 0);
        ms(5);
    }
    force(0);
    driver(0);
    LATB &= ~3;
    state = why;
}

static void amp_on(void) {
    if (supply_mv < 6000 || supply_mv > 28500) { amp_off(BAD_SUPPLY); return; }
    dsp_reset();
    PDC2 = HALF / 2; PDC3 = HALF / 2;
    driver(1);
    ms(100);
    force(1);                                   // charge the bootstraps
    ms(5);
    IOCON2bits.OVRENH = 0; IOCON2bits.OVRENL = 0;
    IOCON3bits.OVRENH = 0; IOCON3bits.OVRENL = 0;
    for (uint16_t i = 0; i < 4000; i++) { adc_poll(); ClrWdt(); Nop(); Nop(); }
    for (int i = 0; i < 20; i++) { ms(1); for (int k = 0; k < 100; k++) adc_poll(); }
    amps_base = amps_now;
    IFS3bits.PSEMIF = 0;
    IEC3bits.PSEMIE = 1;
    LATB = (LATB & ~3) | 2;
    state = ON;
}

static void report(void) {
    uint16_t f = fill();
    uint8_t a = amps_now > 255 ? 255 : (uint8_t)amps_now;
    uint8_t d[8] = {state | PROTOCOL, (uint8_t)underruns, (uint8_t)f, (uint8_t)(f >> 8),
                    (uint8_t)supply_mv, (uint8_t)(supply_mv >> 8), a, (uint8_t)amps_base};
    can_send(ID_STAT, d);
}

int main(void) {
    LATB &= ~0x3C03;
    TRISB &= ~0x3C03;
    clock_init();
    tick_init();
    can_init(ID_CMD, ID_AUDIO);
    can_mode(4);                                // a third filter, same mask
    C1CTRL1bits.WIN = 1;
    C1RXF2SID = 0;
    C1RXF2SIDbits.SID = ID_CTRL;
    C1BUFPNT1bits.F2BP = 15;
    C1FEN1 = 0x0007;
    C1CTRL1bits.WIN = 0;
    can_mode(0);
    pwm_init();
    adc_init();

    uint16_t last = TMR1, beats = 0;
    while (1) {
        uint8_t d[8], n;
        uint16_t id = can_receive(d, &n);
        if (id == ID_AUDIO && n == 8) {
            push(d);
        } else if (id == ID_CTRL && n) {
            if (n == 3 && (d[0] == 1 || d[0] == 2)) peak_mv = d[1] | (uint16_t)d[2] << 8;
            if (d[0] == 1 && state != ON) { amp_on(); last = TMR1; }
            if (d[0] == 3) amp_off(OFF);
        } else if (id == ID_CMD && n && d[0] == 1) {
            amp_off(OFF);
            enter_loader();
        }
        adc_poll();
        if (state == ON) {
            gain_target = gain_for(peak_mv, supply_mv);
            if (amps_now > amps_base + TRIP_COUNTS) amp_off(TRIPPED);
            else if (dry > DRY_LIMIT) amp_off(OFF);
        }
        if ((uint16_t)(TMR1 - last) < 4688) continue;       // 20 ms
        last = TMR1;
        ClrWdt();
        report();
        if (beats < 250 && ++beats == 250) app_ok();        // 5 s
        if (state != ON) LATB = (LATB & ~3) | (beats & 127 ? 0 : 1);
    }
}
