# SPC Deck 0.7.0 · Guía rápida

## Actualizar en Arch Linux x86-64

Cierra SPC Deck y guarda tus proyectos. Desde la raíz del proyecto ejecuta

```bash
sudo pacman -U ./dist/spcdeck-0.7.0-1-x86_64.pkg.tar.zst
pacman -Qk spcdeck
spcdeck-gui --version
```

Vuelve a abrir **SPC Deck** desde el menú habitual o con `spcdeck-gui`. El ejecutable de terminal es `spcdeck`. Si abres el programa sin archivos ni sesión previa se carga la demo.

## Volver a la RAM del emulador

1. Entra en **Laboratorio → RAM del SPC**. Puedes recorrer los 64 KiB con la rueda, cambiar la dirección hexadecimal entre `0000` y `FFFF` o avanzar y retroceder 256 bytes con las flechas.
2. Pulsa **Ir a PC** para ver la dirección del contador de programa del SPC700 en ese instante. El PC en vivo se marca en amarillo y la selección usa el color del tema. Puedes pausar la reproducción para inspeccionar los bytes.
3. Pulsa el botón verde **Volver a RAM** para restaurar la dirección y el desplazamiento que tenías antes del primer salto. Funciona incluso si vuelves a pulsar **Ir a PC** o cambias a **Registros**. **Inicio** te lleva a `0000`.
4. Haz clic en un byte para seleccionarlo. Al pasar el puntero se muestran los valores hexadecimal, decimal y binario. La columna ASCII aparece cuando hay espacio. El visor es de solo lectura.

## Recorrido

| Vista | Qué puedes hacer |
| --- | --- |
| Reproductor | Ver qué toca cada canal, silenciarlo con M o aislarlo con S. Buscar en la biblioteca y ordenar por juego, autor o título. |
| Rollo | Ver la secuencia de las notas. La rueda ajusta el tiempo y Mayús más rueda ajusta la altura. |
| Estudio | Crear un arreglo, cambiar las notas, importar MIDI o ajustar instrumentos y automatizaciones. |
| Mezcla | Ajustar los ocho canales y ver el osciloscopio y el espectro debajo de los controles. |
| Academia | Practicar por manos, seguir los acordes y registrar ejercicios. |
| Laboratorio | Consultar los registros del SPC700 y del DSP, y recorrer la RAM desde una dirección hexadecimal. |

El engranaje de la cabecera abre las preferencias de salida, búfer y color de acento. Pulsa F11 para usar toda la pantalla. **Biblioteca** y **DSP** muestran u ocultan los laterales. En ventanas estrechas la aplicación da espacio a la vista central. Desplázate con la rueda para acceder a las opciones inferiores.

## Crear y guardar un arreglo

1. Elige **Abrir** y selecciona un SPC. En **Estudio**, espera a que termine el análisis y pulsa **Editar la canción actual**. Para empezar en blanco usa **Proyecto → Nuevo con instrumentos de demo**.
2. Elige un canal y haz doble clic en la rejilla para añadir notas. Arrastra una nota para moverla o su borde derecho para alargarla. Usa Ctrl+Z y Ctrl+Y para deshacer y rehacer.
3. **Importar MIDI** reemplaza las notas con las de un archivo estándar de tipo 0 o 1 con división PPQN. Se usan las muestras del banco abierto. Las notas que exceden las ocho voces simultáneas o carecen de instrumento compatible quedan fuera y se informa de cuántas se omitieron.
4. Para trasladar notas entre canciones, selecciónalas y pulsa **Copiar**. Abre el segundo arreglo y pulsa **Pegar**. El inicio de la vista fija la posición de destino. El sonido depende del banco de la canción receptora.
5. Abre **Instrumento** para corregir el timbre MIDI estimado, recodificar BRR, recortar por bloques, invertir la onda o ajustar el bucle. La sección ADSR incluye volumen, fundido, vibrato, deslizamiento y cambio de eco a mitad de la nota. Aplica los cambios al instrumento o a la selección.
6. **Escuchar edición** reproduce desde el inicio visible. **Original** vuelve al banco de partida. **Mezcla** afecta a la escucha y al audio exportado. **Fijar mezcla en las notas** incorpora nivel y panorama al arreglo y devuelve los controles a su posición inicial.
7. Pulsa **Ctrl+S** para guardar un `.spcdeck` autocontenido. Incluye banco, análisis, notas, mezcla y el Script700 si existe. Puedes abrirlo desde **Proyecto**, arrastrarlo a la ventana o pasarlo al ejecutable.

