// Experiment: measure the speaker's resistance with the bridge current sensor on RA1.
// Applies slowly changing DC, at most 2.5 V, and samples the current at chosen moments of
// the PWM period. One leg stays low while the other switches: that makes one long drive
// pulse per period, so switching noise can settle before the sample. Run through hw_ohms.py.
#include "../../can-loader/app.h"

#define ID_GO   0x5A8u
#define ID_RAW  0x5AAu
#define HALF    3000
#define DEAD    60
#ifndef TRGSTART
#define TRGSTART 0
#endif
#define PHASES  10
#define SAMPLES 1024
#define MAX_MV  2500
#define TRIP    400                             // 12-bit counts, about 20 A

static volatile int16_t target;                 // duty difference, counts
static int32_t s1, s2;                          // two smoothing stages, counts x 65536

void __attribute__((interrupt, no_auto_psv)) _PWMSpEventMatchInterrupt(void) {
    IFS3bits.PSEMIF = 0;
    s1 += (((int32_t)target << 16) - s1) >> 11; // 51 ms each: far too slow to hear
    s2 += (s1 - s2) >> 11;
    int16_t d = (int16_t)(s2 >> 16);
    int16_t m = d < 0 ? -d : d;
    uint16_t on2 = d > DEAD, on3 = d < -DEAD;
    PDC2 = PDC3 = m + DEAD / 2;                 // the dead time shortens a pulse by half of it per side
    IOCON2bits.OVRENH = !on2; IOCON2bits.OVRENL = !on2;     // override: low side on
    IOCON3bits.OVRENH = !on3; IOCON3bits.OVRENL = !on3;
}

static void force(unsigned hl) {
    IOCON2bits.OVRDAT = hl; IOCON3bits.OVRDAT = hl;
    IOCON2bits.OVRENH = 1; IOCON2bits.OVRENL = 1;
    IOCON3bits.OVRENH = 1; IOCON3bits.OVRENL = 1;
}

static void pwm_init(void) {                    // as in amp.c
    IOCON2 = 0x0001; IOCON3 = 0x0001;
    force(0);
    IOCON2bits.PENH = 1; IOCON2bits.PENL = 1;
    IOCON3bits.PENH = 1; IOCON3bits.PENL = 1;
    PTCON = 0; PTCON2 = 0;
    PTPER = HALF;
    PWMCON2 = 0; PWMCON3 = 0;
    PWMCON2bits.ITB = 1; PWMCON2bits.CAM = 1;
    PWMCON3bits.ITB = 1; PWMCON3bits.CAM = 1;
    PHASE2 = HALF; PHASE3 = HALF;
    PDC2 = HALF / 2; PDC3 = HALF / 2;
    DTR2 = DTR3 = ALTDTR2 = ALTDTR3 = DEAD;
    FCLCON2 = 3; FCLCON3 = 3;
    TRGCON2 = 0x1000 | TRGSTART;                // every second match: only while counting up
    TRIG2 = HALF / 2;
    SEVTCMP = 0;
    PTCONbits.SEIEN = 1;
    PTCONbits.PTEN = 1;
    IPC14bits.PSEMIP = 5;
}

static void driver(int on) {                    // as in amp.c
    if (on) {
        LATA |= 0x0680; LATB |= 0x0200; LATC |= 0x0008;
        TRISA &= ~0x0680; TRISB &= ~0x0200; TRISC &= ~0x0008;
    } else {
        TRISA |= 0x0680; TRISB |= 0x0200; TRISC |= 0x0008;
        LATA &= ~0x0680; LATB &= ~0x0200; LATC &= ~0x0008;
    }
}

static void adc_input(uint8_t ch) {             // 12 bits, started by PWM2's trigger
    AD1CON1bits.ADON = 0;
    AD1CON1 = 0x0434;                           // AD12B, SSRC = 001, SSRCG = 1, ASAM = 1
    AD1CON2 = 0;
    AD1CON3 = 7;                                // 133 ns per step, 1.9 us per conversion
    AD1CON4 = 0;
    AD1CHS0 = ch;
    AD1CON1bits.ADON = 1;
    ms(1);
    (void)ADC1BUF0;
    IFS0bits.AD1IF = 0;
}

