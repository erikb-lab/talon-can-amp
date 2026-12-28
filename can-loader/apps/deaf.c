// Broken on purpose, worst case: keeps the watchdog happy but ignores CAN completely.
// Only the power-up window or the button can get past it. One LED on.
#include "../app.h"
int main(void) {
    LATB = (LATB & ~3) | 1;
    TRISB &= ~3;
    while (1) ClrWdt();
}
