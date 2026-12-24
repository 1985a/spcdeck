# SPC Deck · Hoja de ruta hasta la 1.0

**Última revisión** · 23 de diciembre de 2026

**Versión instalada** · Arch Linux x86-64, paquete `spcdeck 0.10.0-1` (según `pacman -Q` el 23 de diciembre). La 0.9.4 la verificó el usuario; lo añadido en la 0.9.5–0.10.0 está pendiente de que lo pruebe.

**Código y paquete** · **0.11.1-1**: partitura PDF grabada (pentagramas, plicas, barras, ligaduras, alteraciones, 8va). Paquete `dist/spcdeck-0.11.1-1-x86_64.pkg.tar.zst` pendiente de instalar con `sudo pacman -U`.

**Siguiente versión de desarrollo** · **1.0.0**, estabilidad y compatibilidad. La aceleración de *Schala’s Theme* quedó descartada en la salida física con la 0.8.0 instalada. El código fuente ya incluye temporizadores en el ciclo exacto de cada acceso y el DSP preciso a nivel de reloj. Su salida coincide muestra a muestra con el `SPC_DSP` de bsnes en las 271 pistas del corpus. Quedan Script700, rendimiento, migración, pruebas de actualización y pruebas presenciales de Academia.

## Por dónde retomar

