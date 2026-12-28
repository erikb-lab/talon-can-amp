// Broken on purpose: reads an odd address, which is a CPU trap.
#include "../app.h"
static volatile uint16_t odd = 0x1001;
int main(void) { while (1) *(volatile int *)odd = 1; }
