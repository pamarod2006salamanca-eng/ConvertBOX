# Notas de desarrollo

La app tuvo otro nombre hasta la 1.2.0. Al abrirse, pasa los datos de entonces a su carpeta actual, y al desinstalar borra los dos (`OLD`, en `src-tauri/src/uninstall.rs`). Es el único sitio donde tiene que seguir el identificador antiguo.

De momento solo se publica para macOS. El código intenta seguir siendo compatible con Windows, pero no se ha probado.

## Estructura

- `crates/core`: núcleo en Rust, sin interfaz. Detecta formatos, busca la ruta más barata, reparte los núcleos y ejecuta los motores.
- `src-tauri`: ventana, diálogos, historial y avisos.
- `ui`: pantallas en React.

Para añadir un motor: crear un archivo en `crates/core/src/engines`, implementar `Engine` y sumarlo a `engines::all()`. Sus formatos van en `formats.rs`, y el programa que necesite, en `locate.rs`. Si se descarga aparte, su dirección y su huella van en `packages.rs`. La interfaz se actualiza sola.

## Comandos

```bash
npm install
python3 scripts/motores/motores.py   # una vez: prepara los motores incluidos, unos 5 min
npm run tauri dev                    # desarrollo
npm run tauri build -- --bundles app # app de macOS
scripts/publica.sh 1.0.1 "Novedades" # publica una versión en GitHub
cargo run -p convertbox-core --example activar -- ytdlp pandoc libreoffice calibre # una vez, para las pruebas
cargo test                           # necesita todos los motores
cargo test --test motores -- --ignored                          # activar y quitar, descarga 800 MB
cargo test --test descargas -- --ignored                        # descargas reales
cargo test --test descargas_mas -- --ignored                    # 4K, listas y otras webs
cargo test --test ia -- --ignored                               # descarga real de un modelo
cargo run -p convertbox-core --example enlace -- URL             # qué se sabe de un enlace
```

Hacen falta Xcode y `brew install rustup node pkgconf`.

## Motores

- **Incluidos**: `scripts/motores/motores.py` los deja en `src-tauri/motores`, fuera de Git. Parte de los paquetes de Homebrew para macOS 15, con las versiones y huellas de `piezas.json`. FFmpeg, ImageMagick, Tesseract y MuPDF se compilan con lo que usa la app; el Tesseract de Homebrew, además, pide macOS 15.8. Se comprueba que nada apunte a este Mac ni pida un macOS más nuevo.
- **Ponerlos al día**: `motores.py --fijar` apunta las últimas versiones. Después hay que volver a prepararlos y pasar las pruebas.
- **Por activar** (`packages.rs`): se descargan de su web oficial con la huella comprobada, a la carpeta `motores` de los datos de la app. Se preparan aparte y solo se ponen en su sitio si el programa arranca. Para subir de versión se cambian dirección, huella y tamaños en `SOURCES`.
- **yt-dlp** se renueva solo, como mucho una vez por semana y después de una descarga.
- **YouTube sin Deno** (`scripts/motores/qjs.c`): yt-dlp necesita ejecutar JavaScript. Este programa de 70 líneas usa el motor de macOS y se presenta como QuickJS. Sin el permiso `allow-jit` de `qjs.plist` tarda cinco veces más.
- **Orden de búsqueda** (`locate.rs`): dentro de la app, en su carpeta de datos y en el sistema. Las pruebas usan `CONVERTBOX_MOTORES` y `CONVERTBOX_DATOS`, o `src-tauri/motores` y `target/datos`.
- **Todo dentro**: cachés, perfiles y temporales de los motores van a carpetas de la app. Si uno nuevo escribe fuera, desinstalar dejaría rastro.
- **Desinstalar** (`src-tauri/src/uninstall.rs`): una copia temporal del programa espera a que la app se cierre y borra una lista fija de rutas. Se prueba con otro identificador, nunca con la app instalada.

## Publicar una versión

`scripts/publica.sh` pone el número, compila, firma, sube el código y crea la versión en GitHub con el instalador y `latest.json`, que es lo que consulta la app. El texto de la página sale de `scripts/nota-version.md`.

