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

Los originales no se modifican y tus archivos no salen del equipo. Solo usan Internet las descargas, la instalación de motores, los modelos de IA la primera vez y la búsqueda de versiones nuevas, que se puede apagar en Ajustes.

## Instalar

Hace falta un Mac con chip Apple y macOS 13.4 o posterior.

1. Descarga el archivo `.dmg` de la [última versión](https://github.com/pamarod2006salamanca-eng/ConvertBOX/releases/latest) y ábrelo.
2. Arrastra **ConvertBOX** a **Applications**.
3. Ábrela. La primera vez macOS avisará de que no puede verificarla, porque no está registrada en Apple. Cierra el aviso y ve a **Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente**.

Parte del trabajo lo hacen programas libres, como FFmpeg o LibreOffice. Si te falta alguno, la pantalla **Motores** lo instala con [Homebrew](https://brew.sh/es/), que debes tener antes.

## Actualizar

Cuando hay una versión nueva, aparece un aviso en el panel. También puedes buscarla en **Ajustes → Buscar actualizaciones**. Se conservan los ajustes, el historial y los modelos.

## Uso de las descargas

Solo para contenido propio, con licencia libre o con permiso de su autor. ConvertBOX no salta protecciones DRM ni usa tus cuentas.

## Código

Rust y Tauri 2, con interfaz en React. Cómo compilarlo y por qué está hecho así: [notas de desarrollo](docs/DESARROLLO.md).

## Licencia

El código de ConvertBOX no tiene licencia abierta: puedes verlo y usar la app, pero para copiarlo, modificarlo o distribuirlo hace falta permiso del autor.

La app incluye piezas libres de otros autores, que conservan su propia licencia: [avisos de terceros](AVISOS-DE-TERCEROS.txt).
