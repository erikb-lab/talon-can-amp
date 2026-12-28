// Low-level ICSP (SIX/REGOUT) for dsPIC33EP128MC504.
//
// Source: DS70663D, "dsPIC33E/PIC24E Flash Programming Specification for
// Devices with Volatile Configuration Bits". NOT DS70619: that one covers the
// MU8xx/GP806/MC806 parts, and its erase and write commands are Reserved here.
//
// Hardware access goes through the Io template parameter so test/sim_test.cpp
// can run this exact code against a simulated target.
#pragma once
#include <stdint.h>
#include <initializer_list>

namespace icsp {

constexpr uint16_t DEVID_33EP128MC504 = 0x1E44;  // Table 7-1
constexpr uint32_t ADDR_DEVID = 0xFF0000;
constexpr uint32_t ADDR_DEVREV = 0xFF0002;
constexpr uint32_t ADDR_APPID = 0x800FF0;  // reads 0xDE if a programming executive is present
constexpr uint32_t USER_END = 0x015800;    // Table 2-2, one past the last config byte
constexpr uint32_t CONFIG_START = 0x0157EC;
constexpr uint32_t ADDR_FGS = 0x0157FA;    // bit1 GCP, bit0 GWRP; 0 = protected
constexpr uint32_t EXEC_START = 0x800000;
constexpr uint32_t EXEC_END = 0x801000;

constexpr uint32_t ENTRY_KEY = 0x4D434851;  // MSb first, unlike everything else

// Table 9-1, with margin.
constexpr uint32_t P18_US = 2000;      // min 1 ms
constexpr uint32_t P19_US = 1;         // min 25 ns
constexpr uint32_t P21_US = 100;       // max 500 us
constexpr uint32_t P7_US = 60000;      // min 50 ms
constexpr uint32_t P11_US = 30000;     // bulk erase, max 21 ms

constexpr uint16_t NVMCON_WR = 0x8000;
constexpr uint16_t NVMCON_WRERR = 0x2000;

// test/check_opcodes.sh assembles every "asm:" comment with XC16 and compares.
constexpr uint32_t OP_NOP            = 0x000000;  // asm: nop
constexpr uint32_t OP_GOTO_200       = 0x040200;  // asm: goto 0x200
constexpr uint32_t OP_CLR_W6         = 0xEB0300;  // asm: clr w6
constexpr uint32_t OP_CLR_W7         = 0xEB0380;  // asm: clr w7
constexpr uint32_t OP_MOV_LIT        = 0x200000;  // asm: mov #0x0, w0
constexpr uint32_t OP_W0_TBLPAG      = 0x8802A0;  // asm: mov w0, TBLPAG
constexpr uint32_t OP_VISI_PTR_W1    = 0x20F881;  // asm: mov #VISI, w1
constexpr uint32_t OP_W0_VISI        = 0x887C40;  // asm: mov w0, VISI
constexpr uint32_t OP_TBLRDL_W0_W1   = 0xBA0890;  // asm: tblrdl [w0], [w1]
constexpr uint32_t OP_RDL_W6_W7PP    = 0xBA1B96;  // asm: tblrdl [w6], [w7++]
constexpr uint32_t OP_RDHB_W6PP_W7PP = 0xBADBB6;  // asm: tblrdh.b [w6++], [w7++]
constexpr uint32_t OP_RDHB_PPW6_W7PP = 0xBADBD6;  // asm: tblrdh.b [++w6], [w7++]
constexpr uint32_t OP_RDL_W6PP_W7PP  = 0xBA1BB6;  // asm: tblrdl [w6++], [w7++]
constexpr uint32_t OP_RDL_W6PP_W7    = 0xBA0BB6;  // asm: tblrdl [w6++], [w7]
constexpr uint32_t OP_WTL_W6PP_W7    = 0xBB0BB6;  // asm: tblwtl [w6++], [w7]
constexpr uint32_t OP_WTHB_W6PP_W7PP = 0xBBDBB6;  // asm: tblwth.b [w6++], [w7++]
constexpr uint32_t OP_WTHB_W6PP_PPW7 = 0xBBEBB6;  // asm: tblwth.b [w6++], [++w7]
constexpr uint32_t OP_WTL_W6PP_W7PP  = 0xBB1BB6;  // asm: tblwtl [w6++], [w7++]
constexpr uint32_t OP_W3_NVMADR      = 0x883953;  // asm: mov w3, NVMADR
constexpr uint32_t OP_W4_NVMADRU     = 0x883964;  // asm: mov w4, NVMADRU
constexpr uint32_t OP_ERASE_W10      = 0x2400DA;  // asm: mov #0x400D, w10
constexpr uint32_t OP_PROG2_W10      = 0x24001A;  // asm: mov #0x4001, w10
constexpr uint32_t OP_W10_NVMCON     = 0x88394A;  // asm: mov w10, NVMCON
constexpr uint32_t OP_KEY55_W1       = 0x200551;  // asm: mov #0x55, w1
constexpr uint32_t OP_KEYAA_W1       = 0x200AA1;  // asm: mov #0xAA, w1
constexpr uint32_t OP_W1_NVMKEY      = 0x883971;  // asm: mov w1, NVMKEY
constexpr uint32_t OP_BSET_WR        = 0xA8E729;  // asm: bset NVMCON, #15
constexpr uint32_t OP_NVMCON_W0      = 0x803940;  // asm: mov NVMCON, w0

constexpr uint32_t movLit(uint16_t lit, unsigned wreg) {
  return OP_MOV_LIT | (uint32_t(lit) << 4) | wreg;
}

template <class Io>
class Icsp {
 public:
  explicit Icsp(Io& io) : io_(io) {}