- **Paquete para actualizar** (`.app.tar.gz`): va en la versión fija `actualizador`, para que no se confunda con el instalador. **No hay que borrarla**, ni tampoco `latest.json`: sin ellos la app no puede actualizarse.
- **Avisos de terceros**: `scripts/avisos.py` reúne en `AVISOS-DE-TERCEROS.txt` las licencias de lo que la app lleva dentro. Se rehace al publicar y viaja con la app (**Ajustes → Licencias**). Si una pieza nueva no trae su texto, se detiene: hay que añadirlo en `scripts/avisos`.
- **Código de los motores**: las licencias GPL y LGPL obligan a ofrecerlo. Va también en `actualizador`, en un archivo que solo se sube si han cambiado las piezas.
- **Clave de firma**: `~/.tauri/convertbox.key`. La app solo acepta actualizaciones firmadas con ella. No está en el repositorio y **hay que guardar una copia**: si se pierde, quien tenga la app deberá reinstalarla a mano.
- **Sin cuenta de desarrollador de Apple**: el paquete lleva una firma local. Por eso macOS avisa la primera vez que se abre tras descargarla, pero no en las actualizaciones.

## Decisiones medidas en un M3

- **Transcripción**, whisper.cpp con `large-v3-turbo-q5_0`: 0 % de error con voz sintética limpia y 4,3 % con ruido a 5 dB. Frente a MLX, con 232 s de audio en español:

  | Motor | Tiempo | Palabras erróneas |
  |---|---|---|
  | whisper.cpp (q5) | 40 s | 1,5 % |
  | MLX (q4) | 31 s | 2,2 % |

  MLX es 1,3 veces más rápido. Se había acordado añadirlo solo a partir de 1,5, así que no se incluye.
- **Quitar fondo**, BiRefNet lite en CPU: 10-20 s por imagen y resultado muy preciso. CoreML con GPU tarda 49 s y con el chip neuronal se bloquea al cargar. WebGPU tarda 9-10 s, pero falla si no se apartan 63 operaciones a mano y añade otra biblioteca. La función nativa de macOS (Vision) tarda menos de 0,1 s, aunque falla en casos difíciles: es el modo rápido.
- **Imágenes**, 100 fotos JPG de 12 Mpx reducidas a 2048 px. El motor propio es el más rápido:

  | Destino | Rust | libvips | ImageMagick |
  |---|---|---|---|
  | WebP | 10,9 s | 19,8 s | 34,9 s |
  | JPG | 5,5 s | 14,4 s | 28,1 s |

  libvips e ImageMagick, con 8 procesos a la vez. Se repite con `cargo run --release -p convertbox-core --example lote_imagenes`.

## Detalles que conviene no deshacer