Cada ventana mantiene un borrador propio cuando hay cambios. El autoguardado se actualiza cada 12 segundos. Al reiniciar, elige **Recuperar**, **Descartar** o **Más tarde**. Puedes volver a la lista desde **Proyecto → Recuperar borradores**. Se ocultan las sesiones activas. Se admite el borrador único de la versión anterior. En Linux, la carpeta habitual es `$HOME/.local/state/spcdeck`. El límite del proyecto es 96 MiB.

## Mezcla e instrumentos

El proyecto conserva nivel y panorama por canal. **Fijar mezcla en las notas** los aplica una vez y restablece los controles. Si alguna nota alcanza los límites del SPC verás un aviso. En **Estudio**, Ctrl+Z restaura las notas y sus controles. Los volúmenes de las voces se redondean a enteros con signo de 8 bits, por lo que el nivel resultante puede variar ligeramente. **M** y **S** afectan a la escucha y a la mezcla de audio exportada, y las pistas individuales se exportan por separado.

Al recodificar una muestra BRR compartida por varios instrumentos detectados, el editor busca espacio para una copia independiente. Si falta espacio, cancela la operación. Cuando cambias el banco se conserva también el de partida en el proyecto nuevo. Al abrir proyectos antiguos, **Original** corresponde al banco que contenía el archivo.

Los cambios de ADSR, fundido, vibrato, deslizamiento y eco se generan desde el mismo arreglo en la escucha directa y el SPC reconstruido. El inicio y fin se redondean a una rejilla de 4 ms. Las actualizaciones de efectos se separan al menos 20 ms y se espacian más en notas largas. El SPC700 tarda algunos ciclos en escribir los registros. Los ataques y transiciones pueden variar ligeramente.

## Salida de audio

En **Preferencias** elige dispositivo y búfer, y pulsa **Aplicar salida**. Verás la frecuencia, el último tamaño de bloque recibido y su duración. Ese tiempo corresponde a un bloque, no a la latencia total del sistema. Si un tamaño fijo resulta incompatible, el programa intenta usar **Auto**. Si la nueva salida falla, conserva la anterior cuando esté disponible.

La versión 0.7.0 da un margen breve a las lecturas simultáneas de la interfaz antes de descartar audio. Mantiene el búfer elegido. **Preferencias** muestra cuatro contadores de la salida activa.

| Indicador | Qué significa |
| --- | --- |
| Recuperados | La interfaz estaba usando el reproductor y el bloque se pudo generar completo. |
| Omitidos | Se agotó el margen de espera y se envió silencio. |
| Fuera de plazo | Generar el bloque llevó más tiempo del que dura. |
| Errores | Avisos del controlador de audio. |

Si se oyen saltos, observa qué contador aumenta mientras reproduces el mismo tramo. Una cifra de recuperados por sí sola indica que se evitó perder audio. El margen es como máximo una cuarta parte del tiempo de un bloque, con un máximo de 3 ms. Si aumentan los bloques fuera de plazo, prueba **Auto** o el siguiente tamaño de búfer. Un bloque mayor puede aumentar el retardo al tocar el piano. Los contadores se reinician al cambiar de salida y no detectan todos los problemas externos al programa.

## Memoria y exportación

La barra de memoria compara los bytes necesarios con el mayor espacio contiguo libre tras reservar el programa, las muestras, el directorio y el eco. La reconstrucción reutiliza secuencias de comandos repetidas. Si el arreglo cabe, **Guardar SPC** genera una copia reproducible con un controlador nuevo y una rejilla de 4 ms. Pueden variar el timbre y los efectos continuos del juego.

Si aparece **No cabe en SPC**, guarda el proyecto y pulsa **Escuchar edición**. El ordenador puede enviar las instrucciones al DSP directamente y exportar el audio del arreglo completo dentro del límite de renderizado de 30 minutos. Para crear un SPC más corto, **Conservar vista** recorta al tramo visible y permite deshacer.

En la barra inferior selecciona qué versión quieres exportar.

| Fuente | Contenido |
| --- | --- |
| Proyecto actual | Incluye la última edición, aunque aún no hayas pulsado **Escuchar edición**. |
| Original | Usa el SPC de partida. |
| Última escucha | Conserva las notas y el banco de la última preescucha en esta sesión. Añade `_escucha` al nombre. |
| Pista actual | Se muestra cuando la pista en reproducción es ajena al proyecto. |