  // Section 3.2, Figure 3-2.
  void enter() {
    io_.pgd(0);
    io_.pgc(0);
    io_.pgdOutput();
    io_.pgcOutput();
    io_.mclr(0);
    io_.delayUs(P18_US);
    io_.mclrPulse(P21_US);
    io_.delayUs(P18_US);
    for (int i = 31; i >= 0; i--) clockOut((ENTRY_KEY >> i) & 1);
    io_.pgd(0);
    io_.delayUs(P19_US);
    io_.mclr(1);
    io_.delayUs(P7_US);
    // Figure 3-4: the first SIX is forced and takes 9 clocks. Send the 5 extra
    // here; six() supplies the usual 4.
    for (int i = 0; i < 5; i++) clockOut(0);
    resetPc();
  }

  // Leaves every line high-Z, so the board pull-up lets the target run.
  void exit() {
    io_.pgd(0);
    io_.pgc(0);
    io_.delayUs(1);
    io_.mclr(0);
    io_.pgdInput();
    io_.pgcInput();
    io_.delayUs(P18_US);
    io_.mclrRelease();
  }

  // Echoes a pattern through VISI. Proves both directions of the link without
  // touching flash, so it also works on a code-protected part.
  bool linkOk() {
    for (uint16_t pattern : {0xA5C3, 0x5A3C}) {
      six(movLit(pattern, 0));
      if (visiFromW0() != pattern) return false;
    }
    resetPc();
    return true;
  }

  // Low 16 bits of any program address (Table 4-1).
  uint16_t readLow(uint32_t addr) {
    resetPc();
    setTblpag(addr >> 16);
    six(movLit(addr & 0xFFFF, 0));
    six(OP_VISI_PTR_W1);
    nop(1);
    six(OP_TBLRDL_W0_W1);
    nop(5);
    uint16_t v = regout();
    nop(1);
    return v;
  }

  // Four 24-bit words from addr, which must be a multiple of 8 (Table 3-8).
  void read4(uint32_t addr, uint32_t out[4]) {
    resetPc();
    setTblpag(addr >> 16);
    six(movLit(addr & 0xFFFF, 6));
    six(OP_CLR_W7);
    nop(1);
    for (uint32_t op : {OP_RDL_W6_W7PP, OP_RDHB_W6PP_W7PP, OP_RDHB_PPW6_W7PP, OP_RDL_W6PP_W7PP,
                        OP_RDL_W6_W7PP, OP_RDHB_W6PP_W7PP, OP_RDHB_PPW6_W7PP, OP_RDL_W6PP_W7}) {
      six(op);
      nop(5);
    }
    uint16_t w[6];
    for (unsigned i = 0; i < 6; i++) {
      six(OP_W0_VISI | i);
      nop(1);
      w[i] = regout();
      nop(1);
    }
    out[0] = w[0] | uint32_t(w[1] & 0x00FF) << 16;
    out[1] = w[2] | uint32_t(w[1] & 0xFF00) << 8;
    out[2] = w[3] | uint32_t(w[4] & 0x00FF) << 16;
    out[3] = w[5] | uint32_t(w[4] & 0xFF00) << 8;
  }