- **Fuentes en LibreOffice** (`engines/fonts.rs`): con una fuente que no tiene, elige otra que dibuja «113 066» y deja «1130#66» al copiar el texto del PDF. Se sustituyen solo las que faltan.
- **CSV** (`engines/libreoffice.rs`): los códigos con ceros delante, los teléfonos y los decimales ambiguos se importan como texto. Si no, «01001» acaba en 1001 y «1234,567» en 1234567.
- **Red**: Pandoc descarga las imágenes enlazadas. Se le asigna un proxy inexistente para que nada salga del equipo.
- **App tapada** (`awake.rs`): macOS baja la prioridad de las apps ocultas y quitar un fondo pasaba de 15 a 39 s. Mientras hay trabajos se le pide que no lo haga ni duerma el equipo.
- **Memoria al quitar fondos** (`src-tauri/Info.plist`): macOS se guardaba unos 7 GB ya liberados. Con `MallocLargeCache=0` quedan 19 MB, sin perder velocidad. Con `tauri dev` no se aplica.
- **AVI y MPG a MKV** (`+genpts`): esos formatos no dicen cuándo se ve cada fotograma y, sin calcularlo, la copia falla. Pasa con casi todos los DivX.
- **FB2** pasa siempre por Calibre, porque Pandoc borra las tablas.
- **PDF a Word** usa Calibre: deja párrafos editables, pero pierde las tablas. LibreOffice conserva el aspecto con cajas de texto sueltas.
- **RAR en partes**: se elige la primera (`.part1.rar`, o `.rar` si las demás son `.r00`…) y las otras se buscan en su carpeta.
- **Menú y selectores en español**: el menú está en `src-tauri/src/menu.rs`; los selectores de macOS siguen a `CFBundleLocalizations`, en `Info.plist`.
- **Aviso al terminar**: solo sale si la ventana no está delante y ConvertBOX tiene permiso en Ajustes del Sistema → Notificaciones. Sin permiso, macOS lo guarda en el Centro de notificaciones sin mostrarlo.
- **Estimación del tamaño** (`Converter::estimate`): se mide, no se calcula. Las imágenes se convierten aparte, y del vídeo y el audio se prueban tres trozos de 4 s. En las pruebas sale entre 1,00 y 1,18 veces el tamaño real. De documentos y comprimidos no se dice nada.
- **Cristal sin coste** (`ui/src/styles.css`): el fondo es un degradado fijo ya difuso, y encima van capas translúcidas con bordes de luz. No se usa `backdrop-filter`, que obliga a desenfocar en cada fotograma, ni sombras en cada fila.
- **Panel**: Conversor, Editar, YouTube, Edición PDF e IA arriba; Historial, Motores y Ajustes abajo.
- **Seguir con…**: cada resultado se puede mandar a otra sección que lo admita (`ui/src/Next.tsx`).
- **Unir**: si todos los archivos son iguales por dentro se juntan sin recomprimir; si no, se adaptan al primero.
- **Velocidad**: cambia el ritmo sin cambiar el tono. Se pierden los subtítulos y los capítulos, que irían a destiempo.
- **Pegar**: el portapapeles solo se lee al pulsar ⌘V, y desde Rust, porque la ventana no ve la ruta de los archivos copiados.
- **Actualizaciones** (`src-tauri/src/update.rs`): no se instalan con trabajos en marcha ni si la app está abierta desde el disco del instalador, donde no se puede escribir.
- **Logo**: el original es `docs/icono.svg`. `src-tauri/icons/ConvertBOX.icon` es el que macOS 26 pinta con su efecto de cristal; `icon.icns`, el de las versiones anteriores.
- **Ajustes** (`src-tauri/src/settings.rs`): `ajustes.json`, junto al historial. Una carpeta que ya no existe se ignora al abrir.

## Descargas

`tools/download.rs` maneja yt-dlp. Solo admite enlaces `http` y `https`, y no usa cuentas, cookies ni la configuración de yt-dlp del equipo. Tampoco salta el DRM.

- **Cuando YouTube falla**, lo normal es que haya cambiado: se pone al día el motor desde la app.
- **Calidad**: H.264 si lo hay en esa resolución, que se abre en todas partes. Si no, AV1, que QuickTime solo abre desde el M3. Un panorámico «1440p» puede medir 1072 y no tener H.264, así que se mira cada vídeo, también los de una lista.
- **WebM, Ogg, AVI, WMV y MPEG** (Wikimedia, por ejemplo) se convierten a H.264: no caben en un MP4 o no se abren en el Mac.
- **Vista previa**: su información se guarda una hora y se reutiliza al descargar, lo que ahorra unos segundos.
- **Varios enlaces** (`ui/src/Batch.tsx`): se consultan y se descargan de tres en tres, para que YouTube no limite el equipo. Los repetidos se quitan solos y una lista de reproducción va en su propia subcarpeta.
- **Memoria**: la información de cada vídeo ocupa cerca de 1 MB; se suelta al terminar su descarga.
- **Subtítulos automáticos**: hay que pedir también los del autor (`--write-subs`). Si no, yt-dlp borra el archivo `.srt` después de incrustarlo.

## PDF

`tools/pdf.rs` reúne las herramientas y `engines/mupdf.rs` las conversiones entre PDF, imágenes y texto.

