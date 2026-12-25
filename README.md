<p align="center"><img src="docs/icono.svg" width="120" alt=""></p>
<h1 align="center">ConvertBOX</h1>
<p align="center">Convierte archivos, descarga vídeos, edita PDF y usa IA, todo en tu Mac.</p>
<p align="center"><a href="https://github.com/pamarod2006salamanca-eng/ConvertBOX/releases/latest"><b>Descargar la última versión</b></a></p>

![Pantalla de conversión](docs/captura.jpg)

## Qué hace

- **Conversor**: vídeo, audio, imágenes, documentos, libros, datos y comprimidos.
- **Editar**: recorta, gira, reduce, cambia la velocidad, une varios vídeos o audios y crea GIF.
- **YouTube**: guarda vídeo o audio desde un enlace, de YouTube y de otras webs, con la calidad y los subtítulos que elijas. También solo un trozo, o varios enlaces a la vez en la carpeta que quieras.
- **Edición PDF**: unir, organizar, dividir, comprimir, proteger, pasar a imágenes y reconocer texto escaneado.
- **IA**: transcribe audio, pone subtítulos, saca el texto de una foto y quita o cambia fondos.

Cada resultado se puede mandar a otra sección con «Seguir con…», y todo queda en el Historial. Con ⌘V se pega un enlace o un archivo en cualquier parte.

Los originales no se modifican y tus archivos no salen del equipo. Solo usan Internet las descargas, la activación de motores, los modelos de IA la primera vez y la búsqueda de versiones nuevas, que se puede apagar en Ajustes.

## Instalar

Hace falta un Mac con chip Apple y macOS 15 o posterior.

1. Descarga el archivo `.dmg` de la [última versión](https://github.com/pamarod2006salamanca-eng/ConvertBOX/releases/latest) y ábrelo.
2. Arrastra **ConvertBOX** a **Applications**.
3. Ábrela. La primera vez macOS avisará de que no puede verificarla, porque no está registrada en Apple. Cierra el aviso y ve a **Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente**.

No hay que instalar nada más: vídeo, audio, fotos, PDF, comprimidos e IA funcionan desde el principio. La app ocupa unos 230 MB.

## Qué descarga y dónde lo guarda

Los motores más pesados no vienen dentro. Cuando un archivo necesita uno, la app lo avisa, dice cuánto pesa y **no descarga nada hasta que lo activas**. Si no los usas, no ocupan nada.

| Motor | Para qué | Descarga | Ocupa | De dónde sale |
|---|---|---|---|---|
| YouTube | Descargar vídeos y audio | 56 MB | 73 MB | [yt-dlp](https://github.com/yt-dlp/yt-dlp) |
| Texto | Markdown, HTML y LaTeX | 47 MB | 205 MB | [Pandoc](https://github.com/jgm/pandoc) |
| Office | Word, Excel y PowerPoint | 301 MB | 806 MB | [LibreOffice](https://www.libreoffice.org) |
| Libros | EPUB, MOBI, AZW3 y PDF a Word | 419 MB | 972 MB | [Calibre](https://github.com/kovidgoyal/calibre) |

La IA funciona en tu Mac con dos modelos, que se descargan de Hugging Face cuando los activas en **Motores** o la primera vez que los usas:

| Modelo | Para qué | Ocupa |
|---|---|---|
| [Whisper](https://huggingface.co/ggerganov/whisper.cpp) | Transcribir y poner subtítulos | 575 MB |
| [BiRefNet](https://huggingface.co/onnx-community/BiRefNet_lite-ONNX) | Quitar fondos con máxima calidad | 224 MB |

Cada descarga se comprueba antes de usarla. No pide tu contraseña, no añade programas a Aplicaciones y no instala nada en el sistema. Todo queda en una sola carpeta:

```text
~/Library/Application Support/app.convertbox.desktop
├── motores          los que has activado
├── modelos          los de IA
├── ajustes.json
└── historial.json
```

Aparte, macOS guarda las preferencias y la caché de la ventana, como en cualquier app. También se borran al desinstalar.

## Liberar espacio

En **Motores** ves lo que se descarga y lo que ocupa en disco cada motor y cada modelo de IA. **Quitar** borra uno, y **Liberar espacio** los borra todos, con los modelos de IA si quieres. Tus archivos no se tocan, y lo que quites se puede volver a activar.

## Desinstalar sin dejar rastro

1. Abre **Ajustes** y pulsa **Desinstalar ConvertBOX**. Verás cuánto espacio recuperas.
2. Pulsa **Borrar todo**. La app se cierra y se borra sola.

| Se borra | Se queda |
|---|---|
| La app, con los motores incluidos | Tus archivos originales |
| Los motores que hayas activado | Todo lo que hayas convertido o descargado |
| Los modelos de IA | El instalador `.dmg`, si lo guardaste |
| Ajustes, historial, preferencias, cachés y temporales | |
| Los permisos que le diste en macOS | |

No se puede deshacer. macOS puede conservar unas carpetas temporales vacías con el nombre de la app: las protege el sistema y no ocupan nada.

**Mejor no la arrastres a la Papelera sin más**: así solo se borra la app, y los motores y modelos siguen ocupando espacio. Si ya lo has hecho, en Finder pulsa **Ir → Ir a la carpeta…**, pega `~/Library/Application Support/app.convertbox.desktop` y borra esa carpeta. O vuelve a instalarla y desinstálala desde Ajustes.

## Actualizar

Cuando hay una versión nueva, aparece un aviso en el panel. También puedes buscarla en **Ajustes → Buscar actualizaciones** en el panel de la aplicación. Se conservan los ajustes, el historial, los motores activados y los modelos.

## Uso de las descargas

Solo para contenido propio, con licencia libre o con permiso de su autor. ConvertBOX no salta protecciones DRM ni usa tus cuentas.

## Código

Rust y Tauri 2, con interfaz en React. Cómo compilarlo y por qué está hecho así: [notas de desarrollo](docs/DESARROLLO.md).

## Licencia

ConvertBOX es software libre, con licencia [GPL-3.0](LICENSE). Puedes usarla, copiarla, modificarla y distribuirla. Si distribuyes una versión cambiada, tiene que llevar la misma licencia y su código.

La app incluye programas y piezas libres de otros autores, que conservan su propia licencia: [avisos de terceros](AVISOS-DE-TERCEROS.txt). El código exacto de los motores incluidos está en [esta descarga](https://github.com/pamarod2006salamanca-eng/ConvertBOX/releases/tag/actualizador).
