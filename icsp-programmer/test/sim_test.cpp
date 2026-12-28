// Runs icsp.h against a simulated dsPIC33EP128MC504. The simulator is strict:
// it aborts on timing violations, bus contention, table-read hazards, Reserved
// NVM operations and unknown opcodes.
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <vector>
#include "../icsp.h"

#define CHECK(c) do { if (!(c)) { printf("FAIL %s:%d %s\n", __FILE__, __LINE__, #c); exit(1); } } while (0)

struct Sim {
  // Target memory
  std::vector<uint32_t> flash = std::vector<uint32_t>(icsp::USER_END / 2, 0xFFFFFF);
  bool cp = false;  // code protection, latched at reset like the real config
  uint8_t ram[0x1000] = {};
  uint32_t latch[2] = {0xFFFFFF, 0xFFFFFF};
  int key55 = 0, erases = 0, pairs = 0;
  uint64_t busyUntil = 0;

  // Pins
  uint64_t ns = 0, mclrRise = 0, mclrFall = 0, pgdChange = 0, pgcEdge = 0;
  bool mclrV = true, pgcV = false, hostD = false, hostDrives = false, devD = false, devDrives = false;

  // ICSP state
  uint32_t key = 0;
  int keyBits = 0;
  bool active = false, sampled = false;
  enum { CMD, INSN, IDLE8, OUT } st = CMD;
  int need = 0, got = 0, hazard = 0;
  uint32_t sh = 0, pending = 0;
  bool havePending = false, gotoSecond = false;

  uint16_t rd(unsigned a) { return ram[a] | ram[a + 1] << 8; }
  void wr(unsigned a, uint16_t v) {
    if (a == 0x72E) {  // NVMKEY
      key55 = v == 0x55 ? 1 : (v == 0xAA && key55 == 1) ? 2 : 0;
    }
    ram[a] = v; ram[a + 1] = v >> 8;
  }
  uint32_t pm(uint32_t a) {
    if (a == 0xFF0000) return 0x1E44;
    if (a == 0xFF0002) return 0x4003;
    if (a == 0x800FF0) return 0xDE;
    CHECK(a < icsp::USER_END);
    return cp ? 0 : flash[a / 2];
  }

  // Pointer operand with modes: 1 [W], 3 [W++], 5 [++W]
  unsigned ea(unsigned mode, unsigned w, unsigned size) {
    unsigned v = rd(w * 2);
    if (mode == 1) return v;
    CHECK(mode == 3 || mode == 5);
    wr(w * 2, v + size);
    return mode == 3 ? v : v + size;
  }

  void startNvm() {
    CHECK(key55 == 2);
    key55 = 0;
    CHECK(ns >= busyUntil);
    uint16_t con = rd(0x728);
    CHECK(con & 0x4000);
    if ((con & 0xF) == 0xD) {
      std::fill(flash.begin(), flash.end(), 0xFFFFFF);
      erases++;
      busyUntil = ns + 21000000;
    } else if ((con & 0xF) == 0x1) {
      uint32_t a = rd(0x72A) | uint32_t(rd(0x72C)) << 16;
      CHECK(a % 4 == 0 && a < icsp::USER_END && !cp);
      for (int i = 0; i < 2; i++) {
        CHECK(flash[a / 2 + i] == 0xFFFFFF);  // must be erased first
        flash[a / 2 + i] = latch[i];
      }
      pairs++;
      busyUntil = ns + 50000;
    } else CHECK(!"Reserved NVMOP");
  }

  void exec(uint32_t op) {
    if (hazard) { CHECK(op == 0); hazard--; return; }
    if (gotoSecond) { CHECK(op == 0); gotoSecond = false; return; }
    if (op == 0) return;
    unsigned lo = op & 0xF;
    if (op == 0x040200) gotoSecond = true;
    else if (op >> 20 == 0x2) wr(lo * 2, op >> 4);
    else if (op >> 19 == 0x88 >> 3) {  // MOV Wn, f
      unsigned f = (op >> 4 & 0x7FFF) * 2;
      CHECK(f == 0x54 || f == 0x728 || f == 0x72A || f == 0x72C || f == 0x72E || f == 0xF88);
      wr(f, rd(lo * 2));
    } else if (op >> 19 == 0x80 >> 3) {  // MOV f, Wn
      uint16_t v = rd((op >> 4 & 0x7FFF) * 2);
      if (op == icsp::OP_NVMCON_W0 && ns < busyUntil) v |= 0x8000;
      wr(lo * 2, v);
    } else if ((op & 0xFFF87F) == 0xEB0000) wr((op >> 7 & 0xF) * 2, 0);
    else if (op == 0xA8E729) startNvm();
    else if (op >> 16 == 0xBA || op >> 16 == 0xBB) {
      bool write = op >> 16 & 1, high = op >> 15 & 1, byte = op >> 14 & 1;
      unsigned size = byte ? 1 : 2, page = ram[0x54];
      unsigned src = ea(op >> 4 & 7, lo, size), dst = ea(op >> 11 & 7, op >> 7 & 0xF, size);
      if (!write) {
        uint32_t w = pm((page << 16 | src) & ~1u);
        uint16_t v = high ? w >> 16 : w;
        if (byte) ram[dst] = src & 1 ? v >> 8 : v;
        else wr(dst, v);
        hazard = 5;
      } else {
        CHECK(page == 0xFA && dst < 4);
        uint32_t& l = latch[dst / 2];
        if (high) { CHECK(byte && !(dst & 1)); l = (l & 0xFFFF) | uint32_t(ram[src]) << 16; }
        else { CHECK(!byte); l = (l & 0xFF0000) | rd(src); }
        hazard = 2;
      }
    } else { printf("unknown opcode %06X\n", op); exit(1); }
  }