// Sample this long (8.3 ns steps) before the pulse ends; the last two are after it and at rest.
static const int16_t before[PHASES] = {40, 80, 120, 180, 240, 300, 360, 420, -45, -1500};
static uint8_t tripped;
static uint32_t average(uint16_t n) {           // sum of n readings
    uint32_t sum = 0;
    for (uint16_t i = 0; i < n + 4; i++) {
        uint16_t t0 = TMR1;
        while (!IFS0bits.AD1IF) if ((uint16_t)(TMR1 - t0) > 2344) { tripped = 2; return 0; }
        IFS0bits.AD1IF = 0;
        uint16_t v = ADC1BUF0;
        if (i >= 4) sum += v;                   // the first few belong to the last setting
    }
    ClrWdt();
    return sum;
}

static void send(uint8_t kind, uint8_t seg, uint8_t idx, uint32_t v, uint8_t extra) {
    uint8_t d[8] = {kind, seg, idx, (uint8_t)v, (uint8_t)(v >> 8), (uint8_t)(v >> 16), (uint8_t)(v >> 24), extra};
    can_send(ID_RAW, d);
}

// hold: seconds to stay at +mv and then at -mv, for a voltmeter; 0 does the current scan.
static void measure(uint16_t mv, uint8_t hold) {
    static const int8_t signs[] = {0, 1, -1, 0};
    if (hold > 15) hold = 15;
    if (mv > MAX_MV) mv = MAX_MV;
    tripped = 0; target = 0; s1 = s2 = 0;
    adc_input(6);
    uint16_t supply = (uint16_t)(average(1024) / 1024 * 29 / 4);
    send(1, 0, 0, supply, 0);
    if (supply < 6000 || supply > 28500) { send(9, 0, 1, supply, 0); return; }
    int16_t counts = (int16_t)((uint32_t)mv * HALF / supply);
    adc_input(1);
    driver(1); ms(100);
    force(1); ms(5);
    IFS3bits.PSEMIF = 0; IEC3bits.PSEMIE = 1;
    ms(50);
    uint32_t base = average(256) / 256;
    for (uint8_t s = 0; s < sizeof signs && !tripped; s++) {
        target = signs[s] * counts;
        for (int i = 0; i < 60 && !tripped; i++) {              // 0.6 s to settle
            ms(8);
            if (average(16) / 16 > base + TRIP) tripped = 1;
        }
        if (hold && signs[s]) {
            send(5, s, hold, 0, (uint8_t)signs[s]);
            for (uint16_t i = 0; i < hold * 100u && !tripped; i++) {
                ms(8);
                if (average(16) / 16 > base + TRIP) tripped = 1;
            }
        }
        for (uint8_t p = 0; p < PHASES && !tripped && !hold; p++) {
            int16_t at = counts + DEAD / 2 - before[p];
            TRIG2 = at < 10 ? 10 : (uint16_t)at;
            send(2, s, p, average(SAMPLES), (uint8_t)signs[s]);
        }
        TRIG2 = HALF / 2;
        if (!tripped) {
            adc_input(6);
            send(3, s, 0, average(SAMPLES), 0);
            adc_input(1);
        }
    }
    if (tripped) { IEC3bits.PSEMIE = 0; force(0); }
    target = 0;
    ms(600);
    IEC3bits.PSEMIE = 0;
    force(tripped ? 0 : 1); ms(5);
    force(0);
    driver(0);
    send(9, 0, tripped ? 1 + tripped : 0, (uint32_t)counts, 0);
}

int main(void) {
    LATB &= ~0x3C03;
    TRISB &= ~0x3C03;
    clock_init();
    tick_init();
    can_init(ID_CMD, ID_GO);
    ANSELAbits.ANSA1 = 1;
    ANSELCbits.ANSC0 = 1;
    pwm_init();
    uint16_t beats = 0;
    while (1) {
        uint8_t d[8], n;
        if (loader_poll(d, &n) == ID_GO && n == 3) measure(d[0] | (uint16_t)d[1] << 8, d[2]);
        ms(1);
        if (beats < 5000 && ++beats == 5000) app_ok();
    }
}
