// A well-behaved app: both LEDs blink together, updates work without a power cycle.
#include "../app.h"
int main(void) {
    LATB &= ~0x3C03;
    TRISB &= ~0x3C03;
    clock_init();
    tick_init();
    can_init(ID_CMD, ID_CMD);
    for (uint16_t t = 0;; t++) {
        uint8_t d[8], n;
        for (int i = 0; i < 10; i++) { loader_poll(d, &n); ms(1); }
        if (t % 20 == 0) LATB ^= 3;
        if (t == 300) app_ok();
    }
}
