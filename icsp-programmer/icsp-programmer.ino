// ESP32-C3 ICSP programmer for the Talon SRX's dsPIC33EP128MC504.
// Line-based serial commands; see README.md. talon_icsp.py is the PC side.
//
// Read-only unless built with -DICSP_ALLOW_WRITE=1, and even then erase and
// write each need their own "arm" first.
#include <esp_cpu.h>
#include <esp_rom_crc.h>
#include <soc/gpio_struct.h>
#include "icsp.h"

#ifndef ICSP_ALLOW_WRITE
#define ICSP_ALLOW_WRITE 0
#endif

constexpr int PIN_MCLR = 5, PIN_PGD = 6, PIN_PGC = 7;
constexpr uint32_t ARM_MS = 30000;

struct EspIo {
  uint32_t halfNs = 500;

  void set(int pin, bool v) {
    if (v) GPIO.out_w1ts.val = 1u << pin;
    else GPIO.out_w1tc.val = 1u << pin;
  }
  void waitNs(uint32_t ns) {
    uint32_t start = esp_cpu_get_cycle_count();
    uint32_t cycles = ns * getCpuFrequencyMhz() / 1000;
    while (esp_cpu_get_cycle_count() - start < cycles) {}
  }
  void half() { waitNs(halfNs); }
  void hold() { waitNs(100); }
  void delayUs(uint32_t us) {
    if (us >= 2000) delay(us / 1000 + 1);
    else delayMicroseconds(us);
  }
  void pgd(bool v) { set(PIN_PGD, v); }
  void pgc(bool v) { set(PIN_PGC, v); }
  bool pgdRead() { return (GPIO.in.val >> PIN_PGD) & 1; }
  void pgdOutput() { GPIO.enable_w1ts.val = 1u << PIN_PGD; }
  void pgdInput() { GPIO.enable_w1tc.val = 1u << PIN_PGD; }
  void pgcOutput() { GPIO.enable_w1ts.val = 1u << PIN_PGC; }
  void pgcInput() { GPIO.enable_w1tc.val = 1u << PIN_PGC; }
  void mclr(bool v) {
    set(PIN_MCLR, v);
    GPIO.enable_w1ts.val = 1u << PIN_MCLR;
  }
  void mclrRelease() { GPIO.enable_w1tc.val = 1u << PIN_MCLR; }
  void mclrPulse(uint32_t us) {  // P21 has a 500 us maximum, so no interrupts
    noInterrupts();
    mclr(1);
    delayMicroseconds(us);
    mclr(0);
    interrupts();
  }
};

EspIo io;
icsp::Icsp<EspIo> dut(io);

enum class Arm { None, Erase, Write };
Arm armed = Arm::None;
uint32_t armedAt = 0;
bool writing = false;

void endWriting() {
  if (writing) dut.exit();
  writing = false;
  armed = Arm::None;
}

// Enters ICSP and checks that the link works and the part is the expected one.
bool connectTarget() {
  dut.enter();
  if (!dut.linkOk()) {
    dut.exit();
    Serial.println("err no link: check wiring, target 3.3V, PGD/PGC swap (try 'wiring')");
    return false;
  }
  uint16_t id = dut.readLow(icsp::ADDR_DEVID);
  if (id != icsp::DEVID_33EP128MC504) {
    dut.exit();
    Serial.printf("err link ok but DEVID=0x%04X, expected 0x%04X (dsPIC33EP128MC504)\n", id,
                  icsp::DEVID_33EP128MC504);
    return false;
  }
  return true;
}

// Passive: never drives the target.
void cmdWiring() {
  pinMode(PIN_MCLR, INPUT_PULLDOWN);  // the board's 10k pull-up beats this
  pinMode(PIN_PGD, INPUT_PULLDOWN);
  pinMode(PIN_PGC, INPUT_PULLDOWN);
  delay(5);
  bool last = digitalRead(PIN_MCLR);
  uint32_t falls = 0, low = 0, n = 0;
  for (uint32_t t0 = millis(); millis() - t0 < 3000; n++) {
    bool v = digitalRead(PIN_MCLR);
    falls += last && !v;
    low += !v;
    last = v;
    delayMicroseconds(50);
  }
  Serial.printf("MCLR low %lu%% of 3 s, %lu falling edges\n", (unsigned long)(low * 100ULL / n),
                (unsigned long)falls);
  Serial.printf("PGD=%d PGC=%d (idle level, target running)\n", digitalRead(PIN_PGD),
                digitalRead(PIN_PGC));
  setupPins();
  if (low == n) Serial.println("err MCLR stuck low: target unpowered, or MCLR not connected");
  else if (falls) Serial.println("err MCLR is pulsing: a reset supervisor may break ICSP sessions");
  else Serial.println("ok MCLR held high by the board pull-up");
}