El aviso amarillo indica que hay cambios posteriores a la preescucha. Todas las salidas de audio usan la mezcla actual. El metrónomo y las teclas tocadas en vivo quedan fuera de la grabación. Los formatos comprimidos requieren `ffmpeg` en PATH y un destino libre. El menú **Partitura** permite elegir MusicXML o PDF. Se cuantizan las voces melódicas a semicorcheas en 4/4. El PDF es una guía de piano con barras de duración.

## Academia de piano

### Preparar el pasaje

1. Abre una canción y espera a que termine el análisis. Elige **Melodía**, **Izquierda**, **Derecha**, **Ambas** o un canal concreto. **Manos** abre el reparto por canal. Puedes corregir una sugerencia con **Izq.** o **Der.** y restaurar **Auto**. El reparto es por canal y se reinicia al cargar otra pista.
2. El programa usa la altura mediana de cada voz para que un cruce breve no cambie la mano asignada. Excluye la percusión. El signo **?** señala una estimación dudosa. Los acordes invertidos muestran la nota del bajo tras una barra, como **Do/Mi**. Los dedos del 1 al 5 sugieren una posición sencilla, desde el pulgar hasta el meñique.
3. Conecta un teclado MIDI, activa **Teclado del PC** o pulsa las teclas dibujadas. Con el PC, **Z** inicia la octava inferior y **Q** la siguiente. Los botones − y + desplazan la base. Al pausar manualmente o salir de Academia se sueltan las teclas que estuvieran sonando. Puedes tocar de nuevo mientras la canción está en pausa.
4. En **Esperar notas**, toca las notas indicadas para continuar. Espacio permite saltar el grupo pendiente. En **Ritmo**, la canción sigue y se mide la distancia entre la pulsación y el inicio de la nota. **Cualquier octava** permite tocar la misma nota en otro registro.

### Ejercicios

Cada ejercicio comienza en la posición actual y activa la repetición A–B.

| Nivel | Compases | Tempo inicial | Modo |
| --- | --- | --- | --- |
| Inicial | 2 | 50 % | Esperar notas |
| Intermedio | 4 | 75 % | Ritmo |
| Avanzado | 8 | 100 % | Ritmo |

La precisión divide los aciertos entre la suma de aciertos, errores y notas omitidas. El desvío medio se mide en milisegundos reales. El metrónomo acentúa el primer pulso al volver a A. Usa **Reiniciar** para empezar de cero en la posición actual.

### Partitura e historial

En **Ejercicios**, con los dos extremos de A–B marcados, elige **MusicXML** o **PDF** para guardar el tramo con las voces seleccionadas. Se incluyen los ataques que comienzan dentro del tramo, las repeticiones musicales y la transposición. El tempo de práctica ajusta la indicación de BPM. La rejilla de semicorcheas en 4/4 puede agrupar ataques muy cercanos. En el PDF, una flecha al principio de un renglón indica que debes mantener una nota anterior.

**Finalizar y registrar** guarda la puntuación, termina el ejercicio y restablece los ajustes de transporte anteriores. Al salir de Academia también se registra la práctica puntuada. Cambiar de mano, modo o tempo separa las sesiones. **Historial → Comparar** filtra condiciones equivalentes, incluida la misma canción, voces, mano, nivel, modo, tempo y tramo. La variación se indica en puntos porcentuales frente a la sesión anterior comparable. Se conservan hasta 100 entradas en el archivo local de práctica. Las entradas antiguas siguen visibles como texto.

## Compatibilidad y diagnóstico

- La biblioteca está dedicada a música de Super Nintendo. Lee ZIP directamente. Para 7z y RSN/RAR requiere un ejecutable `7z` con soporte para el formato.
- Los SPC sueltos buscan un fichero del mismo nombre con extensión `.700` o `.7se`, y después `65816.700` o `65816.7se`. El intérprete cubre una parte de [Script700](https://dgrfactory.jp/spcplay/script700.html), con puertos, esperas, operaciones, RAM y saltos. Los tiempos se redondean a la muestra del DSP. Las extensiones de datos y las inclusiones externas quedan fuera. Las instrucciones desconocidas producen un error con la línea afectada.
- Los iconos integrados usan Font Awesome Free 5.2.0 de Fonticons bajo SIL OFL 1.1. El programa se distribuye bajo GPL-3.0 o posterior.
