// CAN amplifier: plays 40 kHz mono sound from the bus. Loaded with ../can-loader.
// PC side: canplay.py. Pins and the reasons for the PWM settings: ../PINS.md.
#include "../can-loader/app.h"
#include "dsp.h"

#define ID_CTRL   0x5A8u            // PC: [1 start, peak mV lo, hi], [2 volume, peak mV lo, hi],
                                    // [3 stop], [4 check speaker] or [5 current limit, 0.1 A lo, hi]
#define ID_STAT   0x5A9u            // Talon, every 20 ms
#define ID_AUDIO  0x5B1u            // PC: one frame of codec.h, 7 samples
#define PROTOCOL  0x40              // sent with the state, so that canplay.py notices a mismatch

#define SUPPLY_NUM  29              // RC0 counts x 29 = mV: divider of 9, 3.3 V, 10 bits
// RA1 rises about 3.6 counts per A of supply current, +-15 % (PLAN_ohms.md). At the limit the
// amp turns itself down, see current_limit; if that does not help it switches off, see over_limit.
#define COUNTS(deci_amps) ((uint16_t)((deci_amps) * 9u / 25u))
#define MIN_LIMIT   10              // 0.1 A
#define MAX_LIMIT   300
#define START_LIMIT 80
#define DRY_LIMIT   12000u          // 0.3 s without data: outputs off

enum { OFF = 0, ON = 1, TRIPPED = 2, BAD_SUPPLY = 3, CHECKING = 4, HOT = 5, LOW_BATTERY = 6 };
static uint8_t state = OFF;
static uint16_t limit = COUNTS(START_LIMIT);
static uint8_t temp_50;                         // RC1 in 10 mV: degrees C + 50 if it is what it seems
static uint16_t peak_mv, supply_mv, amps_base, amps_now;

static uint8_t checking;
static volatile int16_t check_target;
static int32_t smooth1, smooth2;

// Speaker check: one leg stays low, the other makes one long pulse per period.
static void check_step(void) {
    smooth1 += (((int32_t)check_target << 16) - smooth1) >> 11;     // 51 ms each: silent
    smooth2 += (smooth1 - smooth2) >> 11;
    int16_t d = (int16_t)(smooth2 >> 16);
    uint16_t off2 = d <= DEAD_TICKS, off3 = d >= -DEAD_TICKS;
    PDC2 = PDC3 = (d < 0 ? -d : d) + DEAD_TICKS / 2;
    IOCON2bits.OVRENH = off2; IOCON2bits.OVRENL = off2;             // override: low side on
    IOCON3bits.OVRENH = off3; IOCON3bits.OVRENL = off3;
}

void __attribute__((interrupt, no_auto_psv)) _PWMSpEventMatchInterrupt(void) {
    IFS3bits.PSEMIF = 0;
    if (checking) { check_step(); return; }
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
    TRGCON2 = 0x1000;                           // for the speaker check: only while counting up
    TRIG2 = HALF / 2;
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
    ANSELCbits.ANSC1 = 1;                       // RC1 / AN7: temperature
    AD1CON1 = 0x00E4;                           // auto sample, auto convert
    AD1CON2 = 0;
    AD1CON3 = 0x9F00;
    AD1CON4 = 0;
    AD1CHS0 = 1;
    AD1CON1bits.ADON = 1;
}

static const uint8_t adc_order[4] = {1, 6, 1, 7};       // the current every other time: it guards
static uint8_t adc_at, adc_skip = 1;

// Never waits. Goes round the inputs, each averaged over about 64 readings.
static void adc_poll(void) {
    static uint16_t amps_x64, volts_x64, temp_x64;
    if (!AD1CON1bits.DONE) return;
    uint16_t v = ADC1BUF0;
    AD1CON1bits.DONE = 0;
    if (adc_skip) { adc_skip = 0; return; }             // first reading after switching inputs
    uint8_t in = adc_order[adc_at];
    if (in == 1) amps_x64 += v - (amps_x64 >> 6);
    else if (in == 6) volts_x64 += v - (volts_x64 >> 6);
    else temp_x64 += v - (temp_x64 >> 6);
    temp_50 = (uint8_t)(((uint32_t)temp_x64 * 330) >> 16);     // full scale 3.3 V = 330
    supply_mv = (volts_x64 >> 6) * SUPPLY_NUM;
    amps_now = amps_x64 >> 6;
    adc_at = (adc_at + 1) & 3;
    AD1CHS0 = adc_order[adc_at];
    adc_skip = 1;
}

