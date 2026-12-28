# Talon SRX rev 1.5 pins

Microcontroller: dsPIC33EP128MC504, 44 pins (DEVID 0x1E44, DEVREV 0x4008). All of this was
measured on one unit with its conformal coating on, mostly by the chip itself: weak
pull-ups and the ADC, one pin or pair at a time, and a speaker across the output.

| Pin | Function | How sure |
|-----|----------|----------|
| RB0, RB1 | Status LEDs, active high | seen |
| RB7 | Button to ground, needs the internal pull-up | logged while pressed |
| RB10, RB11 | Gate driver, one leg (PWM3H, PWM3L) | plays sound |
| RB12, RB13 | Gate driver, other leg (PWM2H, PWM2L) | plays sound |
| RC9 | CAN receive (RP57). Never drive it | communicates |
| RC8 | CAN transmit (RP56) | communicates |
| RB3, RB2 | Programming pads PGD, PGC | in use |
| RA7, RA9, RA10, RB9, RC3 | Held high together, the gate driver wakes up. Which one does it is unknown | works as a group |
| RA1 | Bridge current, about 4.5 ADC counts per A | rough |
| RC0 | Supply voltage, about 29 mV per 10-bit ADC count | from one point (9 V) |
| RC1 | Temperature: 0.5 V + 10 mV per degree C, it seems. 28 C cold, 41 C with a warm case | follows heat, scale guessed |
| RA8, RB4 | Firm external pull-ups, function unknown | measured |
| RB14, RB15 | Held low hard. **Do not drive them high** | measured |

- The crystal is **10 MHz**. `PLLFBD = 46`, `PLLPRE = 0`, `PLLPOST = 0` gives 60 MIPS.
- The CAN transceiver needs no enable pin.
- The gate driver is an Allegro A4957.

## What makes it sound clean

- **20 kHz PWM, not 50.** 50 kHz sounded like TV static. Likely reason: the A4957's gate
  supply is too weak for four large MOSFETs at that rate.
- **Dead time compensation.** 0.5 us of dead time swallows quiet signals. Adding it back by
  signal polarity, ramped around zero, made the biggest difference by ear.
- **Carry the rounding error** into the next PWM period. Plain rounding scratches and chirps
  on slow waves; carrying it leaves a soft, much quieter hiss.
- Set `OSYNC` in the PWM output registers: silicon erratum 44 can skip dead time without it.