// Passive: times the bursts clock-test/clock_test.c puts on PGD.
void cmdClock() {
  gpio_pulldown_dis((gpio_num_t)PIN_PGD);  // would fight the target's weak pull-up
  bool last = io.pgdRead(), sawGap = false;
  uint32_t first = 0, prev = micros(), edges = 0, bursts = 0;
  for (uint32_t t0 = millis(); millis() - t0 < 6000;) {
    bool v = io.pgdRead();
    uint32_t now = micros();
    if (v && !last && now - prev > 50) {  // slow weak-pull edges can bounce
      if (!edges++) first = now;
      prev = now;
    }
    last = v;
    if (now - prev > 20000) {  // a gap ends the burst
      if (sawGap && edges > 1) {
        Serial.printf("burst cycles=%lu hz=%.2f\n", (unsigned long)edges,
                      (edges - 1) * 1e6 / (prev - first));
        bursts++;
      }
      sawGap = true;
      edges = 0;
      prev = now;
    }
  }
  setupPins();
  Serial.println(bursts ? "ok" : "err no bursts on PGD: clock_test is not running");
}

// Tells running firmware to start: PGC high for 0.3 s without a reset.
void cmdGo() {
  io.pgc(1);
  io.pgcOutput();
  delay(300);
  io.pgc(0);
  delayMicroseconds(10);
  io.pgcInput();
  Serial.println("ok");
}

void cmdId() {
  if (!connectTarget()) return;
  Serial.printf("DEVID=0x%04X dsPIC33EP128MC504\n", icsp::DEVID_33EP128MC504);
  Serial.printf("DEVREV=0x%04X\n", dut.readLow(icsp::ADDR_DEVREV));
  Serial.printf("APPID=0x%04X\n", dut.readLow(icsp::ADDR_APPID));
  uint32_t w[4], all0 = 0, all1 = 0xFFFFFF;
  for (uint32_t a = 0; a < 0x80; a += 8) {
    dut.read4(a, w);
    for (uint32_t x : w) all0 |= x, all1 &= x;
  }
  Serial.printf("FGS=0x%04X\n", dut.readLow(icsp::ADDR_FGS));
  dut.exit();
  Serial.printf("ok flash start: %s\n", all0 == 0             ? "all zeros, so code-protected"
                                        : all1 == 0xFFFFFF ? "blank"
                                                           : "readable");
}

void cmdDump(uint32_t start, uint32_t end) {
  using namespace icsp;
  bool user = end <= USER_END, exec = start >= EXEC_START && end <= EXEC_END;
  if (start % 8 || end % 8 || start >= end || !(user || exec)) {
    Serial.println("err range: multiples of 8 within 0..15800 or 800000..801000");
    return;
  }
  if (!connectTarget()) return;
  uint32_t crc = 0, w[4];
  for (uint32_t a = start; a < end; a += 8) {
    dut.read4(a, w);
    char line[48];
    int n = snprintf(line, sizeof line, "%06lX: %06lX %06lX %06lX %06lX", (unsigned long)a,
                     (unsigned long)w[0], (unsigned long)w[1], (unsigned long)w[2],
                     (unsigned long)w[3]);
    crc = esp_rom_crc32_le(crc, (const uint8_t*)line, n);
    Serial.println(line);
    if (a % 256 == 0) delay(1);  // let the idle task feed the watchdog
  }
  dut.exit();
  Serial.printf("ok crc32=%08lX\n", (unsigned long)crc);
}

#if ICSP_ALLOW_WRITE
void cmdArm(const String& what) {
  Arm a = what == "erase" ? Arm::Erase : what == "write" ? Arm::Write : Arm::None;
  if (a == Arm::None) {
    Serial.println("err usage: arm erase | arm write");
    return;
  }
  if (!connectTarget()) return;
  dut.exit();
  armed = a;
  armedAt = millis();
  if (a == Arm::Erase)
    Serial.println("WARNING: erase permanently destroys the CTRE bootloader and application.");
  Serial.printf("ok armed for one %s, 30 s\n", what.c_str());
}

bool takeArm(Arm a) {
  bool ok = armed == a && millis() - armedAt < ARM_MS;
  if (!ok) Serial.println("err not armed");
  return ok;
}

