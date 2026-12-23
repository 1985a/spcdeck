#!/usr/bin/env bash
# Compila la referencia precisa con la que se verifica el DSP de SPC Deck.
#
#   scripts/referencia/preparar.sh RUTA_LIBGME RUTA_BSNES [CARPETA_SALIDA]
#
# RUTA_LIBGME: código de libgme 0.6.6 (la carpeta que contiene gme/).
# RUTA_BSNES:  código de bsnes (la carpeta que contiene bsnes/sfc/dsp/).
# Deja el programa en CARPETA_SALIDA/spcref (por defecto, target/referencia).
#
# Cambios sobre el código original, todos para comparar sin artefactos:
# - Spc_Dsp.h se sustituye por un adaptador al SPC_DSP de bsnes (LGPL 2.1+).
# - El DSP avanza hasta el ciclo exacto de cada escritura de la CPU en RAM,
#   no solo en los accesos a $F3, y no se ejecuta con 0 ciclos.
# - clear_echo pone a cero el búfer de eco (libgme lo rellena con FF) y
#   limpia 4 bytes cuando EDL es 0, como SPC Deck.
set -euo pipefail
gme=${1:?falta la ruta de libgme}; bsnes=${2:?falta la ruta de bsnes}
here=$(cd "$(dirname "$0")" && pwd)
out=${3:-$here/../../target/referencia}
mkdir -p "$out/gme" "$out/acc"
for f in Snes_Spc.cpp Snes_Spc.h Spc_Cpu.cpp Spc_Cpu.h blargg_common.h blargg_config.h blargg_endian.h blargg_source.h; do
    command cp -f "$gme/gme/$f" "$out/gme/" </dev/null
done
for f in SPC_DSP.cpp SPC_DSP.h blargg_common.h blargg_config.h blargg_endian.h blargg_source.h; do
    command cp -f "$bsnes/bsnes/sfc/dsp/$f" "$out/acc/" </dev/null
done
command cp -f "$here/Spc_Dsp.h" "$out/gme/Spc_Dsp.h" </dev/null
python3 - "$out" <<'PY'
import sys
out = sys.argv[1]
def patch(path, pairs):
    s = open(path).read()
    for a, b in pairs:
        if s.count(a) != 1:
            sys.exit(f"{path}: no se encuentra exactamente una vez:\n{a}")
        s = s.replace(a, b)
    open(path, "w").write(s)
patch(f"{out}/acc/SPC_DSP.cpp", [
    ('#include "SPC_DSP.h"', '#include <stdint.h>\nstatic struct { struct { struct { bool cubic = false; } dsp; } hacks; } configuration;\n#include "SPC_DSP.h"'),
])
patch(f"{out}/acc/SPC_DSP.h", [
    ("typedef BOOST::uint8_t uint8_t;", ""),
    ("typedef BOOST::int8_t   int8_t;", ""),
    ("typedef BOOST::int16_t int16_t;", ""),
])
patch(f"{out}/gme/Snes_Spc.cpp", [
    ("int end  = addr + 0x800 * (dsp.read( Spc_Dsp::r_edl ) & 0x0F);",
     "int end  = addr + 0x800 * (dsp.read( Spc_Dsp::r_edl ) & 0x0F); if ( end == addr ) end = addr + 4;"),
    ("memset( &RAM [addr], 0xFF, end - addr );", "memset( &RAM [addr], 0x00, end - addr );"),
])
patch(f"{out}/gme/Spc_Cpu.cpp", [
    ("if ( !SPC_MORE_ACCURACY || count )\\", "if ( count > 0 )\\"),
    ("\tMEM_ACCESS( time, addr )\n\n\t// RAM\n\tRAM [addr] = (uint8_t) data;",
     "\tMEM_ACCESS( time, addr )\n\n\t{ int c = time - m.dsp_time; if ( c > 0 ) { m.dsp_time = time; dsp.run( c ); } }\n\t// RAM\n\tRAM [addr] = (uint8_t) data;"),
])
PY
flags="-O2 -DNDEBUG -DBLARGG_LITTLE_ENDIAN=1"
g++ $flags -DSPC_NO_COPY_STATE_FUNCS=1 -I"$out/acc" -I"$out/gme" -c "$out/acc/SPC_DSP.cpp" -o "$out/acc/SPC_DSP.o"
g++ $flags -I"$out/gme" -o "$out/spcref" "$here/spcref.cpp" "$out/gme/Snes_Spc.cpp" "$out/gme/Spc_Cpu.cpp" "$out/acc/SPC_DSP.o"
echo "Referencia lista: $out/spcref"
