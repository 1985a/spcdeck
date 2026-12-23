// Referencia de sonido para scripts/corpus.py --referencia: la CPU de snes_spc
// (libgme) con el SPC_DSP preciso de snes_spc 0.9.0 que usa bsnes.
// Uso: spcref archivo.spc segundos > salida.pcm (estéreo, 16 bits, 32 kHz).
#include "Snes_Spc.h"
#include <cstdio>
#include <cstdlib>
#include <vector>
static unsigned char const ipl[64] = { 0xCD, 0xEF, 0xBD, 0xE8, 0x00, 0xC6, 0x1D, 0xD0, 0xFC, 0x8F, 0xAA, 0xF4, 0x8F, 0xBB, 0xF5, 0x78,     0xCC, 0xF4, 0xD0, 0xFB, 0x2F, 0x19, 0xEB, 0xF4, 0xD0, 0xFC, 0x7E, 0xF4, 0xD0, 0x0B, 0xE4, 0xF5,     0xCB, 0xF4, 0xD7, 0x00, 0xFC, 0xD0, 0xF3, 0xAB, 0x01, 0x10, 0xEF, 0x7E, 0xF4, 0x10, 0xEB, 0xBA,     0xF6, 0xDA, 0x00, 0xBA, 0xF4, 0xC4, 0xF4, 0xDD, 0x5D, 0xD0, 0xDB, 0x1F, 0x00, 0x00, 0xC0, 0xFF };
int main(int argc, char** argv) {
    if (argc < 3) { fprintf(stderr, "uso: spcref archivo.spc segundos\n"); return 2; }
    FILE* f = fopen(argv[1], "rb"); if (!f) { perror(argv[1]); return 1; }
    std::vector<char> d(1 << 20); long n = fread(d.data(), 1, d.size(), f); fclose(f);
    static Snes_Spc spc; spc.init(); spc.init_rom(ipl);
    if (const char* e = spc.load_spc(d.data(), n)) { fprintf(stderr, "%s\n", e); return 1; }
    spc.clear_echo();
    long frames = atol(argv[2]) * 32000L;
    std::vector<short> buf(2 * (frames + 4));
    spc.play(buf.size(), buf.data());
    fwrite(buf.data() + 8, 2, 2 * frames, stdout);  // sin las 4 muestras de silencio inicial del búfer
}