void cmdErase() {
  if (!takeArm(Arm::Erase)) return;
  armed = Arm::None;
  if (!connectTarget()) return;
  bool ok = dut.bulkErase();
  uint32_t w[4];
  dut.read4(0, w);
  dut.exit();
  ok = ok && (w[0] & w[1] & w[2] & w[3]) == 0xFFFFFF;
  Serial.println(ok ? "ok erased" : "err erase failed or first words not blank");
}

// w ADDR W0 W1 [W2 W3 ...]: 24-bit words in pairs. "done" ends the session.
void cmdWrite(const char* args) {
  if (!takeArm(Arm::Write)) return;
  if (!writing) {
    if (!connectTarget()) {
      armed = Arm::None;
      return;
    }
    writing = true;
  }
  armedAt = millis();
  char* p;
  uint32_t addr = strtoul(args, &p, 16), w[16];
  int n = 0;
  while (*p) {
    char* q;
    uint32_t v = strtoul(p, &q, 16);
    if (q == p || n == 16 || v > 0xFFFFFF) {
      Serial.println("err bad write line");
      return;
    }
    w[n++] = v;
    p = q;
  }
  if (addr % 4 || !n || n % 2 || addr + n * 2 > icsp::USER_END) {
    Serial.println("err bad address or word count");
    return;
  }
  for (int i = 0; i < n; i++) {
    uint32_t a = addr + i * 2;
    if (a >= icsp::CONFIG_START) w[i] |= 0xFFFF00;  // section 3.7
    if (a == icsp::ADDR_FGS && (w[i] & 3) != 3) {
      Serial.println("err refusing to enable code protection (FGS)");
      return;
    }
  }
  for (int i = 0; i < n; i += 2) {
    if (!dut.writePair(addr + i * 2, w[i], w[i + 1])) {
      endWriting();
      Serial.printf("err write failed at %06lX\n", (unsigned long)(addr + i * 2));
      return;
    }
  }
  Serial.println("ok");
}
#endif

// Everything high-Z, so the target runs normally. Going through open-drain with
// the latch high avoids the low glitch pinMode(OUTPUT) would put on MCLR.
void setupPins() {
  for (int pin : {PIN_MCLR, PIN_PGD, PIN_PGC}) {
    io.set(pin, 1);
    pinMode(pin, OUTPUT_OPEN_DRAIN);
    GPIO.enable_w1tc.val = 1u << pin;
    GPIO.pin[pin].pad_driver = 0;  // push-pull once enabled
    gpio_input_enable((gpio_num_t)pin);
    gpio_set_drive_capability((gpio_num_t)pin, pin == PIN_MCLR ? GPIO_DRIVE_CAP_3 : GPIO_DRIVE_CAP_1);
  }
  gpio_pulldown_en((gpio_num_t)PIN_PGD);  // unconnected PGD reads as zeros
}

void handle(String line) {
  line.trim();
  int sp = line.indexOf(' ');
  String cmd = sp < 0 ? line : line.substring(0, sp);
  String args = sp < 0 ? String() : line.substring(sp + 1);
  args.trim();
#if ICSP_ALLOW_WRITE
  if (cmd == "w") return cmdWrite(args.c_str());
#endif
  // Any other command disarms, but erase must keep the arm it is about to use.
  if (writing || cmd != "erase") endWriting();
  if (cmd == "id") cmdId();
  else if (cmd == "wiring") cmdWiring();
  else if (cmd == "clock") cmdClock();
  else if (cmd == "go") cmdGo();
  else if (cmd == "dump") {
    uint32_t start = 0, end = icsp::USER_END;
    if (args.length() && sscanf(args.c_str(), "%lx %lx", &start, &end) != 2)
      Serial.println("err usage: dump [START END] (hex)");
    else cmdDump(start, end);
  } else if (cmd == "speed") {
    int ns = args.toInt();
    if (ns >= 100 && ns <= 100000) io.halfNs = ns;
    Serial.printf("ok half-period %lu ns\n", (unsigned long)io.halfNs);
  }
#if ICSP_ALLOW_WRITE
  else if (cmd == "arm") cmdArm(args);
  else if (cmd == "erase") cmdErase();
  else if (cmd == "done") Serial.println("ok");
#endif
  else
    Serial.printf("%s commands: wiring id clock go dump speed%s\n", cmd == "help" ? "ok" : "err unknown command,",
                  ICSP_ALLOW_WRITE ? " arm erase w done" : " (read-only build)");
}

void setup() {
  setupPins();
  Serial.setRxBufferSize(1024);
  Serial.begin(115200);
  Serial.setTimeout(1000);
}

void loop() {
  if (writing && millis() - armedAt >= ARM_MS) endWriting();
  if (Serial.available()) handle(Serial.readStringUntil('\n'));
  delay(1);
}
