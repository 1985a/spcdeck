# Conversación del 23 de diciembre de 2026 · Icono, teclados graves, Corregir y signos musicales

Continúa la [del 22 de diciembre](2026-12-22-dsp-preciso-y-editor.md). El estado vivo está en [HOJA_DE_RUTA.md](../../HOJA_DE_RUTA.md).

## Qué se pidió y qué se hizo

| Petición | Resultado | Versión |
| --- | --- | --- |
| Icono con el emblema de Super Nintendo, como el de la captura `~/Screenshots/2026-12-23_10-07-01.png`, con algo que indique música | Los cuatro óvalos de colores, dibujados en vectores, con corcheas blancas, sobre el fondo oscuro redondeado. Aparece en el menú, la ventana y la barra superior | 0.9.5 |
| (Aviso del usuario) Lo de la 0.9.4 funciona | Anotado como verificado: partes de instrumento, teclado iluminado y notas iluminadas en el editor | — |
| Las notas en C0 del rollo no salen en el teclado | Los teclados de los 8 canales iban fijos de C1 a C8. Ahora se amplían por octavas hasta la nota más grave y la más aguda de la canción (hasta F#-2 en *Killer Instinct*) | 0.9.6 |
| Que el programa corrija canciones a las que les falta información de bucle, intro y demás | Botón **Corregir** (llave inglesa, junto a «Vaciar») | 0.9.7 |
| Captura con «D▯ mayor» y «D▯sus2» | Faltaba el glifo ♯. Se añade un subconjunto de DejaVu Sans con ♭ ♮ ♯ | 0.9.8 |

## Decisiones del usuario

- **Icono**: el emblema de Super Nintendo, también dentro del programa, con un símbolo de música. Advertido de que es una marca de Nintendo: vale para uso personal, pero hay que cambiarlo antes de publicar el proyecto.
- **Corregir**:
  - se aplica a toda la lista de una vez;
  - escribe en el propio archivo, después de guardar una copia en `~/.local/share/spcdeck/respaldos/<fecha>/`;
  - solo toca las canciones incompletas.

## Cómo funciona Corregir

- Módulo `crates/spcdeck-engine/src/repair.rs` y ventana `apps/spcdeck-gui/src/repair_ui.rs`.
- **Canción completa**: tiene duración, intro y bucle. Las completas no se tocan.
- **Si la canción ya trae duración**, se conserva exactamente: un número entero de vueltas (el más cercano, salvo que se pase de 2 s) y el resto como final (`end_ticks`). Sin esto, `bl-14` pasaba de 1:24 a 0:41, porque el archivo ya traía «1 vuelta».
- **Si el bucle detectado no cuadra** con la duración (bucle más largo que la canción más 2 s), la canción no se toca.
- El trabajo va en segundo plano con todos los núcleos menos uno, con progreso, **Detener**, informe y **Deshacer**. Los .zip se saltan.
- **Prueba sobre copias de 60 pistas reales**:
  - todas traían duración, pero ninguna intro ni bucle;
  - 26 corregidas, 21 de ellas con intro + 2 vueltas, que coincide con la convención de quien hizo los archivos;
  - 20 terminan solas, 12 sin bucle ni final detectables y 2 no cuadran.

## Otros hallazgos

- La prueba `leaving_or_pausing_releases_piano_events` dependía del volumen guardado del usuario (0,07). Ahora fija su propio volumen.
- `notes_keep_coming_in_infinite_loop_after_the_analysis_ends` falló 1 vez de 11, en el `check()` de makepkg. Es intermitente y queda pendiente de investigar.
- El rango de los teclados de canal (`views::channels`) lo decide `keyboard_span`.

## Estado al cerrar

- **Instalada**: 0.9.4-1, verificada por el usuario.
- **Generada y pendiente de instalar**: `dist/spcdeck-0.9.8-1-x86_64.pkg.tar.zst`. Incluye todo lo de las versiones 0.9.5 a 0.9.8.
- **Icono provisional**: hay una copia del lanzador en `~/.local/share/applications/spcdeck.desktop` y `~/.local/share/icons/spcdeck-emblema.png`. Se pueden borrar tras instalar.
- **Pruebas**: 107 superadas. Etiquetas `v0.9.5` a `v0.9.8`.
- **Pendiente**:
  - instalar la 0.9.8;
  - probar **Corregir** con una lista pequeña y comprobar **Deshacer**;
  - comprobar los ♯ en Academia;
  - investigar la prueba intermitente.