static void amp_off(uint8_t why) {
    if (state == ON) {
        gain_target = 0;
        if (why != TRIPPED) ms(160);            // fade; a trip switches off at once
        IEC3bits.PSEMIE = 0;
        force(why != TRIPPED ? 1 : 0);
        ms(5);
    }
    force(0);
    driver(0);
    LATB &= ~3;
    state = why;
}

static void amp_on(void) {
    if (supply_mv > 28500) { amp_off(BAD_SUPPLY); return; }
    if (battery_empty || supply_mv <= LOW_MV) { amp_off(LOW_BATTERY); return; }
    if (temp_50 >= HOT_AGAIN) { amp_off(HOT); return; }
    dsp_reset();
    PDC2 = HALF / 2; PDC3 = HALF / 2;
    driver(1);
    ms(100);
    force(1);                                   // charge the bootstraps
    ms(5);
    IOCON2bits.OVRENH = 0; IOCON2bits.OVRENL = 0;
    IOCON3bits.OVRENH = 0; IOCON3bits.OVRENL = 0;
    for (uint16_t i = 0; i < 6000; i++) { adc_poll(); ClrWdt(); Nop(); Nop(); }
    for (int i = 0; i < 20; i++) { ms(1); for (int k = 0; k < 100; k++) adc_poll(); }
    amps_base = amps_now;
    IFS3bits.PSEMIF = 0;
    IEC3bits.PSEMIE = 1;
    LATB = (LATB & ~3) | 2;
    state = ON;
}

static uint8_t check_fail;                      // 1 = stop asked, 2 = too much current, 3 = no readings
static uint8_t leave;                           // the loader was called meanwhile

static uint32_t check_sum(uint16_t n) {         // n readings, 20,000 per second
    uint32_t sum = 0;
    for (uint16_t i = 0; i < n + 4 && !check_fail; i++) {
        uint16_t t0 = TMR1;
        while (!IFS0bits.AD1IF) if ((uint16_t)(TMR1 - t0) > 2344) { check_fail = 3; return 0; }
        IFS0bits.AD1IF = 0;
        uint16_t v = ADC1BUF0;
        if (i >= 4) sum += v;
    }
    ClrWdt();
    return sum;
}

static void check_wait(uint16_t base) {         // 0.6 s for the output to settle
    for (int i = 0; i < 60 && !check_fail; i++) {
        uint8_t d[8], n;
        uint16_t id = can_receive(d, &n);
        if (id == ID_CMD && n && d[0] == 1) leave = check_fail = 1;
        if (id == ID_CTRL && n && d[0] == 3) check_fail = 1;
        ms(9);
        if (check_sum(16) / 16 > base + 400u) check_fail = 2;       // about 20 A
    }
}

static void check_send(uint8_t index, uint16_t v) {
    uint8_t d[8] = {CHECKING | PROTOCOL, index, (uint8_t)v, (uint8_t)(v >> 8),
                    (uint8_t)supply_mv, (uint8_t)(supply_mv >> 8), 0, temp_50};
    can_send(ID_STAT, d);
}