1. Trabajar en el árbol que contiene este archivo. Al registrar esta revisión era `/mnt/disco16t/spcdeck-0.5.0`. La copia de Descargas corresponde a la 0.4.2.
2. Comparar `git status --short`, la versión de `Cargo.toml`, `packaging/arch/PKGBUILD` y `pacman -Q spcdeck`. El código fuente y el programa instalado pueden estar en versiones distintas.
3. Consultar el [historial de versiones del README](README.md#historial-de-versiones) para identificar cuándo se incorporó cada función. Revisar en esta hoja las pruebas pendientes.
4. El código está bajo control de versiones con git en la rama `main`, publicado en https://github.com/1985a/spcdeck (público, desde el 23 de diciembre de 2026). El primer commit corresponde a la 0.8.0 y lleva la etiqueta `v0.8.0`. `target/` y `dist/` quedan fuera del repositorio. Hacer un commit al cerrar cada tarea verificada.
5. El 22 de diciembre de 2026 el usuario confirmó con la 0.8.0 instalada y su salida física que `ct-306.spc` ya no suena acelerado. Si vuelve a aparecer, anotar el porcentaje de **Salida medida** y los contadores de **Preferencias**.
6. La comparación amplia con libgme ya se hizo con `scripts/corpus.py` (ver [Compatibilidad con libgme](#compatibilidad-con-libgme)). Hay una colección de 2812 SPC de 90 juegos en `/run/media/compadre/DATOS8T/DISCORECU/home/compadre/music/OST-Games/SNES`. La referencia precisa (CPU de libgme con el `SPC_DSP` de bsnes) se compila con `scripts/referencia/preparar.sh` y se usa con `corpus.py --referencia`. Ver [DSP preciso](#dsp-preciso-a-nivel-de-reloj). Revisar los bucles de `dkc-05.spc` y `ct-306.spc` sin forzar repeticiones.

## Decisiones del usuario

- **Linux**. Actualizar el paquete nativo `spcdeck` con `pacman` en la misma instalación. Mantener `/usr/bin/spcdeck`, `/usr/bin/spcdeck-gui` y `/usr/share/applications/spcdeck.desktop`. Evitar una segunda instalación, accesos duplicados y entregas AppImage.
- **Windows**. En espera hasta que el usuario lo solicite. Existen un guion y un flujo manual sin validar. La publicación para Linux puede avanzar de forma independiente.
- **Icono**. El usuario pidió el emblema de cuatro colores de la Super Nintendo con algo que indique música. Se usa el emblema, dibujado en vectores, con corcheas blancas. Es una marca registrada de Nintendo. El 23 de diciembre de 2026, avisado del riesgo, el usuario decidió publicar el proyecto en GitHub con este icono y no cambiarlo.
- **Corregir canciones**. Decisión del usuario: toda la lista de una vez, escribiendo en el propio archivo tras guardar una copia en `~/.local/share/spcdeck/respaldos/`, y solo en las canciones incompletas. Una duración existente se conserva exactamente.
- **Idioma**. A petición del usuario (23 de diciembre de 2026), todo el programa está también en inglés, como Zebamp. El texto se escribe en español en el código con `tr("…")` / `trf!("…", valores)` (o `tk("…")` para lo que se traduce al mostrarse) y su traducción va en `crates/spcdeck-i18n/en.json`. Toda frase nueva necesita su entrada: la prueba `every_marked_text_is_translated` falla si falta. El español sigue siendo el idioma por defecto.
- **Interfaz**. Mantener los nombres en español, los iconos representativos y los colores de los ocho canales. Acompañar las acciones nuevas con texto o ayuda al pasar el puntero.

## Qué llegó en la 0.5.0

La 0.5.0 incorporó las correcciones previstas para la 0.4.3 y adelantó parte de las tres versiones siguientes. La [guía de uso](docs/GUIA-0.5.0.md) describe los controles de aquella versión.

| Área | Ya disponible |
| --- | --- |
| Estabilidad | Detección de bucles con dos tolerancias, compresión de patrones, medidor de memoria, análisis completo al exportar, saltos en segundo plano y aviso de cambios pendientes. |
| Estudio | Proyectos `.spcdeck` de formato 1, autoguardado cada 12 segundos, recuperación, deshacer y rehacer, copiar entre canciones y reproducción desde el proyecto cuando el SPC no cabe. |
| Mezcla e instrumentos | Ocho canales, nivel, panorama, silencio, solo, onda, espectro, ADSR, ganancia y recorte BRR, bucle, reemplazo WAV y efectos por nota. |
| Academia | Piano con sonido, manos, acordes, tonalidad, digitación sugerida, metrónomo, ejercicios de tres niveles, historial, PDF y MusicXML. |
| Composición | Proyecto en blanco con el banco de la demo e importación de MIDI 0 y 1 con división PPQN. |
| Reproductor y Laboratorio | Biblioteca SNES por juego, autor o título, preferencias de audio, paneles plegables, F11, colores de acento, registros y RAM. ZIP integrado, RSN y 7z con 7-Zip, FLAC y OGG con FFmpeg. Script700 parcial. |

## 0.6.0 · Mezcla e instrumentos BRR

**Objetivo**. Que lo escuchado, lo guardado y lo exportado coincidan de forma predecible.

- [x] En Laboratorio, **Ir a PC** conserva la dirección y la posición anterior. **Volver a RAM** las recupera tras varios saltos o tras abrir Registros. **Inicio** lleva a `0000`. Hay pruebas con eventos de ratón hasta `FFFF`.
- [x] Verificar en PCM y WAV panorama extremo, niveles 0 %, 100 % y 200 %, silencio y solo. Probar guardado, reapertura, fijación única de la mezcla, deshacer y rehacer.
- [x] Ofrecer **Original**, **Proyecto actual** y **Última escucha** en la exportación. Señalar si hay cambios posteriores. Conservar el banco original al guardar ediciones BRR en el formato 1 mediante un campo opcional.
- [x] Probar dos salidas virtuales ALSA, búferes de 64 y 128 muestras a 48 kHz, vuelta a Auto y dispositivo inexistente. Comprobar que el último salto solicitado prevalece. El panel de preferencias informa de bloques recibidos, omitidos y errores.
- [x] Comprobar recorte, inversión, ganancia, bucle y copia independiente de una muestra BRR compartida en el banco de prueba. Validar la RAM completa tras deshacer, rehacer y reabrir. Rechazar la operación si falta espacio sin sobrescribir el banco.
- [x] Comparar volumen, tono, ADSR y eco de una nota con fundido, vibrato, deslizamiento y cambio de eco entre proyecto directo y SPC reconstruido. Coincidieron los registros en cinco instantes. La guía explica la rejilla de 4 ms y los pasos de efectos desde 20 ms.
- [x] Probar dos procesos interrumpidos, recuperación por separado, guardado y compatibilidad con el borrador anterior. Repetir 15 veces tras corregir la liberación de bloqueos.
- [ ] Verificar la ventana real y la salida física. Repetir la demo y una canción real con canal 1 a la izquierda y canal 2 al 50 %, guardar, reabrir, escuchar el WAV y comparar tras fijar. Probar dos dispositivos, búfer pequeño, Auto y saltos rápidos. Registrar dispositivo, frecuencia, bloques, errores y cortes audibles.

**Resultados de la 0.6.0** · 62 pruebas superadas con las dos salidas virtuales. La demo, *Morning Sunlight* y *Jungle Groove* conservaron la energía de cada canal al reabrir el proyecto. Tras fijar la mezcla, el cambio de nivel RMS fue inferior al 0,04 % en ambos canales de los tres casos. *Jungle Groove* también permitió comprobar la exportación directa de un arreglo demasiado grande para un SPC. Se generaron capturas de las seis vistas, el inspector, la RAM y el salto a PC en 1440×940 y 1024×680. Se repitió la comparación con libgme de las cinco pistas de referencia con correlaciones de 0,924 a 0,998 durante los primeros cuatro segundos.

El paquete se validó con `pacman -Qp` y `pacman -U --print`. En una carpeta temporal ambos binarios del paquete indicaron 0.6.0. Se creó y reconstruyó la demo, se volvió a leer su SPC y se exportaron WAV estéreo, MIDI, IT, muestras, MusicXML y PDF. La comprobación de audio virtual no permite evaluar cortes en altavoces. La ventana en el escritorio y el teclado MIDI físico siguen pendientes.

## 0.7.0 · Academia de piano

**Objetivo**. Que la práctica mida de forma útil el ritmo y las notas de cada mano.

- [x] Probar voces con cruce breve, percusión y silencios. El reparto usa la mediana de cada canal, se puede corregir en **Manos** y señala ambigüedades. Comprobar inversiones, tonalidad transpuesta y posiciones de cinco dedos.
- [x] Probar con datos simulados la liberación de notas del teclado del PC, ratón y MIDI, incluidas entradas simultáneas, cambio de octava, pausa, salida de Academia y desconexión. Comprobar la selección del puerto después de una renumeración ALSA.
- [x] Verificar metrónomo, aciertos, errores y omisiones al 50 %, 75 % y 100 %, en Esperar notas y Ritmo. Probar la vuelta de B a A y que una omisión antigua no se cuente repetidamente.
- [x] Completar ejercicios simulados de 2, 4 y 8 compases con errores conocidos, guardar y volver a leer los resultados. Verificar la comparación entre sesiones, la lectura de entradas antiguas y el guardado en dos ventanas.
- [x] Comparar las notas de cada ejercicio con MusicXML y PDF. Validar XML con xmllint, comprobar la suma de duraciones por compás y revisar dos páginas A4 con Poppler. Comprobar sostenidos, becuadros, ligaduras, silencios y continuación al pasar de página.
- [ ] Probar en escritorio real con teclado MIDI USB, desconexión y reconexión físicas. Abrir MusicXML en un editor musical y comprobar la impresión en papel.
- [ ] Comprobar la salida física del usuario con la 0.7.0, incluyendo la mezcla y el caso de saltos de audio de la 0.6.0.

### Audio de la 0.7.0

Se reprodujo un corte de la 0.6.0 al coincidir una lectura de la interfaz de 250 µs con un bloque de 1024 cuadros estéreo. Se sustituían por silencio los 2048 valores del bloque. La salida espera ahora un máximo de un cuarto del periodo, limitado a 3 ms, solo cuando el reproductor está ocupado. Reutiliza los vectores de visualización y libera las copias antiguas del emulador fuera del bloqueo. Se corrigió además la pausa al preescuchar una edición desde un punto distinto del inicio.

En la misma prueba se obtuvieron cero diferencias con la señal de referencia. En una ejecución aislada a 48 kHz con ALSA virtual, 8064 lecturas de RAM y cinco saltos, se recuperaron 396 bloques, sin omisiones, plazos excedidos ni errores. El WAV de la demo coincidió byte por byte con el de la instalación 0.6.0. Se mantuvieron las preferencias del usuario.

La demo y las cinco canciones de referencia cumplieron los plazos con 1024 cuadros y en la prueba aislada con 128. Con las demás pruebas en paralelo se observaron ocho retrasos a 128 cuadros en la demo. La salida física y el servidor PipeWire no estuvieron accesibles desde el entorno de desarrollo.

**Comprobaciones** · 78 pruebas superadas en compilación optimizada con las salidas ALSA virtuales. Se renderizaron las vistas principales, el piano en práctica y el historial a 1440×940 y 1024×680. Los dos binarios extraídos del paquete indicaron 0.7.0. Se comprobó el lanzador, la reproducción virtual, la reconstrucción de la demo y la exportación WAV, MIDI, IT, muestras, PDF y MusicXML.

## 0.8.0 · MIDI y composición desde cero

El objetivo de esta versión fue elegir el banco y revisar cómo se reparten las ocho voces antes de sustituir las notas.

- [x] Crear composiciones desde la demo o un banco SPC elegido en **Proyecto**. Analizar el banco en segundo plano, permitir cancelar y elegir la muestra para dibujar notas.
- [x] Revisar cada canal y cada tecla de percusión, asignar muestra, voz inicial, voz fija, prioridad y octava. Indicar el instante y motivo de cada omisión. Probar cancelación, deshacer y rehacer.
- [x] Probar MIDI 0 y 1 con cambios de tempo entre pistas, nueve notas simultáneas, percusión, eventos truncados y notas sin cierre. Conservar las teclas del canal 10 al exportar mediante un campo opcional `drum_key` del formato 1.
- [x] Copiar entre afinaciones separadas una octava y comprobar posición, duración y altura con el redondeo del registro de tono. Probar percusión con muestra, ruido y registros fuera de rango.
- [x] Guardar y reabrir un arreglo creado desde cero con tres notas y otro importado de 90 notas después de retirar el archivo de banco de prueba. Coincidieron las notas, el PCM y el MIDI exportados antes y después de reabrir. libgme reprodujo ambos SPC con correlación superior a 0,99999 en los dos primeros segundos.
- [x] Probar secuencias largas, compresión y límites de bucles. Con 8192 notas en 1048 segundos se ahorraron 63 390 bytes. En *Jungle Groove* se detectaron 8167 notas en 305 segundos sin un bucle confirmado. La compresión ahorró 7920 bytes. Quedan 64 135 bytes necesarios frente a 14 677 contiguos disponibles. Se comprobó que el proyecto conserva la duración completa y el último evento sin recortar el arreglo.
- [ ] Validar con el dispositivo físico el ritmo de salida y los saltos, además del teclado MIDI USB, los diálogos del escritorio y la impresión de partituras.

### Velocidad de reproducción y pulso estimado

El usuario observó aceleración desde el principio de *Schala’s Theme* (`ct-306.spc`) y una lectura de 109 BPM en la 0.7.0. El análisis ahora contrasta los intervalos de ataque de voces independientes cuando la estimación global encaja mal con esas voces. Para esta pista resulta aproximadamente 82 BPM. Es una estimación para la rejilla y el metrónomo. El reproductor mantiene el reloj del SPC. La caché de análisis pasa a versión 7 y se conserva la identidad de la canción para el historial.

Al comparar el WAV de la 0.7.0 instalada con libgme a 32 kHz en 17 ventanas a lo largo de 146 segundos, el desfase máximo fue de una muestra. El paquete 0.8.0 produjo un WAV idéntico con `--rate 32000 --tag-length --no-lowpass`. La comparación independiente de la 0.8.0 con libgme en 16 ventanas, desde 0 hasta 144 segundos, mostró también un máximo de una muestra. La correlación de la forma de onda varió entre 0,91 y 1. No se reprodujo una aceleración acumulada en estos archivos. Falta medir la salida en vivo.

Con la 0.8.0 instalada, el usuario confirmó en su salida física que la pista ya no suena acelerada.

Se comprobó con la demo y `ct-306.spc` que cambiar solo la estimación de BPM deja el audio y la posición intactos a 32, 44,1, 48 y 96 kHz. En **Preferencias** se mide la cantidad de cuadros solicitados por segundo frente al reloj monotónico. El botón con velocímetro muestra el efecto combinado de **Velocidad** y **Tempo** y los devuelve al 100 %.

### Pruebas de la 0.8.0

Pasaron 89 pruebas en modo optimizado con ALSA virtual. Se renderizó la interfaz, incluida la vista previa MIDI, a 1440×940 y 1024×680. Al ejecutar las pruebas en paralelo hubo ocho bloques fuera de plazo en la demo a 128 cuadros y uno durante la prueba de RAM a 1024. En la repetición aislada, la demo y seis canciones cumplieron los plazos a 128 y 1024 cuadros. En 7808 lecturas de RAM y cinco saltos se recuperaron 351 bloques, sin omisiones, retrasos ni errores. El servidor PipeWire y el dispositivo de audio físico no estaban accesibles.

Se verificaron el paquete con `pacman -Qp` y `pacman -U --print`, el lanzador y los dos ejecutables extraídos en una carpeta temporal. Ambos indicaron 0.8.0. Se reconstruyó la demo, se abrió su SPC y se exportaron WAV, MIDI, IT, muestras, PDF y MusicXML. El sistema de archivos de la instalación estaba en modo de solo lectura.

## 0.10.0 · Paquete para DAW

**Petición del usuario** · Exportar para mejorar el audio en otra herramienta como FL Studio, que sirva en cualquier DAW y con todo lo que necesite un profesional del audio.

- [x] Pistas sin eco por canal, eco aparte (opción `disable_main` del DSP) y mezcla de referencia, alineadas desde 0, sin el mezclador ni los efectos de SPC Deck. WAV de 32 bits flotante o 24 bits con marcadores `cue`/`labl`. A 32 kHz las muestras son exactamente las del chip.
- [x] Conversión a 44,1/48/96 kHz con sinc de Kaiser (β 9, 64 coeficientes, una fase exacta por posición): error frente al tono ideal por debajo de 6·10⁻⁶ hasta 12 kHz.
- [x] Suma de pistas frente a mezcla: el chip redondea el volumen principal por separado en cada pista (como mucho un paso de 16 bits por pista). En *Jungle Groove* (`dkc-05`) hay además 24 muestras en las que el acumulador de voces del chip satura (la mezcla original se queda en −15360). Las pistas sueltas no saturan. El informe separa las dos cosas.
- [x] MIDI con las muestras originales (canal = voz, programa = muestra, altura real) y General MIDI, con tempo, marcadores y recortado a la duración del audio. Banco SF2, SFZ por muestra y WAV con `smpl`. ADSR/GAIN traducidas a la envolvente del sampler. El ruido del SNES (LFSR de 15 bits) es otro instrumento.
- [x] Prueba con FluidSynth: el MIDI con el SF2 tiene una similitud cromática de 0,896 (*Schala's Theme*) y 0,885 (*Jungle Groove*) con la mezcla real. Desplazado un semitono baja a 0,08–0,36 y desplazado 2 s, a 0,37–0,57: afinación y alineación correctas.
- [x] Memoria: como mucho 4 pistas a la vez. *Jungle Groove* (313 s) pasa de 2,1 GB a 950 MB de pico, en 21 s.
- [ ] Que el usuario abra un paquete en un DAW real (FL Studio con Wine, Reaper, Bitwig…) y compruebe los marcadores, el SF2 y los SFZ. Aquí no había sfizz para comprobar los SFZ con un reproductor real.

## 1.0.0 · Estabilidad y compatibilidad

**Objetivo**. Publicar una versión estable para el entorno Linux del usuario. El objetivo multiplataforma original queda condicionado a su decisión sobre Windows.

- [x] Ampliar el corpus de comparación con libgme a 271 pistas de 90 juegos y ventanas hasta el segundo 58. Se corrigieron dos fallos de emulación. Detalle en [Compatibilidad con libgme](#compatibilidad-con-libgme).
- [x] Sustituir el DSP por uno preciso a nivel de reloj, traducido del `SPC_DSP` de snes_spc 0.9.0 que usa bsnes, sin perder funciones. Las 271 pistas del corpus coinciden muestra a muestra con la referencia. Detalle en [DSP preciso](#dsp-preciso-a-nivel-de-reloj).
- [ ] Probar el DSP preciso en la salida física. Escuchar *Secret of Mana* `sd2-43`, *Jungle Book* `jbook-08` y *Boogerman* `boog-01`, y comprobar la mezcla, el solo y las interpolaciones en la interfaz gráfica.
- [ ] Revisar la afinación, los bucles falsos y el final de canción.
- [ ] Completar por etapas Script700. Quedan secciones de datos, inclusiones y extensiones. Definir los límites de lectura y ejecución, probar archivos conocidos y explicar las instrucciones incompatibles.
- [ ] Evaluar la sincronización opcional de envolventes, el desensamblador SPC700 en Laboratorio y la edición interactiva en terminal. Hoy la terminal ofrece el subcomando `edit`.
- [ ] Medir tiempo de análisis, memoria y respuesta de la interfaz con bibliotecas grandes. Revisar el rendimiento con reproducciones largas y búsquedas repetidas.
- [ ] Verificar apertura de proyectos de formato 1, preferencias, biblioteca, caché, historial y borradores tras actualizar. Si cambia el formato, documentar y probar la migración con una copia.
- [ ] Validar la actualización real desde el paquete anterior y la vuelta a ese paquete con datos de prueba. Revisar el lanzador, el icono y las dependencias opcionales con y sin FFmpeg y 7-Zip.

**Cierre**. Publicar resultados de pruebas automáticas y manuales, límites conocidos, guía actualizada y paquete nativo verificado. Registrar qué objetivos opcionales se aplazaron.

### Compatibilidad con libgme

El 22 de diciembre de 2026 se compararon con libgme 0.6.6 271 pistas de la colección, tres por juego, en ventanas de dos segundos cada diez hasta el segundo 58. Para localizar cada divergencia se compiló el núcleo `Snes_Spc` de libgme con un registro de instrucciones y se comparó instrucción a instrucción con el nuestro. Ese registro y el trazador quedan fuera del repositorio.

| Medida | 0.8.0 | Código actual |
| --- | --- | --- |
| Mediana de correlación por ventana | 0,9943 | 0,9999 |
| Ventanas por debajo de 0,99 | 631 de 1527 | 191 |
| Ventanas por debajo de 0,9 | 93 | 48 |
| Pistas con alguna ventana por debajo de 0,9 | 52 | 16 |

**Fallos corregidos**

- *Temporizadores*. Se leían y escribían como al empezar la instrucción, hasta cinco ciclos antes del acceso real. Un bucle de espera podía perder un pulso y desplazar la música. En *Secret of Mana* `sd2-43` el audio se adelantaba 144 muestras a partir del segundo 17,2. Ahora cada acceso a `$F1` y `$FA`–`$FF` se sitúa en su ciclo, con la tabla de blargg verificada en hardware. La fase inicial del divisor sigue a libgme, porque el SPC no la guarda. `INCW` y `DECW` acceden ahora a la memoria en el orden del chip. Con estos cambios, 4,6 millones de instrucciones de `sd2-43` coinciden exactamente con libgme.
- *ENVX*. Mostraba la envolvente ya actualizada para la muestra siguiente. Ahora muestra la usada en la muestra en curso, como `t_envx_out` en el `SPC_DSP` preciso de bsnes. Los drivers que esperan a una envolvente, como *Jurassic Park*, se sincronizan así como en el chip.

**Diferencias que no son fallos nuestros**

- libgme aplica una ganancia de 1,4 y por eso suena 2,9 dB más fuerte en todas las pistas.
- La salida de libgme llega cuatro muestras (125 µs) más tarde que su CPU.
- libgme no carga la ROM de arranque real: deja ceros y los bytes `FF C0` en `$FFFE`. Nosotros usamos la ROM real, que termina en `C0 FF`. *Boogerman* y *Jungle Book* leen esa zona y siguen otro camino en libgme.
- El DSP rápido de libgme hace visibles los registros en otro punto de la muestra. Las lecturas de `ENVX` en *Air Strike Patrol* y *Jurassic Park* pueden variar en una unidad.

El audio cambia respecto a la 0.8.0, porque los sucesos del temporizador llegan hasta 127 ciclos antes. Los WAV ya no coinciden byte a byte con los de versiones anteriores. La emulación pasó de 128 a 116 veces el tiempo real en *Secret of Mana*.

### DSP preciso a nivel de reloj

El DSP anterior calculaba cada muestra de golpe, al final de su periodo. El nuevo (`crates/spc-core/src/dsp.rs`) reparte el trabajo en los 32 relojes de cada muestra como el chip: lecturas de BRR, cambios de `ENVX`, `OUTX` y `ENDX`, lectura de `KON` y `KOFF`, y lectura y escritura del eco. Es una traducción a Rust del `SPC_DSP` de Shay Green (snes_spc 0.9.0, LGPL 2.1 o posterior), el que usa bsnes. El aviso de copyright está en la cabecera del archivo.

- La CPU hace avanzar el DSP hasta el ciclo exacto de cada acceso a `$F3` y de cada escritura en RAM. Así el DSP ve cada cambio cuando lo vería el chip. Con el tempo cambiado, el reloj del DSP se escala igual que antes.
- Se conservan todas las funciones: silenciar y solo (solo afectan a la mezcla, la voz sigue funcionando), ganancia por canal, las cuatro interpolaciones, las opciones para forzar la desactivación de partes del DSP, el cambio de tono, los sucesos de nota, `voice_info` y el modo rápido de análisis y búsqueda.
- Con los valores por defecto la salida es la del chip. Las demás interpolaciones y opciones se aplican en el mismo punto del recorrido.

**Verificación**. `scripts/referencia/preparar.sh` compila una referencia con la CPU de libgme 0.6.6 y el `SPC_DSP` de bsnes (commit `11fa5e7`). Lleva tres cambios para comparar sin artefactos de libgme. El DSP avanza también en cada escritura en RAM: libgme solo lo hace al tocar `$F3`, y así su DSP veía escrituras futuras, como el sample que *Jungle Book* lee de la RAM que cambia. Además, el búfer de eco se limpia con ceros y, con `EDL` a 0, se limpian 4 bytes. Resultado con `corpus.py --referencia`: **271 de 271 pistas idénticas muestra a muestra** en todas las ventanas.

Frente a libgme normal, que usa el DSP rápido, las ventanas por debajo de 0,99 bajaron de 191 a 115 y las pistas con alguna ventana por debajo de 0,9 de 16 a 15. Lo que queda son diferencias de ese DSP rápido.

**Rendimiento**. La emulación bajó de 116 a 78 veces el tiempo real en *Secret of Mana* `sd2-43`. El DSP ocupa tres cuartas partes del tiempo y la sincronización con la CPU un 1 %. Exportar esa pista de 4,5 minutos pasó de 6,7 a 10,2 s y el análisis (`spcdeck info`) de 4,0 a 6,1 s. La reproducción solo necesita una vez el tiempo real.

**Pruebas**. Hay cinco pruebas nuevas en `spc-core`. Comprueban que cualquier reparto de relojes da la misma salida, el retardo de `KON`, el borrado de `ENDX`, que una voz silenciada sigue funcionando, y que el DSP avanza hasta el ciclo de cada acceso. Pasan 97 pruebas. Se exportó `sd2-43` con cada interpolación, velocidad, tempo, tono, silencio, solo y canales separados. El solo del canal 2 coincide con su pista separada.

## Casos que conviene conservar

| Canción | Archivo de referencia | Resultado en 0.5.0 |
| --- | --- | --- |
| Chrono Trigger · Morning Sunlight | `ct-103.spc` | SPC reconstruido y reabierto |
| Donkey Kong Country · Jungle Groove | `dkc-05.spc` | El arreglo completo funciona desde el proyecto. El SPC excede la memoria disponible |
| Final Fantasy VI · The Mines of Narshe | `ff6-102.spc` | SPC reconstruido y reabierto |
| Zelda · Beginning of the Journey | `loz3-02.spc` | SPC reconstruido y reabierto |
| Super Metroid · Opening | `sm-15.spc` | SPC reconstruido y reabierto |

La reconstrucción pasó de **2 de 5** en la 0.4.2 a **4 de 5** en la 0.5.0. Reabrir el archivo comprueba que se puede leer. La fidelidad musical requiere comparar el audio. Para *Jungle Groove*, el arreglo de 305 segundos necesitó 64 135 bytes y el mayor bloque libre fue de 14 677. La exportación directa produjo un WAV de 305,5 segundos. Evitar forzar un bucle falso o recortar la canción sin avisar.

En la 0.5.0 pasaron **53 pruebas**. Se renderizaron las seis vistas y el inspector sin pantalla a 1440×940 y 1024×680. Quedó pendiente probar la ventana en una sesión gráfica real, la salida física y un teclado MIDI físico. La comparación de los primeros cuatro segundos con libgme dio correlaciones entre 0,924 y 0,998 en las cinco pistas.

## Dónde trabajar

| Código | Responsabilidad |
| --- | --- |
| [spc-core](crates/spc-core/src/) | CPU, DSP, BRR y Script700 |
| [spc-tools](crates/spc-tools/src/) | `analysis.rs`, `arrange.rs`, `instrument.rs`, `import.rs`, `midi.rs` y `score.rs` |
| [spcdeck-engine](crates/spcdeck-engine/src/) | Reproducción, salida de audio, práctica, MIDI, caché y exportación |
| [Interfaz gráfica](apps/spcdeck-gui/src/) | `laboratory.rs` para la RAM, `workbench.rs` para mezcla, `inspector.rs` para BRR, `project.rs` y `drafts.rs` para guardado, `editor.rs`, `practice_ui.rs`, `history.rs` y `views.rs` |
| [Terminal](apps/spcdeck/src/) | Comandos en `cli.rs` y terminal interactiva en `tui/` |
| [Paquete Arch](packaging/arch/PKGBUILD) | Instalación, dependencias, iconos y documentación |

## Comprobaciones antes de publicar

Desde la raíz del proyecto, usar una carpeta temporal para las salidas y aislar los datos de prueba de la sesión habitual.

```bash
pruebas=$(mktemp -d)
(
  set -e
  export XDG_CONFIG_HOME="$pruebas/config" XDG_CACHE_HOME="$pruebas/cache" XDG_STATE_HOME="$pruebas/state"
  mkdir -p "$pruebas/capturas"
  # Solo para las pruebas de Linux. El fichero configura dos dispositivos ALSA sin sonido.
  # SPCDECK_TEST_SONG admite un SPC local para las pruebas de mezcla y memoria.
  # SPCDECK_CLOCK_SONG admite una pista para probar la posición con cuatro frecuencias.
  export SPCDECK_COMPOSITION_DIR="$pruebas"
  # SPCDECK_BENCH_AUDIO admite rutas separadas por punto y coma para medir tiempos de audio.
  ALSA_CONFIG_PATH="$PWD/scripts/prueba-alsa.conf" DECK_SHOTS="$pruebas/capturas" cargo test --release --workspace --locked -- --include-ignored
  ALSA_CONFIG_PATH="$PWD/scripts/prueba-alsa.conf" cargo test --release --workspace --locked -- --include-ignored --nocapture --test-threads=1 audio::tests engine::tests::audio_while
  cargo build --workspace --release --locked
  ./target/release/spcdeck demo -o "$pruebas/demo.spc"
  ./target/release/spcdeck edit rebuild "$pruebas/demo.spc" -o "$pruebas/copia.spc"
  ./target/release/spcdeck info "$pruebas/copia.spc"
  ./target/release/spcdeck render "$pruebas/demo.spc" --loops 1 -o "$pruebas/demo.wav"
  ./target/release/spcdeck export "$pruebas/demo.spc" --midi --it --samples --musicxml --pdf -o "$pruebas/export"
)
```

Para comparar con libgme, instalar NumPy y libgme en el entorno de pruebas y ejecutar `python3 scripts/comparar.py "$pruebas/demo.spc" --segundos 4`. Para una colección completa usar `python3 scripts/corpus.py CARPETA --por-carpeta 3 --segundos 60 --cada 10 -o "$pruebas/corpus.csv"`. Tarda menos de un minuto con 271 pistas. Para la comparación exacta, compilar la referencia con `scripts/referencia/preparar.sh RUTA_LIBGME RUTA_BSNES` y añadir `--referencia target/referencia/spcref`. Todas las pistas deben quedar idénticas muestra a muestra. Repetir con copias de las pistas de referencia si están disponibles. Para la prueba larga de *Schala’s Theme* usar `python3 scripts/comparar.py "$pruebas/ct-306.spc" --segundos 146 --cada 10` tras copiar la pista en esa carpeta.

1. Revisar la versión de `Cargo.toml`, las entradas locales de `Cargo.lock`, `pkgver`, `pkgrel`, la guía instalada por el PKGBUILD y el README.
2. Añadir al principio del [historial del README](README.md#historial-de-versiones) una entrada por versión con las funciones y correcciones implementadas y un enlace a su guía si existe. Conservar las entradas anteriores. Registrar aquí las pruebas realizadas y las pendientes.
3. Para generar el paquete nativo desde la raíz, ejecutar `mkdir -p dist` y después `(cd packaging/arch && PKGEXT=.pkg.tar.zst PKGDEST="$PWD/../../dist" makepkg)`. Comprobar el nombre y la versión del archivo generado con `pacman -Qp`.
4. Cuando se solicite instalar, actualizar con `sudo pacman -U` seguido de la ruta del paquete concreto. Comprobar `pacman -Qk spcdeck`, `spcdeck --version`, `spcdeck-gui --version` y el acceso del menú. Distinguir siempre entre compilación, instalación y prueba de uso.

## Registro de continuidad

Al cerrar una sesión, marcar solo lo comprobado, actualizar la cabecera y dejar el siguiente paso concreto. Conservar los fallos reproducibles aunque exista una alternativa temporal.

| Fecha | Versión | Avance comprobado | Próxima acción |
| --- | --- | --- | --- |
| 2026-12-21 | 0.5.0-1 | Instalación nativa confirmada. 53 pruebas superadas durante el desarrollo. | Probar mezcla, guardado y exportación con salida física para la 0.6.0. |
| 2026-12-22 | 0.6.0-1 | Paquete nativo comprobado. 62 pruebas con ALSA virtual. La instalación sigue en 0.5.0-1. | Confirmar la actualización y el audio físico. Continuar con la asignación de manos de la 0.7.0. |
| 2026-12-22 | 0.7.0-1 | Instalación previa 0.6.0-1 confirmada. Paquete 0.7.0-1 validado, 78 pruebas y comparación de audio. | Confirmar actualización y audio físico. Después, selector de banco para composición en 0.8.0. |
| 2026-12-22 | 0.7.0-1 | Instalación confirmada con pacman y ambos ejecutables. Se documentaron en el README las 11 versiones de la 0.1.0 a la 0.7.0. | Comprobar si persisten los cortes en la salida física y completar las pruebas de Academia. |
| 2026-12-22 | 0.8.0-1 | 89 pruebas, dos proyectos reabiertos sin el SPC de origen, comparación de *Schala’s Theme* y paquete nativo verificado. Instalación aún en 0.7.0-1. | Validar la actualización y medir el ritmo con la salida física. Continuar con estabilidad y compatibilidad para la 1.0.0. |
| 2026-12-22 | 0.8.0-1 | Actualización confirmada con pacman y ambos ejecutables. Los 36 archivos están presentes. | Retomar la 1.0.0 por la prueba de audio en vivo con `ct-306.spc`. |
| 2026-12-22 | 1.0.0 en desarrollo | El usuario confirmó que `ct-306.spc` ya no suena acelerado. Repositorio git creado. Corregida la configuración ALSA de pruebas en equipos con tarjeta. Corpus libgme de 271 pistas, temporizadores en el ciclo del acceso y `ENVX` como en el chip. 92 pruebas superadas. Sin paquete nuevo. | Referencia con el `SPC_DSP` de bsnes y revisar las pistas con diferencias de contenido. |
| 2026-12-22 | 0.8.1-1 | Paquete generado con makepkg: pruebas superadas, 36 archivos, ejecutables en 0.8.1. | Instalar con pacman y comprobar *Secret of Mana* `sd2-43` en la salida física. |
| 2026-12-22 | 0.8.1-1 instalada · 0.9.0 en desarrollo | Instalación de la 0.8.1-1 comprobada con pacman y ambos ejecutables. DSP preciso a nivel de reloj, idéntico muestra a muestra a la referencia con el `SPC_DSP` de bsnes en 271 pistas. 97 pruebas superadas. Sin paquete nuevo. | Probar el DSP preciso en la salida física. Seguir con Script700 y el rendimiento con bibliotecas grandes. |
| 2026-12-22 | 0.9.0-1 | Paquete generado con makepkg y pruebas, instalado y comprobado con pacman y ambos ejecutables. Comparación A/B con la 0.8.1: 18 pistas casi iguales y 46 con diferencia medible. En las de más cambio, las notas se desplazan entre 0,1 y 6 ms. El usuario no percibe diferencias de oído. | Seguir con Script700 y el rendimiento con bibliotecas grandes hacia la 1.0.0. |
| 2026-12-22 | 0.9.1-1 | Editor de notas: seguir la reproducción y oír notas e instrumentos con el DSP (`spcdeck-engine/src/audition.rs`). 98 pruebas y capturas sin pantalla. Paquete generado. | Instalar y probar en la interfaz: seguir con la edición y el original, oír notas en pausa y durante la reproducción. |
| 2026-12-22 | 0.9.2-1 | Ventana del instrumento: **Escuchar su parte**, **Toda la edición** y teclado de dos octavas con la envolvente en edición. Se mantiene lo añadido en la 0.9.1 a petición del usuario. 100 pruebas y capturas. Paquete generado. | Instalar y probar en la interfaz el teclado y la escucha de una parte. |
| 2026-12-22 | 0.9.3-1 | El usuario vio instrumentos sin sonido en **Escuchar su parte**. La causa: empezaba en la vista, y había instrumentos que entraban más tarde o que solo tenían notas cortadas al instante (duración cero). Corregido, con el teclado iluminado. Prueba opcional `every_audible_part_sounds` (variable `SPCDECK_PROBE`): todas las partes audibles de seis canciones reales suenan. 102 pruebas. Paquete generado. | Instalar y probar con la canción en la que falló. |
| 2026-12-22 | 0.9.4-1 | A petición del usuario, las notas que suenan se iluminan también en el rollo del editor, con su fila en la columna de nombres. 102 pruebas y capturas. Paquete generado. | Instalar y probar las 0.9.3 y 0.9.4 con la canción en la que fallaba **Escuchar su parte**. |
| 2026-12-23 | 0.9.5-1 | Icono nuevo con el emblema de Super Nintendo y corcheas, a petición del usuario (marca de Nintendo: solo para uso personal). La prueba `leaving_or_pausing_releases_piano_events` fallaba con el volumen guardado del usuario (0,07); ahora fija su propio volumen. 102 pruebas. Paquete generado. | Instalar. Después se pueden borrar `~/.local/share/applications/spcdeck.desktop` y `~/.local/share/icons/spcdeck-emblema.png`, que hacían de icono provisional. |
| 2026-12-23 | 0.9.6-1 | El usuario vio que las notas en C0 del rollo no tenían tecla. Los teclados de canal iban fijos de C1 a C8; ahora se amplían por octavas según la canción. En 28 pistas reales, 6 bajan de C1 (*Killer Instinct* `ki-01` llega a F#-2). 103 pruebas. Paquete generado. | Instalar y comprobar con una pista de *Killer Instinct* o *Contra III*. |
| 2026-12-23 | 0.9.7-1 | Botón **Corregir** (módulo `repair` del motor y ventana `repair_ui`). Probado sobre copias de 60 pistas de la colección: todas traían duración y ninguna intro ni bucle. Se corrigieron 26; en 21 de ellas sale intro + 2 vueltas, la convención de quien hizo los archivos, lo que confirma la detección. 12 sin bucle ni final detectados, 20 que terminan solas, 2 con un bucle que no cuadra con su duración (no se tocan). 107 pruebas y capturas. Paquete generado. | Instalar y probar **Corregir** con una lista pequeña. Comprobar **Deshacer**. |
| 2026-12-23 | 0.9.8-1 | Captura del usuario: «D▯ mayor» y «D▯sus2» en Academia. Faltaba el glifo ♯ (U+266F) en las fuentes de egui. Se añade `music-signs.ttf` (DejaVu Sans, solo U+266D–U+266F, 11 KB) como respaldo. Revisados los 90 caracteres no ASCII de las cadenas del programa: ninguno queda sin glifo. 107 pruebas. Paquete generado. | Instalar y comprobar los signos en Academia con una canción en tonalidad con sostenidos. Investigar `notes_keep_coming_in_infinite_loop_after_the_analysis_ends`: falló 1 vez de 11 (en el `check()` de makepkg) y pasó en las otras 10. Es intermitente y no tiene relación con los cambios de este día. |
| 2026-12-23 | 0.10.0-1 | Paquete para DAW: módulos `daw` y `resample` del motor, `soundfont` de spc-tools, modo banco y marcadores del MIDI, WAV de estudio con marcadores, opción `disable_main` del DSP, botón **DAW** con ayuda y selector de bits, subcomando `spcdeck daw`. Probado con *Schala's Theme* (`ct-306`, sin bucle detectado: dura lo de sus etiquetas con fundido de 9 s) y *Jungle Groove* (`dkc-05`). ffprobe lee los WAV como `pcm_f32le` y `pcm_s24le`. FluidSynth carga el SF2. 114 pruebas, también en el `check()` de makepkg. Paquete generado. | Instalar y abrir un paquete en un DAW. |
| 2026-12-23 | 0.11.0-1 | Interfaz en inglés: crate `spcdeck-i18n` sin dependencias (`tr`, `trf!`, `tk`, catálogo `en.json` con 958 frases), selector en **Preferencias › Idioma** (Español, English, Del sistema; cambia al instante), `SPCDECK_LANG`, ayuda de los comandos traducida al arrancar, paquete DAW, PDF y MusicXML en el idioma elegido. El historial de práctica se guarda en español. Capturas en inglés de las seis vistas y de Preferencias; interfaz de terminal revisada con `SPCDECK_SNAPSHOT`. 125 pruebas más 3 de la interfaz sin pantalla (`--include-ignored`); las nuevas vigilan el catálogo, el cambio de idioma en caliente y lanzan `spcdeck` con `SPCDECK_LANG=en`. Paquete generado. | Instalar y elegir English en Preferencias. |
| 2026-12-23 | 0.11.1-1 | A petición del usuario («no se ve bien eso en el PDF»), la partitura PDF pasa del gráfico de barras a una partitura grabada: módulo `score/engrave` con sistema de piano, espaciado por columnas según el contenido y la duración, barras inclinadas, ligaduras entre sistemas y páginas, alteraciones por compás en columnas, silencios, 8va/15ma/8vb/15mb automáticos y marcas de tempo y compás. Símbolos de Noto Music (OFL) como XObjects del PDF, en `music_glyphs.rs`. Revisado con Poppler a 110 y 300 ppp en *Battle Theme* (`ff6-105`, denso), *Schala's Theme* (`ct-306`, agudo) y *Kakariko Village* (`loz3-09`, ligaduras). 127 pruebas (nuevas: valores, alteraciones, barras y 8va). Paquete generado. | Instalar y exportar la partitura de una canción desde Academia. |
