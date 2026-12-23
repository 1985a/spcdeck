# Conversación del 22 de diciembre de 2026 · DSP preciso y editor de notas

Resumen de la sesión de trabajo, para retomarla. El estado vivo del proyecto está en [HOJA_DE_RUTA.md](../../HOJA_DE_RUTA.md) y el detalle de cada versión en el [historial del README](../../README.md#historial-de-versiones).

## Qué se pidió y qué se hizo

| Petición | Resultado | Versión |
| --- | --- | --- |
| Preparar git | Repositorio en `main`, etiqueta por versión | 0.8.0 |
| Seguir con la 1.0.0 | Temporizadores al ciclo exacto, `ENVX` como el chip, corpus de 271 pistas con libgme | 0.8.1 |
| ¿Tiene el DSP de bsnes? ¿Se conservan las funciones? → «sí, adelante» | DSP preciso a nivel de reloj, traducido del `SPC_DSP` de snes_spc (LGPL, Shay Green). Idéntico muestra a muestra a la referencia en las 271 pistas. Se conservan todas las funciones | 0.9.0 |
| ¿Cómo se nota de oído? | Fragmentos A/B en VLC. Diferencias de 0,1 a 6 ms en las notas: el usuario no las percibe, lo que es esperable | — |
| Editor: que siga la canción y poder oír los instrumentos | **Seguir**, **Oír notas** y botón ▶ por instrumento | 0.9.1 |
| En la ventana del instrumento, poder tocarlo | **Escuchar su parte**, **Toda la edición** y teclado de dos octavas con la envolvente en edición. Se mantiene lo de la 0.9.1 | 0.9.2 |
| Algunos instrumentos no sonaban; resaltar las notas en el teclado | La parte empieza en su primera nota audible. Las notas cortadas al instante ya no cuentan. El teclado se ilumina | 0.9.3 |
| Resaltar también donde se ven todas las notas | Notas y nombres iluminados en el rollo del editor | 0.9.4 |

## Decisiones del usuario

- Instalación nativa con `pacman`, sin una segunda instalación ni AppImage. Windows en espera.
- Interfaz en español, iconos y colores de los ocho canales; ayuda al pasar el puntero en las acciones nuevas.
- El DSP preciso se usa para reproducir y exportar. El modo rápido se mantiene para el análisis y las búsquedas.
- No quitar lo añadido en la 0.9.1 al ampliar la ventana del instrumento.

## Hallazgos técnicos

- La referencia exacta es la CPU de libgme con el `SPC_DSP` de bsnes. Se compila con `scripts/referencia/preparar.sh RUTA_LIBGME RUTA_BSNES` y se usa con `scripts/corpus.py --referencia`. libgme solo hace avanzar su DSP al tocar `$F3`, así que ese DSP veía escrituras futuras en RAM. Por eso la referencia también sincroniza en cada escritura.
- Con el DSP preciso, la emulación va a 78× tiempo real (antes 116×), exportar tarda 1,5 veces más y el análisis lleva 6,1 s por pista en vez de 4,0.
- Hay instrumentos cuyas «notas» de duración cero son encendidos que el juego corta al instante. Por ejemplo, el SRC 20 de *Chrono Trigger* `ct-103`. No se oyen en la canción.
- La prueba opcional `every_audible_part_sounds` (variable `SPCDECK_PROBE` con rutas separadas por `;`) comprueba que todas las partes audibles suenan.

## Estado al cerrar

- **Instalada**: 0.9.2-1.
- **Generada y pendiente de instalar**: `dist/spcdeck-0.9.4-1-x86_64.pkg.tar.zst`. Instalar con `sudo pacman -U` y comprobar con `pacman -Q spcdeck`, `pacman -Qk spcdeck` y `--version` de ambos ejecutables.
- **Pruebas**: 102 superadas.
- **Pendiente**:
  - Probar la 0.9.4 en la interfaz con la canción en la que fallaba **Escuchar su parte**.
  - Siguiente paso hacia la 1.0.0: Script700, rendimiento con bibliotecas grandes, migración y pruebas de actualización.
