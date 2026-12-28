/*
 * First light over ICSP: proves our code runs and measures the crystal.
 *
 * Repeats: ~100 ms low, 500 cycles on the internal FRC, ~100 ms low, then 1000
 * cycles on the primary oscillator if it starts. Output frequency is Fcy/4000,
 * which is Fosc/8000. "talon_icsp.py PORT clock" measures it.
 *
 * The signal uses only the weak internal pulls, on all three possible PGED pins,
 * because which pair the pads use is not confirmed. No pin is ever driven, and
 * the gate driver pins are left alone.
 */
#include <xc.h>
#include <stdint.h>

#pragma config ICS = PGD1
#pragma config JTAGEN = OFF
#pragma config ALTI2C1 = OFF
#pragma config ALTI2C2 = OFF
#pragma config FWDTEN = OFF
#pragma config WINDIS = OFF
#pragma config PLLKEN = ON
#pragma config POSCMD = XT      /* 3.5-10 MHz crystal; the DMC60 has 8 MHz */
#pragma config OSCIOFNC = OFF
#pragma config IOL1WAY = OFF
#pragma config FCKSM = CSECMD   /* clock switching on, fail-safe monitor off */
#pragma config FNOSC = FRC      /* always boots, crystal or not */
#pragma config IESO = OFF
#pragma config PWMLOCK = OFF
#pragma config GWRP = OFF
#pragma config GCP = OFF        /* stay readable */

#define PGED_PINS   ((1u << 0) | (1u << 3) | (1u << 5))  /* PGED3, PGED1, PGED2 */
#define HALF_TCY    2000u
#define COSC_FRC    0u
#define COSC_PRI    2u

static void level(int high) {
    if (high) { CNPDB &= ~PGED_PINS; CNPUB |= PGED_PINS; }
    else      { CNPUB &= ~PGED_PINS; CNPDB |= PGED_PINS; }
}

static void half_period(void) {
    while (!IFS0bits.T1IF);
    IFS0bits.T1IF = 0;
}

static void gap(void) {
    level(0);
    for (unsigned i = 0; i < 200; i++) half_period();
}

static void burst(unsigned cycles) {
    while (cycles--) {
        half_period(); level(1);
        half_period(); level(0);
    }
}

/* Returns 1 on success. A crystal that never starts leaves the old clock running. */
static int switch_clock(unsigned source) {
    __builtin_write_OSCCONH(source);
    __builtin_write_OSCCONL(OSCCON | 1);
    for (unsigned i = 0; i < 200 && OSCCONbits.OSWEN; i++) half_period();
    if (OSCCONbits.OSWEN) __builtin_write_OSCCONL(OSCCON & ~1u);
    return OSCCONbits.COSC == source;
}

int main(void) {
    PR1 = HALF_TCY - 1;
    T1CON = 0x8000;
    while (1) {
        switch_clock(COSC_FRC);
        gap();
        burst(500);
        gap();
        if (switch_clock(COSC_PRI)) burst(1000);
    }
}
