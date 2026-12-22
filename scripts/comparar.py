#!/usr/bin/env python3
"""Compara el PCM estéreo nativo con Game_Music_Emu a 32 kHz, sin etiquetas ni Script700."""
import argparse
import ctypes as ct
import ctypes.util
import os
from pathlib import Path
import subprocess
import sys
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
RATE = 32000


def reference(path, seconds):
    lib = ct.util.find_library("gme")
    if not lib:
        raise RuntimeError("Instala libgme para esta prueba")
    gme = ct.CDLL(lib)
    for name in ("gme_open_file", "gme_start_track", "gme_play"):
        getattr(gme, name).restype = ct.c_char_p
    emu = ct.c_void_p()

    def check(error):
        if error:
            raise RuntimeError(error.decode(errors="replace"))

    check(gme.gme_open_file(os.fsencode(path), ct.byref(emu), RATE))
    try:
        gme.gme_ignore_silence(emu, 1)
        if hasattr(gme, "gme_set_autoload_playback_limit"):
            gme.gme_set_autoload_playback_limit(emu, 0)
        check(gme.gme_start_track(emu, 0))
        pcm = (ct.c_int16 * (seconds * RATE * 2))()
        check(gme.gme_play(emu, len(pcm), pcm))
        return np.ctypeslib.as_array(pcm).astype(float).reshape(-1, 2)
    finally:
        gme.gme_delete(emu)


def compare(ours, ref):
    # Use the same number of frames and the same offset for both channels.
    def metrics(lag):
        x = ours[64:-64]
        y = ref[64 + lag:len(ref) - 64 + lag]
        energy = np.sqrt((x*x).mean() * (y*y).mean())
        if energy == 0:
            raise RuntimeError("Audio sin señal. Amplía el intervalo de comparación")
        return (x*y).mean() / energy, -abs(lag), lag, np.sqrt(((x-y)**2).mean())

    corr, _, lag, rms = max(metrics(i) for i in range(-64, 65))
    return corr, lag, rms


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archivos", nargs="+", type=Path)
    parser.add_argument("--segundos", type=int, default=4, choices=range(1, 181), metavar="1..180")
    parser.add_argument("--cada", type=int, choices=range(1, 181), metavar="1..180",
                        help="Compara ventanas de dos segundos al inicio, cada N segundos y al final")
    parser.add_argument("--minimo", type=float, default=None, help="Umbral de correlación para CI")
    args = parser.parse_args()
    failed = False
    for path in args.archivos:
        command = ["cargo", "run", "--quiet", "--release", "--locked", "-p", "spc-core",
                   "--example", "pcm", "--", str(path.resolve()), str(args.segundos)]
        raw = subprocess.check_output(command, cwd=ROOT)
        sound = np.frombuffer(raw, dtype="<i2").astype(float).reshape(-1, 2)
        ref = reference(path, args.segundos)
        duration = min(args.segundos, 2) if args.cada else args.segundos
        last = args.segundos - duration
        starts = sorted(set(range(0, last + 1, args.cada or 1)) | {last})
        for start in starts:
            span = slice(start * RATE, (start + duration) * RATE)
            corr, lag, rms = compare(sound[span], ref[span])
            time = f"   {start} s" if args.cada else ""
            print(f"{path.name}{time}   correlación {corr:.6f}   desfase {lag:+d} muestras   error RMS {rms:.1f}")
            if args.minimo is not None and corr < args.minimo:
                failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