// Puts a sixth of the supply on the speaker, first one way, then the other, and reads the
// current late in each pulse, when the switching noise is gone. canplay.py does the maths.
// About 3 s. Index 0: at rest, 1-5 and 6-10: five moments each way, x 16. 250 up: failed.
static void check_speaker(void) {
    static const uint16_t before[5] = {80, 120, 180, 240, 300};     // x 8.3 ns
    // Always a sixth of the supply, so the pulses are equally long and all readings simply grow
    // with the voltage: 2 V on the speaker at 12 V, 4 V at 24 V.
    if (supply_mv < 9000 || supply_mv > 26000) { check_send(250, 0); return; }
    check_fail = 0;
    check_target = 0; smooth1 = smooth2 = 0;
    AD1CON1bits.ADON = 0;
    AD1CON1 = 0x0434;                           // 12 bits, started by PWM2's trigger
    AD1CON3 = 7;
    AD1CHS0 = 1;
    AD1CON1bits.ADON = 1;
    driver(1);
    ms(100);
    force(1);
    ms(5);
    checking = 1;
    LATB |= 3;
    IFS3bits.PSEMIF = 0;
    IEC3bits.PSEMIE = 1;
    ms(50);
    IFS0bits.AD1IF = 0;
    uint32_t rest = check_sum(1024);
    check_send(0, (uint16_t)(rest / 64));
    for (int way = 0; way < 2 && !check_fail; way++) {
        TRIG2 = HALF / 2;
        check_target = way ? -HALF / 6 : HALF / 6;
        check_wait((uint16_t)(rest / 1024));
        if (way) check_wait((uint16_t)(rest / 1024));
        for (int i = 0; i < 5 && !check_fail; i++) {
            TRIG2 = HALF / 6 + DEAD_TICKS / 2 - before[i];
            uint32_t v = check_sum(1024);
            if (!check_fail) check_send((uint8_t)(1 + 5 * way + i), (uint16_t)(v / 64));
        }
    }
    TRIG2 = HALF / 2;
    check_target = 0;
    if (check_fail < 2) ms(600);
    IEC3bits.PSEMIE = 0;
    checking = 0;
    force(check_fail < 2 ? 1 : 0);
    ms(5);
    force(0);
    driver(0);
    PDC2 = HALF / 2; PDC3 = HALF / 2;
    LATB &= ~3;
    adc_at = 0; adc_skip = 1;
    adc_init();
    check_send(check_fail ? 250 + check_fail : 11, 0);
    if (leave) enter_loader();
}

static void report(void) {
    uint16_t f = fill();
    int16_t rise = state == ON ? (int16_t)(amps_now - amps_base) : 0;
    if (rise > 127) rise = 127;
    if (rise < -128) rise = -128;
    uint8_t d[8] = {state | PROTOCOL, (uint8_t)underruns, (uint8_t)f, (uint8_t)(f >> 8),
                    (uint8_t)supply_mv, (uint8_t)(supply_mv >> 8), (uint8_t)rise, temp_50};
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

    uint16_t last = TMR1, beats = 0, tick = TMR1;
    while (1) {
        uint8_t d[8], n;
        uint16_t id = can_receive(d, &n);
        if (id == ID_AUDIO && n == 8) {
            push(d);
        } else if (id == ID_CTRL && n) {
            uint16_t v = n == 3 ? d[1] | (uint16_t)d[2] << 8 : 0;
            if (n == 3 && (d[0] == 1 || d[0] == 2)) peak_mv = v;
            if (n == 3 && d[0] == 5) limit = COUNTS(v < MIN_LIMIT ? MIN_LIMIT : v > MAX_LIMIT ? MAX_LIMIT : v);
            if (d[0] == 1 && n == 3 && state != ON) { amp_on(); last = TMR1; }
            if (d[0] == 3) amp_off(OFF);
            if (d[0] == 4 && state != ON) { state = OFF; check_speaker(); last = TMR1; }
        } else if (id == ID_CMD && n && d[0] == 1) {
            amp_off(OFF);
            enter_loader();
        }
        adc_poll();
        if ((uint16_t)(TMR1 - tick) >= 234) {               // 1 ms
            tick = TMR1;
            if (state == ON) {
                int16_t rise = (int16_t)(amps_now - amps_base);
                current_limit(rise, limit);
                if (over_limit(rise, limit)) amp_off(TRIPPED);
            }
        }
        if (state == ON) {
            gain_target = ducked(heat_limit(gain_for(peak_mv, supply_mv), temp_50));
            if (temp_50 >= HOT_OFF) amp_off(HOT);
            else if (dry > DRY_LIMIT) amp_off(OFF);
        }
        if ((uint16_t)(TMR1 - last) < 4688) continue;       // 20 ms
        last = TMR1;
        ClrWdt();
        if (battery_low(supply_mv) && state == ON) amp_off(LOW_BATTERY);
        report();
        if (beats < 250 && ++beats == 250) app_ok();        // 5 s
        if (state != ON) LATB = (LATB & ~3) | (beats & 127 ? 0 : 1);
    }
}
