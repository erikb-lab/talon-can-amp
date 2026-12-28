// Clock and polled CAN driver, used by the loader and by apps.
#pragma once
#include <xc.h>
#include "layout.h"

#define SHARED (*(volatile struct shared *)SHARED_ADDR)

static void wdt_on(void) { RCONbits.SWDTEN = 1; }

static void tick_init(void) { T1CON = 0x8030; PR1 = 0xFFFF; }   // 1:256, 4.27 us at 60 MIPS
static void ms(uint16_t t) {
    while (t--) {
        uint16_t t0 = TMR1;
        while ((uint16_t)(TMR1 - t0) < 235) {}
        ClrWdt();
    }
}

static int clock_switch(uint8_t source, uint16_t pllfbd) {
    PLLFBD = pllfbd;
    CLKDIVbits.PLLPOST = 0;
    CLKDIVbits.PLLPRE = 0;
    __builtin_write_OSCCONH(source);
    __builtin_write_OSCCONL(OSCCON | 1);
    for (uint32_t i = 0; i < 100000UL; i++) {
        ClrWdt();
        if (!OSCCONbits.OSWEN && OSCCONbits.LOCK && OSCCONbits.COSC == source) return 1;
    }
    __builtin_write_OSCCONL(OSCCON & ~1u);
    return 0;
}

// 60 MIPS from the 10 MHz crystal, or from the internal oscillator if that fails
// (within about 0.2 % on this unit, which CAN can live with).
static void clock_init(void) {
    if (!clock_switch(3, 46)) clock_switch(1, 63);
}

// Buffer 0 transmits; 8 to 31 are the receive FIFO.
static volatile uint16_t can_buf[32][8] __attribute__((aligned(512)));

static uint8_t can_next = 8;                // buffer the next frame should be in

static int can_mode(uint8_t mode) {
    C1CTRL1bits.REQOP = mode;
    for (uint32_t i = 0; i < 200000UL; i++) {
        ClrWdt();
        if (C1CTRL1bits.OPMODE == mode) return 1;
    }
    return 0;                               // for example a shorted bus
}

static int can_init(uint16_t id0, uint16_t id1) {
    ANSELC = 0;
    RPINR26bits.C1RXR = 57;                 // RX = RC9
    RPOR6bits.RP56R = 0x0E;                 // TX = RC8
    if (!can_mode(4)) return 0;
    C1CTRL1bits.CANCKS = 0;                 // FCAN = 60 MHz on this chip
    C1CTRL1bits.WIN = 0;
    C1CFG1 = 0;
    C1CFG1bits.BRP = 1;                     // 66.7 ns quanta, 15 per bit = 1 Mbit/s
    C1CFG1bits.SJW = 2;
    C1CFG2 = 0;
    C1CFG2bits.SEG2PHTS = 1;
    C1CFG2bits.PRSEG = 4;                   // 5
    C1CFG2bits.SEG1PH = 4;                  // 5
    C1CFG2bits.SEG2PH = 3;                  // 4, sample point 73 %
    C1FCTRL = 0;
    C1FCTRLbits.DMABS = 6;
    C1FCTRLbits.FSA = 8;
    C1TR01CON = 0;
    C1TR01CONbits.TXEN0 = 1;
    C1TR01CONbits.TX0PRI = 3;

    C1CTRL1bits.WIN = 1;
    C1FEN1 = 0x0003;
    C1FMSKSEL1 = 0;
    C1RXM0SID = 0;
    C1RXM0SIDbits.SID = 0x7FF;
    C1RXM0SIDbits.MIDE = 1;
    C1RXM0EID = 0;
    C1RXF0SID = 0;
    C1RXF0SIDbits.SID = id0;
    C1RXF1SID = 0;
    C1RXF1SIDbits.SID = id1;
    C1BUFPNT1 = 0x00FF;                     // both into the FIFO
    C1CTRL1bits.WIN = 0;

    DMA0CON = 0x2020;                       // RAM to peripheral, peripheral indirect
    DMA0REQ = 70;
    DMA0CNT = 7;
    DMA0PAD = (volatile uint16_t)&C1TXD;
    DMA0STAL = (uint16_t)&can_buf;
    DMA0STAH = 0;
    DMA0CONbits.CHEN = 1;
    DMA1CON = 0x0020;                       // peripheral to RAM
    DMA1REQ = 34;
    DMA1CNT = 7;
    DMA1PAD = (volatile uint16_t)&C1RXD;
    DMA1STAL = (uint16_t)&can_buf;
    DMA1STAH = 0;
    DMA1CONbits.CHEN = 1;
    C1RXFUL1 = C1RXFUL2 = 0;
    C1RXOVF1 = C1RXOVF2 = 0;
    can_next = 8;
    return can_mode(0);
}

// Returns the 11-bit ID and fills d and n, or 0 if nothing is waiting.
static uint16_t can_receive(uint8_t d[8], uint8_t *n) {
    // Not C1FIFO.FNRB: after an overflow it can point at an empty buffer while others are
    // full, and then answers lag by up to a whole lap (test/hw_flood.py). Look for the next
    // full buffer in ring order instead, which catches up by itself.
    uint32_t full = (C1RXFUL1 & 0xFF00) | (uint32_t)C1RXFUL2 << 16;
    if (!full) return 0;
    uint8_t b = can_next;
    while (!(full >> b & 1)) b = b == 31 ? 8 : b + 1;
    can_next = b == 31 ? 8 : b + 1;
    uint16_t bit = 1u << (b & 15);
    volatile uint16_t *m = can_buf[b];
    uint16_t id = (m[0] >> 2) & 0x7FF;
    uint8_t len = m[2] & 15;
    if (len > 8) len = 8;
    for (uint8_t i = 0; i < len; i++) d[i] = (uint8_t)(m[3 + i / 2] >> (i & 1 ? 8 : 0));
    *n = len;
    // Whole-register write, never read-modify-write: erratum 41.
    if (b < 16) C1RXFUL1 = ~bit; else C1RXFUL2 = ~bit;
    return id;
}

// Gives up after about 5 ms, for example when nobody else is on the bus.
static int can_send(uint16_t id, const uint8_t d[8]) {
    can_buf[0][0] = id << 2;
    can_buf[0][1] = 0;
    can_buf[0][2] = 8;
    for (int i = 0; i < 4; i++) can_buf[0][3 + i] = d[2 * i] | (uint16_t)d[2 * i + 1] << 8;
    C1TR01CONbits.TXREQ0 = 1;
    for (int t = 0; t < 5; t++) {
        for (int k = 0; k < 100 && C1TR01CONbits.TXREQ0; k++) {
            uint16_t t0 = TMR1;
            while ((uint16_t)(TMR1 - t0) < 3) {}
        }
        if (!C1TR01CONbits.TXREQ0) return 1;
        ClrWdt();
    }
    C1TR01CONbits.TXREQ0 = 0;               // abort
    return 0;
}
