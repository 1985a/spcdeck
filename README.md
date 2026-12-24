# SPC Deck 0.11.1

[Historial de versiones](#historial-de-versiones) · [Funciones](#qué-incluye) · [Uso](#uso) · [Hoja de ruta hasta la 1.0](HOJA_DE_RUTA.md)

Reproductor de música de Super Nintendo (archivos `.spc`) para Linux de 64 bits, con
**interfaz gráfica moderna**, **interfaz de terminal** y **comandos para scripts**.
Está inspirado en [SNES SPC700 Player](https://github.com/dgrfactory/spcplay), pero
es una reescritura completa en Rust con un emulador propio del chip de sonido.

Además de reproducir, sirve para **aprender a tocar las canciones en el piano**: muestra
las notas cayendo sobre un teclado con nombres (Do Re Mi o C D E), un pentagrama con lo
que suena y lo que viene, y deja bajar el tempo sin cambiar el tono.

*English speakers: the whole program is also in English (Preferences › Language, or
`SPCDECK_LANG=en`). A summary in English is [at the end of this page](#in-english).*

![Reproductor: los ocho canales de Schala's Theme (Chrono Trigger) en sus teclados](docs/capturas/0.10/teclados.png)

## Historial de versiones

### 0.11.1 · Partitura PDF grabada

- La partitura **PDF** es ahora una partitura para piano de verdad, en lugar del gráfico de barras con nombres de notas, que en los pasajes rápidos se amontonaban hasta no leerse. Trae un sistema de dos pentagramas (clave de sol desde el Do central y de fa por debajo), cabezas de nota, plicas, barras de corchea y semicorchea con inclinación, puntillos, ligaduras de prolongación (también entre sistemas y páginas), sostenidos y becuadros que duran hasta la barra de compás, silencios, indicación de tempo y números de compás.
- Cada sistema reparte el espacio según lo que contiene: las alteraciones, los puntillos y las notas largas tienen sitio, y nada se pisa.
- Los pasajes muy agudos o muy graves se escriben una octava más cerca del pentagrama, con su marca **8va**, 15ma, 8vb o 15mb, para no llenarlos de líneas adicionales.
- Los símbolos musicales salen de la fuente libre Noto Music (licencia SIL OFL 1.1, en `crates/spc-tools/NOTO-MUSIC-LICENSE.txt`) y van dentro del PDF, que se ve igual en cualquier visor.

![Partitura PDF de Kakariko Village](docs/capturas/0.10/partitura-pdf.png)

### 0.11.0 · Interfaz en inglés

- Todo el programa está también en **inglés**: la interfaz gráfica, la de terminal, los mensajes de los comandos y su ayuda (`--help`), los errores, el paquete para DAW (guía `README.txt`, carpetas y nombres de archivo), la partitura PDF y MusicXML.
- Se elige en **Preferencias › Idioma**: Español (por defecto), English o *Del sistema*, que usa el idioma del escritorio si es español o inglés. El cambio se ve al instante, sin reiniciar. La terminal y los comandos usan el mismo ajuste; también se puede forzar con la variable `SPCDECK_LANG=en` (o `es`, `auto`).
- El texto sigue escrito en español en el código, y `crates/spcdeck-i18n/en.json` guarda la traducción de cada frase (958). Una prueba falla si alguna frase marcada no tiene traducción o si una traducción cambia los valores que se rellenan.
- El historial de práctica se sigue guardando en español, para comparar sesiones aunque se cambie de idioma; se traduce al mostrarlo.

![Preferencias › Idioma, en español y en inglés](docs/capturas/0.10/preferencias-idioma.png)

### 0.10.0 · Paquete para DAW

- Botón **DAW** en la barra de exportación (y `spcdeck daw` en la terminal). Crea una carpeta `<canción> (DAW)` con todo lo que necesita un técnico de sonido para trabajar la canción en cualquier DAW: Reaper, FL Studio, Ableton, Cubase, Logic, Bitwig, Studio One, Ardour, LMMS…
- **Audio**: una pista por canal **sin eco**, el **eco del SNES aparte** y la mezcla completa de referencia. Todas empiezan en 0 y duran lo mismo. Son la salida real del chip, sin el mezclador ni los efectos de SPC Deck y sin el filtro analógico de la consola. Van en WAV de 32 bits en coma flotante o 24 bits, a 32 kHz (sin convertir) o convertidas a 44,1, 48 o 96 kHz con un filtro sinc de alta calidad. Llevan marcadores de intro y de cada vuelta del bucle. Cuando la canción tiene bucle, no hay fundido final y la última vuelta se puede repetir sin cortes.
- Las pistas sin eco más el eco suman la mezcla, con una diferencia máxima de un paso de 16 bits por pista por el redondeo del chip. Donde el chip recortó la mezcla original porque las voces saturaron, las pistas por separado conservan la señal completa. La guía indica cuántas muestras fueron.
- **MIDI**: uno con las muestras originales (cada canal en su canal MIDI 1-8, con cambios de programa y la altura real de cada nota) y otro General MIDI. Los dos llevan el tempo y los marcadores, y están alineados con el audio.
- **Instrumentos**: banco **SoundFont (.sf2)** con todas las muestras, un archivo **SFZ** por muestra y los WAV con su bucle y nota raíz. La envolvente ADSR/GAIN del juego se traduce a la del sampler. El ruido del SNES va como un instrumento más.
- **Eco**: retardo, realimentación, volúmenes, filtro FIR y canales que lo usan, para recrearlo con plugins.
- `LEEME.txt` explica cómo montarlo en un DAW; `info.json` y `marcadores.csv` tienen los mismos datos para otros programas. Se incluye una copia del `.spc`.

### 0.9.8 · Sostenidos y bemoles visibles

- Los signos ♯, ♭ y ♮ salían como un recuadro vacío (por ejemplo, en «Tonalidad estimada · D♯ mayor» y en los acordes de **Academia**), porque las fuentes de la interfaz no los tenían. Ahora el programa incluye un subconjunto de DejaVu Sans con solo esos tres signos ([licencia](apps/spcdeck-gui/assets/MUSIC-SIGNS-LICENSE.txt)).

### 0.9.7 · Corregir intro, bucle y duración

- Botón **Corregir** (llave inglesa, junto a «Vaciar» en la lista). Analiza todas las canciones de la lista y, a las que les falta la intro, el bucle o la duración, les escribe lo que falta en las etiquetas ID666/xid6, medido por el análisis.
- Solo toca las incompletas. Si la canción ya trae una duración, se conserva exactamente: se calcula cuántas vueltas del bucle caben y lo que sobra queda como final.
- Si el bucle detectado no cuadra con la duración que trae el archivo (por ejemplo, un bucle de 1:46 en una canción de 0:19), la canción no se toca y el informe dice por qué.
- Antes de cambiar un archivo se guarda una copia del original en `~/.local/share/spcdeck/respaldos/<fecha>/`. El informe final tiene un botón **Deshacer**.
- Trabaja en segundo plano con todos los núcleos menos uno, con barra de progreso y botón **Detener**. Las canciones dentro de archivos comprimidos se saltan.

### 0.9.6 · Teclados que llegan a los graves

- Los teclados de los ocho canales (pestaña **Reproductor**) iban siempre de C1 a C8, así que las notas de la octava 0 o más graves no tenían tecla aunque sí aparecían en el rollo. Ahora el teclado se amplía por octavas enteras hasta la nota más grave y la más aguda de la canción. Por ejemplo, en *Killer Instinct* llega a C-1.
- El piano de **Academia** también puede bajar de C0.

### 0.9.5 · Icono nuevo

- Icono nuevo con el emblema de cuatro colores de la Super Nintendo y unas corcheas que indican que es un programa de música. Aparece en el menú de aplicaciones, en la ventana y en la barra superior del programa.

### 0.9.4 · Notas iluminadas en el editor

- En el **editor de notas**, mientras suena la edición, la canción original o la parte de un instrumento, las notas que están sonando brillan en el rollo. Su nombre se ilumina con el color del canal en la columna de la izquierda, como un teclado.
- Con **Escuchar su parte** solo se iluminan las notas de ese instrumento.

### 0.9.3 · Partes de instrumento que sí suenan y teclado iluminado

- **Escuchar su parte** empieza justo antes de la primera nota del instrumento a partir de la vista, y lleva la vista allí. Antes empezaba en la vista y, si el instrumento entraba más tarde (a veces al minuto), parecía que no sonaba.
- Las notas que el juego enciende y corta al instante (duración cero) ya no cuentan como parte. Los instrumentos que solo tienen notas así aparecen atenuados en la lista y explican por qué no se oyen. Se pueden seguir abriendo y tocando.
- La lista de instrumentos indica en qué momento empieza a sonar cada uno.
- En el teclado del instrumento, una barra de color marca cada nota que usa en la canción. Las teclas se encienden con el color del canal mientras suenan y al pulsarlas. Se indica el registro de la parte y cuántas notas quedan fuera de las dos octavas visibles.

### 0.9.2 · Tocar el instrumento desde su ventana

- La ventana de cada **instrumento** (Estudio → Editor de notas → lista de instrumentos) tiene una sección **Tocar**.
- **Escuchar su parte** hace sonar solo lo que toca ese instrumento en la canción, desde el inicio de la vista del editor. **Toda la edición** vuelve a todos los instrumentos.
- Un **teclado de dos octavas**, con flechas para cambiar de octava, toca el instrumento a cualquier altura con la envolvente y el volumen que estés ajustando, antes de aplicarlos.

### 0.9.1 · Editor de notas: seguir la música y oír los instrumentos

- **Seguir**: mientras suena la edición o la canción original, la vista del editor pasa de página sola para mostrar lo que está sonando. Si desplazas la vista a mano, deja de seguir durante unos segundos.
- **Oír notas**: al pulsar una nota, dibujarla, arrastrarla a otra altura o transponerla, suena con su instrumento real (la muestra BRR del juego con su envolvente), incluso con la canción en pausa.
- Cada instrumento de la lista inferior tiene un botón ▶ para escucharlo solo, y al elegir instrumento en **Dibujar** también suena.

### 0.9.0 · DSP preciso a nivel de reloj

- El chip de sonido (**S-DSP**) se emula ahora reloj a reloj, como el de bsnes, el emulador de SNES de referencia en precisión. Cada muestra se reparte en 32 pasos y el programa de sonido lee y escribe los registros en el momento exacto en que lo haría en la consola.
- En 271 pistas de 90 juegos el sonido es **idéntico muestra a muestra** al de la referencia con el DSP de bsnes.
- Se conservan todas las funciones: silenciar y solo, nivel por canal, las cuatro interpolaciones, las opciones para desactivar partes del DSP, cambio de tono y de tempo, notas para MIDI y Academia.
- Exportar y analizar tardan algo más, unas 1,5 veces lo que tardaban. La reproducción sigue sobrada: la emulación va 78 veces más rápido que el tiempo real.

### 0.8.1 · Compatibilidad del núcleo de sonido

- Los **temporizadores** del chip se leen en el ciclo exacto de cada instrucción. Algunas canciones podían desplazarse de golpe unos milisegundos porque el programa de sonido perdía un pulso. Por ejemplo, *Secret of Mana*, a partir del segundo 17 del tema de créditos.
- El registro **ENVX**, que indica el volumen de cada voz, se actualiza como en el chip. Los juegos que esperan a ese valor, como *Jurassic Park*, se sincronizan como en la consola.
- En una comparación con libgme de 271 pistas de 90 juegos, los tramos con diferencias claras bajaron de 93 a 48.

### 0.8.0 · Composición desde cero, MIDI y medición del audio

[Guía de la 0.8.0 y actualización en Arch Linux](docs/GUIA-0.8.0.md)

- **Proyecto** permite crear un arreglo vacío a partir de un SPC propio o de la demo. El banco se guarda dentro del proyecto. En **Dibujar** puedes elegir la muestra para las nuevas notas.
- **Importar MIDI** muestra el reparto de las ocho voces antes de sustituir el arreglo. Puedes asignar instrumentos por canal y golpes de percusión por tecla, fijar voces, dar prioridad y cambiar octavas. Cada omisión tiene un motivo y se puede deshacer la importación.
- **Copiar y pegar** conserva los intervalos de tiempo y ajusta la altura a la afinación del banco de destino. El editor avisa si alguna nota no es representable.
- La **estimación de BPM** contrasta el ritmo de las voces para reducir errores en canciones con arpegios rápidos. El velocímetro muestra el porcentaje de reproducción y permite restablecer velocidad y tempo al 100 %. **Preferencias** mide el ritmo de la salida de audio.

### 0.7.0 · Academia de piano y continuidad del audio

[Guía de la 0.7.0](docs/GUIA-0.7.0.md)

- Se corrigió una causa de **cortes de audio**. Cuando la interfaz consultaba el emulador, el reproductor podía sustituir un bloque de sonido por silencio. Ahora intenta recuperarlo. **Preferencias** muestra los bloques recuperados, omitidos o retrasados y los errores de salida.
- **Academia** permite corregir la mano asignada a cada canal, muestra inversiones de acordes y señala sugerencias inciertas. El teclado en pantalla se adapta a ventanas pequeñas.
- La **puntuación** distingue aciertos, errores y omisiones, incluso al repetir un tramo A–B. El historial compara sesiones de la misma canción con los mismos ajustes y conserva los registros anteriores.
- Al exportar **partituras** a PDF y MusicXML se respetan el tramo y las voces seleccionadas para el ejercicio.

### 0.6.0 · Mezcla, instrumentos BRR y navegación por la RAM

[Guía de la 0.6.0](docs/GUIA-0.6.0.md)

- En **Laboratorio**, el botón **Volver a RAM** recupera la dirección y el desplazamiento anteriores a **Ir a PC**, incluso tras varios saltos. **Inicio** lleva a la dirección `0000`.
- **Exportación** permite elegir el proyecto actual, el original o la última escucha. Un aviso identifica las ediciones posteriores a la preescucha.
- **Mezcla** conserva nivel y panorama al guardar y deshacer. Al fijar la mezcla, avisa de las notas que alcanzan el límite del SPC.
- **Instrumentos** separa las muestras BRR compartidas que detecta antes de modificarlas y conserva el banco original.
- **Proyectos** ofrece recuperación independiente por ventana. **Preferencias** muestra el tamaño real del último bloque de audio y los errores de salida.

### 0.5.0 · Proyectos, composición y Academia

[Guía de la 0.5.0](docs/GUIA-0.5.0.md)

- **Estudio** incorporó proyectos `.spcdeck` con autoguardado y recuperación. Se añadió la opción de copiar notas entre canciones, empezar en blanco con los instrumentos de la demo e importar MIDI de tipo 0 y 1.
- El **medidor de memoria** muestra si el arreglo cabe en los 64 KiB del SPC. Cuando supera ese límite, se puede escuchar directamente desde el proyecto.
- **Mezcla** incorporó controles de nivel y panorama para ocho canales, un osciloscopio y un analizador de espectro. El editor de instrumentos permitió ajustar las envolventes y la ganancia, recortar muestras BRR y editar sus bucles.
- **Academia** incorporó el piano con sonido, las indicaciones de manos, acordes y digitación, el metrónomo, los ejercicios con historial y la exportación a PDF y MusicXML.
- La **interfaz** se organizó en seis vistas con iconos, paneles plegables y pantalla completa. La biblioteca permite ordenar por juego, autor o título. Laboratorio da acceso a los registros y la RAM del emulador.
- El **reproductor** mejoró la detección de bucles y empezó a procesar los saltos de posición en segundo plano. Se añadió soporte para RSN y 7z mediante 7-Zip y exportación a FLAC y OGG mediante FFmpeg.

### 0.4.2 · Reproducción en segundo plano

La lista pasó a avanzar a la siguiente canción y a responder a los controles multimedia aunque la ventana estuviera minimizada o en otro escritorio.

### 0.4.1 · Títulos largos

El título y los datos de la canción empezaron a desplazarse dentro de un espacio fijo. Así se pueden leer los nombres largos sin que se muevan los botones de reproducción.

### 0.4.0 · Práctica interactiva y exportación a Impulse Tracker

- Los modos **Esperar notas** y **Ritmo** permitieron practicar con un teclado MIDI, el teclado del PC o el ratón y consultar aciertos, precisión y rachas.
- La exportación a Impulse Tracker (`.it`) incorporó las muestras originales, sus envolventes, los patrones y el bucle de la canción.
- Se integraron las teclas multimedia y los controles del escritorio mediante MPRIS.

### 0.3.0 · Identificación de instrumentos y listas grandes

SPC Deck empezó a estimar qué instrumento suena en cada canal y a marcar con `?` las identificaciones dudosas. La exportación a General MIDI aprovechó esas estimaciones para elegir instrumentos y piezas de batería. En listas grandes, los títulos empezaron a cargarse en segundo plano dando prioridad a las canciones visibles.

### 0.2.0 · Editor de notas y etiquetas

- El rollo de piano incorporó zoom y herramientas para crear, mover, alargar, duplicar y transponer notas. Se añadió la opción de deshacer cambios y guardar el arreglo como un SPC nuevo.
- Se habilitó el reemplazo de instrumentos con muestras WAV, el recorte de la introducción y la edición de etiquetas ID666 y xid6.

### 0.1.2 · Recuperación de la sesión y análisis progresivo

Al abrir sin archivos, el reproductor recuperaba la lista, la canción y la posición en pausa. Las notas empezaron a aparecer mientras continuaba el análisis en segundo plano. Se añadió una caché de resultados y se ajustó la escala de volumen de 0 a 100 %.

### 0.1.1 · Controles de reproducción y sonido de la consola

Se separaron la reproducción aleatoria y la repetición de una pista o de toda la lista. Se añadieron el silencio general, el ajuste de volumen con la rueda y el botón **Valores de SNES real** para recuperar la interpolación gaussiana y el filtro de la consola.

### 0.1.0 · Reproductor y modo Aprender

- La primera versión incluía emulación del SPC700 y del S-DSP, interfaz gráfica, terminal y comandos para reproducir archivos SPC, carpetas y ZIP. Permitía aislar canales, detectar bucles y consultar los registros del emulador.
- El modo **Aprender** mostraba notas en un teclado, un pentagrama y un rollo de piano. Se podía reducir el tempo sin cambiar el tono.
- Se podía exportar la canción a MIDI y WAV, separar las pistas por canal y convertir las muestras BRR a WAV.

## Capturas

**Mezcla** · *Simian Segue* (Donkey Kong Country), con nivel, panorama y espectro de cada canal.

![Mezcla de ocho canales](docs/capturas/0.10/mezcla.png)

**Rollo** · *Title* (Super Mario World), las notas de cada canal en su color.

![Rollo de piano](docs/capturas/0.10/rollo.png)

**Estudio** · *Seal of Seven Maidens* (The Legend of Zelda: A Link to the Past), en el editor de notas.

![Editor de notas](docs/capturas/0.10/editor.png)

**Academia** · *Opening Theme* (Final Fantasy VI), notas que caen sobre el piano y pentagrama.

![Academia de piano](docs/capturas/0.10/academia.png)

**Laboratorio** · *The Second Truth From the Left* (Secret of Mana), con la RAM del SPC700.

![Laboratorio: RAM del SPC](docs/capturas/0.10/laboratorio.png)

![Vista previa de la importación MIDI](docs/capturas/gui-midi.png)

![Práctica de piano](docs/capturas/gui-practica.png)

![Laboratorio después de Ir a PC](docs/capturas/gui-ram-pc.png)

![Mezcla](docs/capturas/gui-mezcla.png)

## Qué incluye

**Reproducción (lo del reproductor original)**
- Emulación del SPC700 y del S-DSP: BRR, envolventes ADSR/GAIN, ruido, modulación de tono, eco con FIR de 8 taps.
- Interpolación lineal, cúbica, gaussiana (exacta al hardware) y sinc de 8 puntos.
- Silenciar canales y escuchar un canal solo.
- Tono de −6 a +6 semitonos y velocidad 1–800 %.
- Volumen de 0 a 100 % en escala de volumen percibido (100 % = nivel normal de la consola), con botón para silenciar y rueda del ratón.
- Búsqueda en segundo plano con cancelación de solicitudes anteriores.
- Refuerzo de graves, filtro paso bajo como el de la consola, invertir estéreo.
- **Por defecto suena como una SNES real**: interpolación gaussiana, filtro analógico de la
  consola activado, DSP completo y sin efectos. El botón "Valores de SNES real" (tecla `H`
  en la terminal) vuelve a eso.
- Forzar desactivar surround, eco, FIR, modulación de tono, envolvente y ruido.
- Etiquetas ID666 (texto y binario) y xid6.
- Aleatorio (cada canción una vez por vuelta) y repetir: no, toda la lista o una pista; repetición A–B.
- Estimación de BPM por intervalos entre notas. El velocímetro muestra el efecto combinado de velocidad y tempo.
- Visor de registros del DSP y del SPC700.
- Grabación a WAV desde la interfaz o la terminal.
- Depurador en la terminal: punto de ruptura, trucos de registros DSP y escritura a puertos.
- Archivos sueltos, carpetas, `.zip`, `.rsn`, `.rar` y `.7z`.

**Edición y práctica**
- Para empezar desde cero, usa **Proyecto → Nuevo con banco de un SPC…**. En **Estudio** elige una muestra en **Dibujar** o pulsa **Importar MIDI…** para revisar los canales, la percusión y las voces antes de aceptar. Se admiten MIDI de tipo 0 y 1 con división PPQN.
- **Editor de notas** (pestaña *Estudio*): las notas de la canción en un rollo de piano
  donde puedes moverlas, alargarlas, borrarlas, añadir nuevas, transponer, duplicar,
  quitar canales y ajustar eco y volumen, con deshacer/rehacer. Se guarda como un
  **.spc nuevo** que suena con los instrumentos del propio juego en cualquier
  reproductor (ver «Cómo funciona la edición»).
- **Ediciones al SPC original** (botón *Editar SPC*): reemplazar un instrumento por un
  WAV tuyo (se afina solo para que la canción no desafine) y guardar desde un punto
  (recortar la intro).
- **Editor de etiquetas ID666/xid6** (botón *Editar ID666*): título, juego, artista,
  duración, intro y bucle… sin tocar ni un byte de la música.
- **Notas en cualquier posición**: el rollo de piano y la vista Academia se alimentan
  de una copia del chip que va unos segundos por delante, así que funcionan en bucle
  infinito, después de la duración ID666 y en canciones de cualquier largo.
- **Zoom en el rollo de piano**: rueda (tiempo), Shift+rueda (tono), arrastrar para
  subir/bajar, botones − / + / Ajustar. En la terminal, `z` / `Z`.
- **Recuerda la sesión**: al abrir sin archivos vuelve la lista, la canción y el punto
  donde ibas (en pausa). Se guarda en `~/.local/state/spcdeck/session.json`.
- **Análisis instantáneo**: las notas aparecen en milisegundos mientras el análisis sigue;
  el resultado se guarda en `~/.cache/spcdeck/analysis/`, así que reabrir una canción no
  recalcula nada, y la siguiente canción de la lista se analiza mientras escuchas la actual.
- **Detección automática del bucle**: intro + bucle se calculan solos, así que puedes
  pedir **N vueltas** antes del fundido o **bucle infinito**.
- **Modo Aprender**: notas cayendo hacia un teclado con nombres, pentagrama (clave de
  sol y de fa) con las notas actuales y las siguientes, y lista de "siguientes notas"
  del canal que elijas (o de la melodía, que detecta solo).
- **Tempo de práctica**: baja la canción al 50 % o 75 % **sin cambiar el tono**.
- **Practicar con teclado MIDI** (pestaña *Academia*, o `k` en la terminal):
  - **Esperar notas**: la canción se detiene en cada nota de la voz que practicas
    (el canal elegido o la melodía) hasta que la tocas, acordes incluidos.
    `Espacio` salta la nota.
  - **Ritmo**: la canción sigue; cada nota cuenta si la tocas a tiempo (±0,2 s) y
    se mide cuánto te adelantas o atrasas.
  - Puntuación: aciertos, fallos, precisión, racha. Opciones: *cualquier octava*
    (para teclados pequeños) y *esa voz la toco yo* (silencia el canal que practicas).
  - El teclado USB se detecta solo al conectarlo. Sin teclado MIDI se puede usar el
    **teclado del PC** (Z S X D C… y Q 2 W 3 E…, como en los trackers) o el ratón.
- **Afinación automática de samples**: mide la frecuencia de cada instrumento para
  nombrar bien las notas; si un driver usa una afinación rara, se corrige por sample.
- **Identificación de instrumentos** (estimada): cada sample se clasifica como piano,
  guitarra, arpa/marimba, campanas, órgano, cuerdas, coro, metales, flauta, clarinete,
  oboe, sintetizador, bajo, o batería (bombo, caja, tom, hi-hat, platillo). Se mide la
  envolvente (ADSR/GAIN), el contenido armónico del sonido, el registro en que se toca
  y el ruido. Un `?` indica que no es seguro. Se ve en los canales, en el editor, en
  *Instrumentos y afinación*, en `spcdeck info` y se usa al exportar a MIDI.
- **Listas enormes**: con 10 000+ canciones la lista aparece al instante; los títulos
  se leen en segundo plano, primero los que están a la vista.
- **Rollo de piano** en vivo con los 8 canales.
- **Exportar a formatos editables**:
  - **MIDI (.mid)**: una pista por canal con el instrumento General MIDI estimado,
    tempo detectado, percusión en el canal 10 con la pieza de batería que corresponde.
    Se abre en MuseScore, LMMS, Reaper, Ardour, Rosegarden…
  - **Tracker Impulse (.it)**: los samples originales, un instrumento por sample
    con su envolvente ADSR, las notas en patrones y el bucle de la canción como salto
    en la lista de órdenes. Se abre y se edita en OpenMPT, Schism Tracker o
    MilkyTracker. (El eco y los efectos de tono del driver no se exportan.)
  - **Pistas por canal (WAV)** para mezclar en un DAW.
  - **Paquete para DAW**: pistas sin eco, eco aparte, mezcla, MIDI, SoundFont, SFZ,
    marcadores del bucle y una guía (ver la 0.10.0 en el historial).
  - **Samples BRR → WAV** con punto de bucle y nota raíz (para samplers y trackers).
- **Teclas multimedia y MPRIS**: play/pausa, siguiente, anterior, posición y
  volumen desde las teclas del teclado, `playerctl`, el módulo `mpris` de Waybar o
  los controles del escritorio, con título, juego y compositor.
- Canción de demostración incluida, para probar sin archivos.

## Compilar en Arch Linux

```bash
sudo pacman -S --needed rust alsa-lib pkgconf libxkbcommon
# Desde la raíz del proyecto
cargo build --release --locked --workspace
```

Quedan dos programas en `target/release/`:

| Programa | Qué es |
| --- | --- |
| `spcdeck` | Interfaz de terminal y comandos |
| `spcdeck-gui` | Interfaz gráfica (X11 y Wayland) |

El engranaje permite elegir una salida de audio y el tamaño del búfer.
Hay un `PKGBUILD` en `packaging/arch/` para instalarlo como paquete; compila con
`-C target-cpu=native`, o sea, optimizado para el procesador de tu PC.

## Uso

### Interfaz gráfica

```bash
spcdeck-gui ~/Música/SPC/            # carpeta, SPC, proyecto o archivo comprimido
```

También puedes arrastrar archivos a la ventana. Junto a los botones de reproducción están
aleatorio, repetir y el volumen (con botón para silenciar y rueda del ratón). Teclas:
espacio (play/pausa), ← → (±5 s), 1–8 (silenciar canal), Tab (cambiar vista).

### Interfaz de terminal

```bash
spcdeck ~/Música/SPC/zelda.zip
```

![Interfaz de terminal](docs/capturas/tui-canales.png)

| Tecla | Acción |
| --- | --- |
| `Espacio` | reproducir / pausa |
| `← →` | retroceder / avanzar 5 s |
| `↑ ↓` `Enter` | moverse en la lista / reproducir |
| `n` `p` `s` | siguiente / anterior / detener |
| `1`–`8` | silenciar canal |
| `F1`–`F8`, `0` | solo de un canal / quitar silencios |
| `i` | interpolación |
| `+` `-` | tono |
| `[` `]` | velocidad (cambia el tono) |
| `{` `}` | tempo sin cambiar el tono |
| `v` `V` | volumen |
| `l` `L` | una vuelta más / menos del bucle |
| `b` | bucle infinito |
| `a` `x` | marcar A, luego B / quitar A–B |
| `r` | repetir: no, toda la lista, una pista |
| `S` | aleatorio |
| `H` | volver a los valores de SNES real |
| `Tab` | vista: canales, rollo, aprender, registros |
| `,` `.` | (aprender) elegir canal |
| `N` | notación Do-Re-Mi / C-D-E |
| `z` `Z` | rollo de piano: acercar / alejar |
| `B` `P` `R` | graves, paso bajo, invertir estéreo |
| `E` `F` `U` `M` `Y` `X` | desactivar eco, FIR, surround, pmod, ruido, envolvente |
| `e` | exportar |
| `?` | ayuda |

![Modo aprender en la terminal](docs/capturas/tui-aprender.png)

### Comandos

```bash
# Reproducir sin interfaz, 3 vueltas, tempo de práctica al 75 %, volumen 60
spcdeck play cancion.spc --loops 3 --tempo 75 --volume 60

# Bucle infinito con interpolación sinc y el canal 8 silenciado
spcdeck play cancion.spc --infinite --interp sinc --mute 8

# Grabar a WAV (48 kHz) más una pista por canal
spcdeck render *.spc -o wav/ --loops 2 --stems

# Paquete para DAW: pistas por canal sin eco, eco, mezcla, MIDI, SF2, SFZ y guía
spcdeck daw cancion.spc -o estudio/ --rate 48000 --bits 32 --loops 2

# Exportar MIDI editable y los samples
spcdeck export cancion.spc --midi --it --samples --pdf --musicxml -o proyecto/
spcdeck render cancion.spc -o mezcla.flac
spcdeck render cancion.spc -o mezcla.ogg

# Etiquetas, bucle, BPM, afinación de samples y primeras notas
spcdeck info cancion.spc --notes

# Depurador: parar en $0A3F, forzar KOFF=00, escribir 14 en el puerto 0
spcdeck debug cancion.spc --break 0A3F --dsp-cheat 5C=00 --port 0=14

# Ver o cambiar etiquetas ID666; --detect-loop pone intro y bucle medidos
spcdeck tags cancion.spc --title "Tema del castillo" --artist "Compositor" --detect-loop

# Reemplazar el instrumento 03 por un WAV (afinado automáticamente)
spcdeck edit replace-sample cancion.spc --srcn 03 --wav piano.wav -o nueva.spc

# Quitar la intro: la canción empieza en el segundo 12,5
spcdeck edit trim cancion.spc --from 12.5 -o sin_intro.spc

# Reescribir sin los canales 3 y 8 y un tono más arriba
spcdeck edit rebuild cancion.spc --drop 3,8 --transpose 1 -o version.spc

# Guardar la canción de demostración
spcdeck demo -o demo.spc
```

Las preferencias (notación, interpolación, vueltas, volumen, carpetas) se guardan en
`~/.config/spcdeck/config.toml`.

## Editor de notas

Usa **Proyecto → Guardar** para conservar el banco, las notas y la mezcla en un `.spcdeck`. **Guardar SPC** crea una versión para otros reproductores si hay espacio en la memoria de la consola. **Escuchar edición** admite también arreglos que exceden ese límite.

![Instrumento](docs/capturas/gui-instrumento.png)

![Editor de notas](docs/capturas/gui-editor.png)

| Acción | Cómo |
| --- | --- |
| Seleccionar | clic; Ctrl/Shift+clic para añadir; arrastrar en vacío para un rectángulo; Ctrl+A |
| Mover | arrastrar la nota (tiempo y tono); flechas ← → por rejilla |
| Alargar / acortar | arrastrar el borde derecho |
| Transponer | flechas ↑ ↓ (Shift: octava) o botones |
| Nueva nota | Elige la muestra en **Dibujar** y haz doble clic en un espacio vacío |
| Borrar / duplicar | Supr / Ctrl+D |
| Deshacer / rehacer | Ctrl+Z / Ctrl+Y |
| Desplazar / zoom | rueda / Ctrl+rueda; Shift+rueda para el tono |

### Cómo funciona la edición

Dentro de un SPC las notas están en el formato propio de cada juego, así que no se
pueden editar en el lugar. SPC Deck toma las notas detectadas, deja en la memoria los
instrumentos del juego (samples BRR y su directorio) y reemplaza el programa musical
del juego por uno propio, pequeño, que reproduce una lista de escrituras a los
registros del DSP con una rejilla de 4 ms. El resultado es un .spc estándar.

Lo que se conserva por nota: canal, instrumento, tono, volumen, envolvente (ADSR/GAIN),
eco y ruido. La reconstrucción omite algunos efectos continuos del juego (vibrato, deslizamientos finos, cambios de volumen dentro de una nota); los
deslizamientos grandes se guardan como cambios de tono. Un canal del SPC toca una nota
a la vez: si dos notas del mismo canal se solapan, la segunda corta a la primera.

## Estructura

```
crates/spc-core        Emulador: CPU SPC700, S-DSP, formato SPC/ID666/xid6, BRR (sin dependencias)
crates/spc-tools       Análisis (notas, afinación, bucle, BPM), MIDI/WAV, editor (arrange, edit)
crates/spcdeck-engine  Reproductor, bucles, caché de búsqueda, efectos, lista, audio, exportación
apps/spcdeck           Terminal (ratatui) y comandos (clap)
apps/spcdeck-gui       Interfaz gráfica (egui)
```

## Verificación

```bash
cargo test --locked --workspace
python3 scripts/comparar.py cancion.spc --segundos 4
```

Para comprobar el DSP muestra a muestra hay una referencia con la CPU de libgme y el `SPC_DSP` preciso de bsnes. Se compila con `scripts/referencia/preparar.sh RUTA_LIBGME RUTA_BSNES` y se usa con `python3 scripts/corpus.py CARPETA --referencia target/referencia/spcref`. En 271 pistas de 90 juegos la salida es idéntica.

La comparación independiente necesita Python 3, NumPy y libgme. Mide la correlación del PCM estéreo sin procesar a 32 kHz, busca un desfase de hasta 64 muestras y muestra el error RMS. La opción `--minimo` devuelve un código de error si cae la correlación. El ejemplo `oracle_compare.rs` conserva la interfaz para pruebas con un oráculo externo de CPU.

En cinco pistas locales, la correlación durante los primeros cuatro segundos varió entre 0,924 y 0,998. En la demostración fue 0,999999 con cuatro muestras de desfase. La correlación mide la similitud de la forma de onda y puede ser alta aunque los niveles difieran.

## Límites y trabajo pendiente

- Compatibilidad completa con Script700, desensamblado de SPC700 y sincronización opcional de envolventes.
- El editor de notas interactivo pertenece a la interfaz gráfica. La terminal ofrece las operaciones del subcomando `edit`.
- El paquete de Windows se prepara con `packaging/windows.ps1` o el flujo manual de GitHub Actions. Falta validarlo en Windows x64.

## In English

SPC Deck is a Super Nintendo music player (`.spc` files) for 64-bit Linux, written
in Rust with its own emulation of the sound chip, sample-exact against bsnes's
`SPC_DSP`. It has a modern graphical interface, a terminal interface and commands
for scripts.

![SPC Deck in English: the Studio note editor](docs/capturas/0.10/editor-en.png)

* **Player**: playlists of SPC files, folders, ZIP, RSN and 7z; library by game,
  author or title; loop detection, A–B repeat, eight channels with mute and solo,
  real SNES settings or extras (bass boost, interpolation, pitch, speed, tempo).
* **Studio**: edit the song's notes on a piano roll and save a new `.spc` that
  plays with the game's own instruments; replace instruments with a WAV, change
  their envelopes, import MIDI.
* **Academy**: learn to play the songs on the piano, with falling notes, a staff,
  suggested fingering, a metronome and practice with a MIDI keyboard.
* **Export**: WAV, FLAC, OGG, one WAV per channel, MIDI, Impulse Tracker, BRR
  samples, MusicXML, an engraved piano score in PDF and a **DAW package** (dry stems, the echo apart,
  MIDI, SoundFont and SFZ banks, loop markers and a guide).
* **Lab**: the SPC700's RAM and the DSP registers, live.

Choose **Preferences › Language › English** to use it in English (it changes at
once and is kept), or start it with `SPCDECK_LANG=en`. The terminal interface and
the commands follow the same setting; try `spcdeck --help`. To build it on Arch
Linux: `cd packaging/arch && makepkg -si`. Licensed under the GNU GPL v3.0 or later.

## Licencia

GPL-3.0 o posterior (ver `LICENSE`). El DSP (`crates/spc-core/src/dsp.rs`) es una traducción del `SPC_DSP` de snes_spc 0.9.0, © 2007 Shay Green, publicado bajo LGPL 2.1 o posterior. Esa licencia permite incluirlo en un programa GPL-3.0 y el archivo conserva el aviso de copyright. La tabla gaussiana es el contenido de la ROM del hardware. La fuente Font Awesome Free 5.2.0 de Fonticons se distribuye bajo SIL OFL 1.1. Consulta [la licencia de la fuente](apps/spcdeck-gui/assets/FONT-LICENSE.txt).
