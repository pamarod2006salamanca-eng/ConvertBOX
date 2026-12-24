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

No hay que instalar nada más. Vídeo, audio, fotos, PDF, comprimidos e IA funcionan desde el principio. Los motores más pesados se activan con un clic, solo si los necesitas, y la app avisa cuando hace falta uno:

| Motor | Para qué | Descarga |
|---|---|---|
| YouTube | Descargar vídeos y audio | 56 MB |
| Texto | Markdown, HTML y LaTeX | 47 MB |
| Office | Word, Excel y PowerPoint | 301 MB |
| Libros | EPUB, MOBI, AZW3 y PDF a Word | 419 MB |

En **Motores** se quitan uno a uno o todos a la vez, y se recupera el espacio.

## Actualizar

Cuando hay una versión nueva, aparece un aviso en el panel. También puedes buscarla en **Ajustes → Buscar actualizaciones**. Se conservan los ajustes, el historial, los motores activados y los modelos.

## Desinstalar

Usa **Ajustes → Desinstalar ConvertBOX**. Borra la app, los motores, los modelos y todo lo que ha guardado; tus archivos se quedan. Si solo la arrastras a la Papelera, esos datos siguen ocupando espacio. macOS puede conservar unas carpetas temporales vacías con el nombre de la app: las protege el sistema y no ocupan nada.

## Uso de las descargas

Solo para contenido propio, con licencia libre o con permiso de su autor. ConvertBOX no salta protecciones DRM ni usa tus cuentas.

## Código

Rust y Tauri 2, con interfaz en React. Cómo compilarlo y por qué está hecho así: [notas de desarrollo](docs/DESARROLLO.md).

## Licencia

ConvertBOX es software libre, con licencia [GPL-3.0](LICENSE). Puedes usarla, copiarla, modificarla y distribuirla. Si distribuyes una versión cambiada, tiene que llevar la misma licencia y su código.

La app incluye programas y piezas libres de otros autores, que conservan su propia licencia: [avisos de terceros](AVISOS-DE-TERCEROS.txt). El código exacto de los motores incluidos está en [esta descarga](https://github.com/pamarod2006salamanca-eng/ConvertBOX/releases/tag/actualizador).