  void bit(bool b) {
    if (st == OUT) return;
    sh |= uint32_t(b) << got++;
    if (got < need) return;
    if (st == CMD) {
      if (havePending) { havePending = false; exec(pending); }
      CHECK(sh == 0 || (sh == 1 && need == 4));
      st = sh ? IDLE8 : INSN;
      need = sh ? 8 : 24;
    } else if (st == INSN) {
      pending = sh; havePending = true;
      st = CMD; need = 4;
    } else { st = OUT; devDrives = true; CHECK(!hostDrives); sh = rd(0xF88); got = 0; return; }
    sh = 0; got = 0;
  }

  // Io interface used by Icsp
  void half() { ns += 500; }
  void hold() { ns += 100; }
  void delayUs(uint32_t us) { ns += us * 1000ull; }
  void pgdOutput() { hostDrives = true; CHECK(!devDrives); }
  void pgdInput() { hostDrives = false; }
  void pgcOutput() {}
  void pgcInput() {}
  void pgd(bool v) {
    if (v != hostD && hostDrives) {
      CHECK(!pgcV && ns - pgcEdge >= 15);  // stable through high phase, P3 hold
      pgdChange = ns;
    }
    hostD = v;
  }
  bool pgdRead() { CHECK(!hostDrives && devDrives && pgcV); return devD; }
  void pgc(bool v) {
    if (v == pgcV) return;
    CHECK(ns - pgcEdge >= 80);  // P1A/P1B
    pgcV = v; pgcEdge = ns;
    if (v) {
      if (st != OUT && !(active && st == IDLE8)) { CHECK(hostDrives && ns - pgdChange >= 15); }
      if (!active) {
        CHECK(!mclrV && ns - mclrFall >= 1000000);  // P18
        key = key << 1 | hostD; keyBits++;
        return;
      }
      CHECK(mclrV && ns - mclrRise >= 50000000);  // P7
      if (st == OUT) devD = sh >> got++ & 1;
      else bit(hostD);
    } else if (active && st == OUT && got == 16) {
      devDrives = false; st = CMD; need = 4; got = 0; sh = 0;
    }
  }
  void mclr(bool v) {
    if (v == mclrV) return;
    mclrV = v;
    if (v) {
      mclrRise = ns;
      if (keyBits == 32 && key == 0x4D434851) {
        active = true; st = CMD; need = 9; got = 0; sh = 0;
        havePending = gotoSecond = false; hazard = 0;
      }
    } else {
      mclrFall = ns; active = devDrives = false; key = keyBits = 0;
      cp = !(flash[icsp::ADDR_FGS / 2] & 2);
    }
  }
  void mclrRelease() { mclr(1); }
  void mclrPulse(uint32_t us) { mclr(1); CHECK(us <= 500); delayUs(us); mclr(0); }
};

int main() {
  static Sim s;
  icsp::Icsp<Sim> d(s);
  srand(1);
  for (auto& w : s.flash) w = (rand() ^ rand() << 12) & 0xFFFFFF;
  s.flash[icsp::ADDR_FGS / 2] = 0xFFFFFF;
  auto original = s.flash;

  d.enter();
  CHECK(s.active);
  CHECK(d.linkOk());
  CHECK(d.readLow(icsp::ADDR_DEVID) == 0x1E44);
  CHECK(d.readLow(icsp::ADDR_DEVREV) == 0x4003);
  CHECK(d.readLow(icsp::ADDR_APPID) == 0xDE);
  auto matches = [&](const std::vector<uint32_t>& want) {
    for (uint32_t a = 0; a < icsp::USER_END; a += 8) {
      uint32_t w[4];
      d.read4(a, w);
      if (memcmp(w, &want[a / 2], sizeof w)) return false;
    }
    return true;
  };
  CHECK(matches(original));
  d.exit();
  CHECK(s.flash == original && s.erases == 0 && s.pairs == 0);
  puts("ok entry, link, IDs, full dump; reads change nothing");

  s.flash[icsp::ADDR_FGS / 2] = 0xFFFFFD;  // GCP on
  d.enter();
  CHECK(d.linkOk() && d.readLow(icsp::ADDR_DEVID) == 0x1E44);
  uint32_t w[4];
  d.read4(0, w);
  CHECK(!(w[0] | w[1] | w[2] | w[3]));
  puts("ok code-protected part: ID reads, flash reads zero");

  CHECK(d.bulkErase());
  CHECK(s.erases == 1 && s.active);
  CHECK(matches(std::vector<uint32_t>(icsp::USER_END / 2, 0xFFFFFF)));
  puts("ok bulk erase clears flash and protection");

  for (uint32_t a = 0; a < icsp::USER_END; a += 4)
    CHECK(d.writePair(a, original[a / 2], original[a / 2 + 1]));
  CHECK(matches(original));
  d.exit();
  puts("ok full write and verify");
}
