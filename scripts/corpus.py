#!/usr/bin/env python3
"""Compara con libgme una muestra amplia de una colección de SPC.

Elige hasta N pistas por carpeta (repartidas por orden alfabético), las renderiza
con el ejemplo `pcm` de spc-core y con Game_Music_Emu a 32 kHz y compara ventanas
de dos segundos repartidas por la canción, no solo la introducción.

Escribe un CSV con una fila por ventana y muestra un resumen con las pistas cuya
peor ventana queda por debajo del umbral.

Con --referencia PROGRAMA se compara con otro emulador en lugar de libgme. El
programa recibe la ruta del SPC y los segundos, y escribe en la salida estándar
PCM estéreo de 16 bits a 32 kHz, sin retardo inicial. Así se comprueba que la
salida coincide muestra a muestra con el SPC_DSP preciso de snes_spc.
"""
import argparse
import csv
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
import subprocess
import sys

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from comparar import RATE, ROOT, compare, reference  # noqa: E402

PCM = ROOT / "target" / "release" / "examples" / "pcm"
WINDOW = 2


def choose(root, per_folder):
    folders = {}
    for path in sorted(root.rglob("*")):
        if path.suffix.lower() == ".spc" and path.is_file():
            folders.setdefault(path.parent, []).append(path)
    chosen = []
    for files in folders.values():
        if len(files) <= per_folder:
            chosen += files
        else:
            step = len(files) / per_folder
            chosen += [files[int(i * step)] for i in range(per_folder)]
    return chosen


def level_db(x):
    rms = np.sqrt((x * x).mean())
    return 20 * np.log10(rms / 32768) if rms > 0 else float("-inf")


def render(program, path, seconds):
    raw = subprocess.run([str(program), str(path), str(seconds)], capture_output=True,
                         check=True, timeout=120).stdout
    return np.frombuffer(raw, dtype="<i2").astype(float).reshape(-1, 2)


def check(job):
    path, seconds, starts, other = job
    rows = []
    try:
        ours = render(PCM, path, seconds)
        ref = render(other, path, seconds) if other else reference(path, seconds)
    except Exception as error:  # una pista ilegible no detiene el corpus
        message = getattr(error, "stderr", b"") or str(error)
        if isinstance(message, bytes):
            message = message.decode(errors="replace").strip()
        return [dict(pista=str(path), inicio="", estado="error", detalle=message[:200])]
    for start in starts:
        span = slice(start * RATE, (start + WINDOW) * RATE)
        a, b = ours[span], ref[span]
        la, lb = level_db(a), level_db(b)
        row = dict(pista=str(path), inicio=start, nivel_propio=f"{la:.1f}", nivel_gme=f"{lb:.1f}")
        if len(a) == len(b):
            diff = np.abs(a - b)
            row.update(identicas=f"{(diff.max(axis=1) == 0).mean():.6f}", dif_max=int(diff.max()))
        if la < -80 and lb < -80:
            row.update(estado="silencio")
        elif la < -80 or lb < -80:
            row.update(estado="silencio_parcial", detalle="solo uno de los dos emuladores calla")
        else:
            corr, lag, rms = compare(a, b)
            row.update(correlacion=f"{corr:.6f}", desfase=lag, rms=f"{rms:.1f}",
                       dif_db=f"{la - lb:+.2f}", estado="ok")
        rows.append(row)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("coleccion", type=Path)
    parser.add_argument("--por-carpeta", type=int, default=3)
    parser.add_argument("--segundos", type=int, default=60, choices=range(4, 181), metavar="4..180")
    parser.add_argument("--cada", type=int, default=10)
    parser.add_argument("--umbral", type=float, default=0.99)
    parser.add_argument("--hilos", type=int, default=None)
    parser.add_argument("-o", "--salida", type=Path, default=Path("corpus.csv"))
    parser.add_argument("--referencia", type=Path, help="Programa de referencia en lugar de libgme")
    args = parser.parse_args()

    if not PCM.exists():
        subprocess.run(["cargo", "build", "--release", "--locked", "-p", "spc-core",
                        "--example", "pcm"], cwd=ROOT, check=True)
    last = args.segundos - WINDOW
    starts = sorted(set(range(0, last + 1, args.cada)) | {last})
    tracks = choose(args.coleccion, args.por_carpeta)
    print(f"{len(tracks)} pistas, ventanas en {starts} s", file=sys.stderr)

    fields = ["pista", "inicio", "estado", "correlacion", "desfase", "rms",
              "nivel_propio", "nivel_gme", "dif_db", "identicas", "dif_max", "detalle"]
    worst = {}
    with open(args.salida, "w", newline="") as out, ProcessPoolExecutor(args.hilos) as pool:
        writer = csv.DictWriter(out, fields)
        writer.writeheader()
        for done, rows in enumerate(pool.map(check, [(t, args.segundos, starts, args.referencia) for t in tracks]), 1):
            writer.writerows(rows)
            for row in rows:
                key = row["pista"]
                score = float(row["correlacion"]) if row.get("correlacion") else (
                    1.0 if row["estado"] == "silencio" else -1.0)
                if key not in worst or score < worst[key][0]:
                    worst[key] = (score, row)
            if done % 25 == 0:
                print(f"{done}/{len(tracks)}", file=sys.stderr)

    exact = sum(1 for v in worst.values() if v[1].get("dif_max") == 0 and v[1]["estado"] == "ok")
    print(f"Pistas cuya peor ventana es idéntica muestra a muestra: {exact}", file=sys.stderr)
    bad = sorted((v for v in worst.values() if v[0] < args.umbral), key=lambda v: v[0])
    scores = np.array([v[0] for v in worst.values() if v[0] >= 0])
    print(f"\nPistas: {len(worst)}   peor ventana ≥ {args.umbral}: {len(worst) - len(bad)}")
    if len(scores):
        print(f"Peor ventana por pista: mediana {np.median(scores):.4f}   mínimo {scores.min():.4f}")
    for score, row in bad:
        print(f"{score:8.4f}  {row['estado']:16} {row.get('inicio', '')!s:>4} s  "
              f"desfase {row.get('desfase', '')!s:>4}  dif {row.get('dif_db', '')!s:>6} dB  "
              f"{Path(row['pista']).parent.name}/{Path(row['pista']).name}  {row.get('detalle', '')}")
    return int(bool(bad))


if __name__ == "__main__":
    sys.exit(main())
