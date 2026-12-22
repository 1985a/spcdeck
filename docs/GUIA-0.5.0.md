# SPC Deck 0.5.0 · Guía rápida

## Abrir en Linux x86-64

Desde la carpeta compilada, abre `target/release/spcdeck-gui` o ejecuta el siguiente comando.

```bash
./target/release/spcdeck-gui
```

La aplicación ofrece una demostración si no hay pistas ni una sesión previa. Admite X11 o Wayland, OpenGL y audio ALSA. Los diálogos de archivos usan el portal de escritorio. Con `--no-audio` puedes revisar la interfaz sin salida de sonido.

El archivo `.tar.gz` contiene una carpeta con el lanzador `AppRun` y ambos ejecutables en `usr/bin`. La AppImage de tipo 2 usa un lanzador propio que extrae el contenido en un directorio temporal privado con `unsquashfs` del paquete `squashfs-tools`. Requiere permiso de ejecución en el directorio temporal. Ambas distribuciones usan las bibliotecas del sistema y se compilaron en Arch Linux x86-64.

```bash
./dist/SPC-Deck-0.5.0-x86_64.AppImage
./dist/SPC-Deck-0.5.0-x86_64.AppImage --cli --help
```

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
6. **Escuchar edición** reproduce desde el inicio visible. **Original** vuelve al banco de partida. **Mezcla** afecta a la escucha y al audio exportado. **Fijar mezcla en las notas del proyecto** incorpora nivel y panorama al arreglo y devuelve los controles a su posición inicial.
7. Pulsa **Ctrl+S** para guardar un `.spcdeck` autocontenido. Incluye banco, análisis, notas, mezcla y el Script700 si existe. Puedes abrirlo desde **Proyecto**, arrastrarlo a la ventana o pasarlo al ejecutable.

El autoguardado escribe un borrador cada 12 segundos mientras hay cambios. Si se interrumpe la sesión, al iniciar podrás recuperarlo o descartarlo. En Linux se conserva normalmente en `~/.local/state/spcdeck/autoguardado.spcdeck`. Hay un único borrador por perfil, por lo que conviene guardar cada proyecto antes de abrir otra instancia. El formato admite hasta 96 MiB por archivo.

## Memoria y exportación

La barra de memoria compara los bytes necesarios con el mayor espacio contiguo libre tras reservar el programa, las muestras, el directorio y el eco. La reconstrucción reutiliza secuencias de comandos repetidas. Si el arreglo cabe, **Guardar SPC** genera una copia reproducible con un controlador nuevo y una rejilla de 4 ms. Pueden variar el timbre y los efectos continuos del juego.

Si aparece **No cabe en SPC**, guarda el proyecto y pulsa **Escuchar edición**. El ordenador puede enviar las instrucciones al DSP directamente y exportar el audio del arreglo completo dentro del límite de renderizado de 30 minutos. Para crear un SPC más corto, **Conservar vista** recorta al tramo visible y permite deshacer.

La barra inferior exporta la pista que está cargada en el reproductor. Para exportar una edición, vuelve a pulsar **Escuchar edición** después del último cambio. El metrónomo y las teclas tocadas en vivo quedan fuera de la grabación. Los formatos comprimidos requieren `ffmpeg` en PATH y un destino libre. El menú **Partitura** permite elegir MusicXML o PDF. Se cuantizan las voces melódicas a semicorcheas en 4/4. El PDF es una guía de piano con barras de duración.

## Práctica

Usa **Academia** con un teclado MIDI, el teclado del PC o el ratón. La escucha de piano funciona incluso con el transporte en pausa. Elige melodía, mano izquierda, derecha o ambas. La tonalidad, el acorde, las manos y los dedos son sugerencias calculadas a partir de las notas. Los ejercicios inicial, intermedio y avanzado trabajan 2, 4 y 8 compases a distintas velocidades. **Finalizar y registrar** conserva el resultado en el historial local de hasta 100 sesiones puntuadas.

## Compatibilidad y diagnóstico

- La biblioteca está dedicada a música de Super Nintendo. Lee ZIP directamente. Para 7z y RSN/RAR requiere un ejecutable `7z` con soporte para el formato.
- Los SPC sueltos buscan un fichero del mismo nombre con extensión `.700` o `.7se`, y después `65816.700` o `65816.7se`. El intérprete cubre una parte de [Script700](https://dgrfactory.jp/spcplay/script700.html), con puertos, esperas, operaciones, RAM y saltos. Los tiempos se redondean a la muestra del DSP. Las extensiones de datos y las inclusiones externas quedan fuera. Las instrucciones desconocidas producen un error con la línea afectada.
- En el código fuente, `packaging/linux/build.sh` genera ambos paquetes Linux con Rust, Python 3, binutils y squashfs-tools. `packaging/windows.ps1` prepara la compilación Windows x64 con MSVC sin MPRIS. La compilación Windows sigue pendiente de validación.
- Los iconos integrados usan Font Awesome Free 5.2.0 de Fonticons bajo SIL OFL 1.1. El programa se distribuye bajo GPL-3.0 o posterior.