- **Contraseñas**: pasan a los motores en un archivo de la carpeta privada del trabajo, nunca como argumento, porque los argumentos los ve cualquier programa. No se guardan en el historial.
- **Restricciones del autor**: si un PDF se abre pero no permite cambios, se pide su contraseña de permisos. No se saltan.
- **Comprimir**: se prueba qpdf (sin pérdida) y Ghostscript, y se guarda el menor. Si no ahorra un 3 %, se avisa y no se crea nada. Los formularios no pasan por Ghostscript, que los estropea.
- **Umbral de Ghostscript** (`DownsampleThreshold=1.1`): de fábrica solo reduce las fotos que superan 1,5 veces la resolución del nivel. Una foto de 794 KB no bajaba nada; ahora queda en 120 KB.
- **OCR**: solo se leen las páginas sin texto. El texto se añade invisible encima, y el aspecto de la página no cambia. Las páginas torcidas o al revés se enderezan solo para leerlas: con 5 grados, Tesseract acertaba el 11 % de las palabras y ahora el 99 %.
- **Tareas en paralelo** (`mupdf::finish`): al cancelar hay que esperar a que paren todas. Si no, alguna escribe mientras se borra la carpeta temporal y quedan restos.
- **Firmas digitales**: cualquier cambio las invalida, y la pantalla lo avisa.

## Edición

`tools/edit` aplica los cambios siempre en el mismo orden: giro, espejo, encuadre y tamaño. `media.rs` se ocupa de vídeo y audio, `photo.rs` de las imágenes y `metadata.rs` de la limpieza sin recomprimir.

- **Copiar antes que recodificar**: girar un MP4 o MOV solo cambia una etiqueta. Recortar desde un fotograma completo, silenciar o igualar el volumen tampoco tocan la imagen.
- **Cortes al copiar**: se salta un segundo antes del fotograma completo y se descarta el resto a la salida. Solo con el salto de entrada, MKV y AVI empiezan en un fotograma anterior. Cuenta cuándo se decodifica el fotograma, no cuándo se ve; MKV no lo dice y se estima. Al final pueden sobrar unos pocos fotogramas (menos de 0,25 s en las pruebas).
- **Peso máximo**: el vídeo prueba primero por hardware y, si se pasa, x264 en dos pasadas con correcciones. El hardware se desvió un 44 % con poco margen (20 s de 1080p a 700 kbps). Siempre sale en MP4.
- **HDR**: se conserva en HEVC de 10 bits si el formato lo admite; si no, se adapta el color. También al convertir.
- **Volumen**: se lleva a −16 LUFS con una ganancia fija y un límite de picos de −1,5 dBTP.
- **Vista previa**: la ventana abre el archivo directamente y solo tiene permiso para los que se han abierto en Editar. Si no entiende el formato, enseña fotogramas sueltos y no se puede reproducir.

## IA

`tools/ai` reúne la transcripción (`transcribe.rs` y `subtitles.rs`), el recorte (`background.rs` y `vision.rs`) y la descarga de modelos (`models.rs`).

- **Modelos**: se bajan de Hugging Face al pulsar el botón, siempre de una versión fijada y con su huella SHA-256. Quedan en la carpeta `modelos` de los datos de la app. Una descarga interrumpida continúa donde se quedó.
- **Silencios**: Whisper se inventa frases («Thank you.») donde nadie habla. Por eso siempre pasa antes el detector de voz Silero.
- **Subtítulos**: se piden los tiempos palabra a palabra y los textos se reparten aquí, en dos líneas de unas 42 letras. El reparto de whisper.cpp deja palabras sueltas en pantalla.
- **Pista o imagen**: como pista no se toca el vídeo; AVI, WMV, FLV, MPG y TS pasan a MKV porque no guardan subtítulos. Fijos en la imagen, hay que recomprimir.
- **Un modelo a la vez**: llenan la gráfica y la memoria. El del fondo se reutiliza en un lote y se suelta al terminar; mientras trabaja usa unos 7,5 GB.
- **Límites**: puede fallar con ruido, música o voces a la vez, y no distingue quién habla.
- **Pruebas**: usan los modelos de la app, o los de la carpeta que diga `CONVERTBOX_MODELOS`.
