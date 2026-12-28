// Silent hardware test: do PWM duties really update twice per period, and does the dead
// time hold with a different duty in each half? The gate driver is never woken.
// Run through hw_double.py. The chip times its own output pins with input capture.
#include "../../can-loader/app.h"

#define EDGES 400
#define ID_GO 0x5A8u
#define ID_RAW 0x5AAu

static uint16_t duty[256];
static uint16_t edge[2][EDGES];
static volatile uint8_t k;

void __attribute__((interrupt, no_auto_psv)) _PWMSpEventMatchInterrupt(void) {
    IFS3bits.PSEMIF = 0;
    PDC2 = duty[k];
    PDC3 = 3000 - duty[k];
    k++;
}

static void force(unsigned hl) {
    IOCON2bits.OVRDAT = hl; IOCON3bits.OVRDAT = hl;
    IOCON2bits.OVRENH = 1; IOCON2bits.OVRENL = 1;
    IOCON3bits.OVRENH = 1; IOCON3bits.OVRENL = 1;
}

static void pwm_init(void) {
    IOCON2 = 0x0001; IOCON3 = 0x0001;
    force(0);
    IOCON2bits.PENH = 1; IOCON2bits.PENL = 1;
    IOCON3bits.PENH = 1; IOCON3bits.PENL = 1;
    PTCON = 0; PTCON2 = 0;
    PTPER = 3000;                               // interrupt at both ends of the up-down count
    PWMCON2 = 0; PWMCON3 = 0;
    PWMCON2bits.ITB = 1; PWMCON2bits.CAM = 1;
    PWMCON3bits.ITB = 1; PWMCON3bits.CAM = 1;
    PHASE2 = 3000; PHASE3 = 3000;
    PDC2 = 1500; PDC3 = 1500;
    DTR2 = DTR3 = ALTDTR2 = ALTDTR3 = 60;
    FCLCON2 = 3; FCLCON3 = 3;
    SEVTCMP = 0;
    PTCONbits.SEIEN = 1;
    PTCONbits.PTEN = 1;
    IPC14bits.PSEMIP = 5;
}

static void capture(uint8_t rp1, uint8_t rp2) {
    uint16_t n1 = 0, n2 = 0;
    RPINR7bits.IC1R = rp1; RPINR7bits.IC2R = rp2;
    IC1CON1 = 0; IC2CON1 = 0; IC1CON2 = 0; IC2CON2 = 0;
    IC1CON1bits.ICTSEL = 7; IC2CON1bits.ICTSEL = 7;             // 60 MHz
    __builtin_disi(20);
    IC1CON1bits.ICM = 1;                                        // every edge
    IC2CON1bits.ICM = 1;
    uint16_t t0 = TMR1;
    while ((n1 < EDGES || n2 < EDGES) && (uint16_t)(TMR1 - t0) < 12000) {      // 50 ms at most
        while (IC1CON1bits.ICBNE) { uint16_t v = IC1BUF; if (n1 < EDGES) edge[0][n1++] = v; }
        while (IC2CON1bits.ICBNE) { uint16_t v = IC2BUF; if (n2 < EDGES) edge[1][n2++] = v; }
    }
    uint8_t lost = IC1CON1bits.ICOV | IC2CON1bits.ICOV;
    IC1CON1 = 0; IC2CON1 = 0;
    uint8_t head[8] = {0xFF, 0xFF, (uint8_t)n1, (uint8_t)(n1 >> 8), (uint8_t)n2, (uint8_t)(n2 >> 8), lost, 0};
    can_send(ID_RAW, head);
    for (uint16_t i = 0; i < EDGES; i += 1) {
        uint8_t d[8] = {(uint8_t)i, (uint8_t)(i >> 8), (uint8_t)edge[0][i], (uint8_t)(edge[0][i] >> 8),
                        (uint8_t)edge[1][i], (uint8_t)(edge[1][i] >> 8), 0, 0};
        can_send(ID_RAW, d);
        ClrWdt();
    }
}

int main(void) {
    LATB &= ~0x3C03;
    TRISB &= ~0x3C03;
    clock_init();
    tick_init();
    can_init(ID_CMD, ID_GO);
    pwm_init();
    uint16_t beats = 0;
    while (1) {
        uint8_t d[8], n;
        if (loader_poll(d, &n) == ID_GO && n == 5) {            // [rp1, rp2, seed lo, hi, swing]
            uint16_t x = d[2] | (uint16_t)d[3] << 8;
            for (int i = 0; i < 256; i++) {                     // same generator in hw_double.py
                x = x * 25173u + 13849u;
                uint16_t span = d[4] * 11u;                     // up to +-1380 around 1500
                duty[i] = 1500 - span + (uint16_t)(((uint32_t)x * (2u * span + 1)) >> 16);
            }
            IFS3bits.PSEMIF = 0; IEC3bits.PSEMIE = 1;
            IOCON2bits.OVRENH = 0; IOCON2bits.OVRENL = 0;
            IOCON3bits.OVRENH = 0; IOCON3bits.OVRENL = 0;
            ms(5);
            capture(d[0], d[1]);
            force(0);
            IEC3bits.PSEMIE = 0;
        }
        ms(1);
        if (beats < 5000 && ++beats == 5000) app_ok();
    }
}