  // Table 3-4 with NVMCON=0x400D: all user flash and config, but not executive
  // memory or User IDs. IRREVERSIBLE. Re-enters ICSP so the erased (unprotected)
  // config bits take effect.
  bool bulkErase() {
    resetPc();
    six(OP_ERASE_W10);
    six(OP_W10_NVMCON);
    nop(2);
    startNvm();
    io_.delayUs(P11_US);
    bool ok = waitNvm(500);
    exit();
    enter();
    return ok;
  }

  // Two 24-bit words at addr, which must be a multiple of 4 (Table 3-5).
  // The location must already be erased.
  bool writePair(uint32_t addr, uint32_t w0, uint32_t w1) {
    resetPc();
    setTblpag(0xFA);
    six(movLit(w0 & 0xFFFF, 0));
    six(movLit(((w1 >> 8) & 0xFF00) | ((w0 >> 16) & 0xFF), 1));
    six(movLit(w1 & 0xFFFF, 2));
    six(OP_CLR_W6);
    nop(1);
    six(OP_CLR_W7);
    nop(1);
    for (uint32_t op : {OP_WTL_W6PP_W7, OP_WTHB_W6PP_W7PP, OP_WTHB_W6PP_PPW7, OP_WTL_W6PP_W7PP}) {
      six(op);
      nop(2);
    }
    six(movLit(addr & 0xFFFF, 3));
    six(movLit(addr >> 16, 4));
    six(OP_W3_NVMADR);
    six(OP_W4_NVMADRU);
    six(OP_PROG2_W10);
    nop(1);
    six(OP_W10_NVMCON);
    nop(2);
    startNvm();
    nop(2);
    return waitNvm(20);
  }

  void six(uint32_t insn) {
    for (int i = 0; i < 4; i++) clockOut(0);
    for (int i = 0; i < 24; i++) clockOut((insn >> i) & 1);
  }

  uint16_t regout() {
    clockOut(1);
    for (int i = 0; i < 3; i++) clockOut(0);
    io_.pgdInput();
    uint16_t v = 0;
    for (int i = -8; i < 16; i++) {
      io_.half();
      io_.pgc(1);
      io_.half();
      if (i >= 0) v |= uint16_t(io_.pgdRead()) << i;
      io_.pgc(0);
    }
    io_.half();
    io_.pgd(0);
    io_.pgdOutput();
    return v;
  }

 private:
  // DS70663D says PGD is latched on the rising edge, but P2/P3 specify setup and
  // hold around the falling edge. Holding PGD through both satisfies either.
  void clockOut(bool bit) {
    io_.pgd(bit);
    io_.half();
    io_.pgc(1);
    io_.half();
    io_.pgc(0);
    io_.hold();
  }

  void nop(int n) {
    while (n--) six(OP_NOP);
  }

  // SIX advances the PC each time, so it must be sent back regularly.
  void resetPc() {
    nop(3);
    six(OP_GOTO_200);
    nop(3);
  }

  void setTblpag(uint8_t page) {
    six(movLit(page, 0));
    six(OP_W0_TBLPAG);
  }

  uint16_t visiFromW0() {
    six(OP_W0_VISI);
    nop(1);
    uint16_t v = regout();
    nop(1);
    return v;
  }

  void startNvm() {
    six(OP_KEY55_W1);
    six(OP_W1_NVMKEY);
    six(OP_KEYAA_W1);
    six(OP_W1_NVMKEY);
    six(OP_BSET_WR);
    nop(3);
  }

  // True once WR clears with no WRERR.
  bool waitNvm(int polls) {
    while (polls--) {
      nop(1);
      six(OP_NVMCON_W0);
      nop(1);
      uint16_t con = visiFromW0();
      resetPc();
      if (!(con & NVMCON_WR)) return !(con & NVMCON_WRERR);
      io_.delayUs(1000);
    }
    return false;
  }

  Io& io_;
};

}  // namespace icsp
