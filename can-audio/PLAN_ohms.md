# Speaker resistance from the bridge current (RA1)

How the check in `amp.c` was worked out. `hw_ohms.c` is the experiment it came from.

`test/hw_ohms.c` and `.py`: one leg low, the other makes one drive pulse per period, sampled near
its end in 12-bit mode. Data: `test/ohms_4ohm.json` (speaker marked 4 ohm), `test/ohms_open.json`.

- Repeatable to 1-2 %. Open circuit reads about zero, so open and connected are easy to tell apart.
- Current rises during the pulse (coil inductance): use the value at the middle of the pulse.
- Not proportional to voltage (1.5 to 2 V adds about 10 %, not 33 %), cause unknown. The output
  voltage itself is right: a meter read 2 V and -2 V during a 2 V hold. So always test at 2 V.
- At 2 V: ohms = 28.7 / (mean-current reading minus the open-circuit one), from a pair in
  series that a meter put at 7.9 ohm. Raw readings: first 8.38, other 7.02, pair 3.63.
- Check that needs no meter: first 3.4 + other 4.1 = 7.5 for a pair of 7.9, 5 % off (2 % at 1.5 V).
- Meter on the single speakers, poor contact: 3.9 and 3.5. The Talon has them the other way
  round (3.4 and 4.1). Swapped readings would explain it; not confirmed. Trust it to about 10-15 %.
- Prediction made before the last test (8.2 or 9.5 raw) was wrong both ways: it read 7.0.
- 24 V: the check always uses a sixth of the supply, so pulse lengths stay the same and signal and
  noise should both double (4 V on the speaker). Simulated from the 12 V data; if the noise is off
  by 100 % the result moves by up to about 25 %. 4 V on a 4.7 ohm speaker ran without a trip, from
  12 V (`test/ohms_array.json`). Not yet run on a supply above 12 V.
- hw_ohms.hex replaces the amp while measuring; reload amp.hex afterwards.
