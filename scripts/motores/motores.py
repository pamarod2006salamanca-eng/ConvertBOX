#!/usr/bin/env python3
"""Reúne en src-tauri/motores los programas que ConvertBOX lleva dentro.

    motores.py            los prepara con las versiones de piezas.json
    motores.py --fijar    apunta en piezas.json las versiones más recientes
    motores.py --fuentes  baja el código fuente exacto, que sus licencias obligan a ofrecer

Las piezas ya compiladas son los paquetes de Homebrew para macOS 15. FFmpeg,
ImageMagick, Tesseract y MuPDF se compilan aquí con lo justo: completos, ocupan más del doble. Todo
se comprueba con su huella y queda sin rutas fijas, así que funciona en cualquier
carpeta y sin Homebrew. Para prepararlo hacen falta Xcode y `pkgconf`.
"""
import concurrent.futures, hashlib, json, os, re, shutil, subprocess, sys, tarfile, urllib.request
from pathlib import Path

AQUI = Path(__file__).resolve().parent
RAIZ = AQUI.parent.parent
SALE = RAIZ / "src-tauri/motores"
PIEZAS = AQUI / "piezas.json"
# Sin espacios en la ruta: los guiones de compilación no los admiten.
OBRA = Path(os.environ.get("MOTORES_OBRA", Path.home() / "Library/Caches/convertbox-motores"))
PREFIJO = OBRA / "prefijo"
MACOS = "15.0"
SISTEMA = "arm64_sequoia"

FORMULAS = ["x264", "x265", "libvpx", "opus", "lame", "libvorbis", "zimg", "dav1d", "libass",
            "libheif", "libraw", "librsvg", "libtiff", "webp", "jpeg-turbo", "libpng", "little-cms2",
            "ghostscript", "tesseract", "mupdf-tools", "qpdf", "whisper.cpp"]
COMPILADAS = {"ffmpeg": "ffmpeg-full", "imagemagick": "imagemagick-full"}
IDIOMAS = ["spa", "eng", "cat", "glg", "eus", "fra", "por", "ita", "deu", "osd"]
TESSDATA = "87416418657359cb625c412a48b6e1d6d41c29bd"
SIETE = "26.06"

entorno = {**os.environ, "DEVELOPER_DIR": subprocess.run(["xcode-select", "-p"], capture_output=True, text=True).stdout.strip(),
           "MACOSX_DEPLOYMENT_TARGET": MACOS,
           "PKG_CONFIG_LIBDIR": f"{PREFIJO}/lib/pkgconfig:{PREFIJO}/share/pkgconfig:/opt/homebrew/Library/Homebrew/os/mac/pkgconfig/15"}


def orden(*args, cwd=None, **mas):
    r = subprocess.run([str(a) for a in args], cwd=cwd, env={**entorno, **mas}, capture_output=True, text=True, errors="replace")
    if r.returncode:
        sys.exit(f"✗ {' '.join(map(str, args))[:300]}\n{(r.stdout + r.stderr)[-3000:]}")
    return r.stdout


def baja(url, sha256, nombre=None):
    """Descarga a la caché, con la huella comprobada."""
    destino = OBRA / "descargas" / (nombre or url.rsplit("/", 1)[1])
    if not destino.exists() or huella(destino) != sha256:
        destino.parent.mkdir(parents=True, exist_ok=True)
        # ghcr.io pide una credencial, aunque sea pública.
        extra = ["-H", "Authorization: Bearer QQ=="] if "ghcr.io" in url else []
        # El repartidor de GNU a veces elige un servidor que no responde.
        directa = url.replace("https://ftpmirror.gnu.org/", "https://ftp.gnu.org/gnu/")
        orden("curl", "-qfsSL", "--retry", "3", "--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "30", "--proto", "=https",
              *extra, "-o", f"{destino}.parte", directa)
        if huella(f"{destino}.parte") != sha256:
            sys.exit(f"✗ La huella no coincide: {url}")
        os.replace(f"{destino}.parte", destino)
    return destino


def huella(ruta):
    with open(ruta, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def a_la_vez(funcion, lista):
    with concurrent.futures.ThreadPoolExecutor(8) as hilos:
        return list(hilos.map(funcion, lista))


# --- Versiones -------------------------------------------------------------

def fijar():
    lee = lambda n: json.load(urllib.request.urlopen(f"https://formulae.brew.sh/api/formula/{n}.json", timeout=30))
    todas, faltan = {}, FORMULAS
    while faltan:
        nuevas = a_la_vez(lee, faltan)
        todas |= {d["name"]: d for d in nuevas}
        # whisper.cpp solo usa estas dos para programas que no se incluyen.
        faltan = sorted({x for d in nuevas for x in d["dependencies"]} - set(todas) - {"llama.cpp", "sdl2-compat"})
    fuente = lambda d: {"url": d["urls"]["stable"]["url"], "sha256": d["urls"]["stable"]["checksum"], "revision": d["urls"]["stable"]["revision"]}
    formulas = {}
    for n, d in sorted(todas.items()):
        archivos = d["bottle"]["stable"]["files"]
        paquete = archivos.get(SISTEMA) or archivos["all"]
        formulas[n] = {"version": d["versions"]["stable"], "licencia": d["license"], "web": d["homepage"],
                       "url": paquete["url"], "sha256": paquete["sha256"], "fuente": fuente(d)}
    compiladas = {}
    for n, formula in COMPILADAS.items():
        d = lee(formula)
        compiladas[n] = {"version": d["versions"]["stable"], "licencia": d["license"], "web": d["homepage"], **fuente(d)}
    def suelto(url):
        datos = urllib.request.urlopen(url, timeout=60).read()
        return {"url": url, "sha256": hashlib.sha256(datos).hexdigest()}
    sueltos = {f"{i}.traineddata": suelto(f"https://github.com/tesseract-ocr/tessdata_fast/raw/{TESSDATA}/{i}.traineddata") for i in IDIOMAS}
    corto = SIETE.replace(".", "")
    sueltos["7zz"] = {"version": SIETE, "licencia": "LGPL-2.1-or-later AND BSD-3-Clause AND BSD-2-Clause AND LicenseRef-unRAR", "web": "https://www.7-zip.org",
                      **suelto(f"https://github.com/ip7z/7zip/releases/download/{SIETE}/7z{corto}-mac.tar.xz"),
                      "fuente": suelto(f"https://github.com/ip7z/7zip/releases/download/{SIETE}/7z{corto}-src.tar.xz")}
    PIEZAS.write_text(json.dumps({"formulas": formulas, "compiladas": compiladas, "sueltos": sueltos}, indent=1, ensure_ascii=False) + "\n")
    print(f"✓ {len(formulas)} paquetes fijados en {PIEZAS.name}")


# --- Mach-O ----------------------------------------------------------------

def es_binario(ruta):
    with open(ruta, "rb") as f:
        return f.read(4) in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe")


def necesita(ruta):
    return [l.strip().split(" (")[0] for l in orden("otool", "-L", ruta).splitlines()[1:]]


def suelta(ruta, rpath=None):
    """Cambia las rutas fijas por @rpath, para que funcione en cualquier carpeta."""
    cambios = []
    biblioteca = ruta.suffix in (".dylib", ".so")
    if ruta.suffix == ".dylib":
        cambios += ["-id", f"@rpath/{ruta.name}"]
    for d in necesita(ruta):
        if d.startswith(("@@HOMEBREW", "@loader_path", str(OBRA), "/opt/homebrew")):
            cambios += ["-change", d, f"@rpath/{d.rsplit('/', 1)[1]}"]
    viejos = re.findall(r"cmd LC_RPATH\n.*\n\s+path (.+?) \(offset", orden("otool", "-l", ruta))
    for v in dict.fromkeys(viejos):
        cambios += ["-delete_rpath", v]
    if rpath and not biblioteca and any(not d.startswith(("/usr/lib/", "/System/")) for d in necesita(ruta)):
        cambios += ["-add_rpath", rpath]
    if cambios:
        ruta.chmod(0o755)
        orden("install_name_tool", *cambios, ruta)


def aisla(ruta):
    """Algunas piezas llevan escrita la carpeta de Homebrew y cargan de ahí complementos
    de otra versión. Se cambia, sin mover ni un byte, por una que siempre está vacía."""
    datos = ruta.read_bytes()
    for fija in (b"/opt/homebrew/", f"{OBRA}/".encode()):
        datos = datos.replace(fija, b"/var/empty/".ljust(len(fija), b"/"))
    ruta.write_bytes(datos)


def firma(ruta, *permisos):
    orden("codesign", "--force", "--sign", "-", *permisos, ruta)


# --- Preparación -----------------------------------------------------------

def monta_prefijo(formulas):
    """Junta los paquetes en un solo árbol, como si se hubieran instalado ahí."""
    marca = OBRA / "prefijo.listo"
    clave = huella(PIEZAS)
    if marca.exists() and marca.read_text() == clave:
        return
    shutil.rmtree(PREFIJO, ignore_errors=True)
    shutil.rmtree(OBRA / "paquetes", ignore_errors=True)
    archivos = a_la_vez(lambda n: (n, baja(formulas[n]["url"], formulas[n]["sha256"], f"{n}.tar.gz")), formulas)
    for nombre, archivo in archivos:
        with tarfile.open(archivo) as tar:
            tar.extractall(OBRA / "paquetes", filter="tar")
        carpeta = next((OBRA / "paquetes" / nombre).iterdir())
        for parte in ("include", "lib", "share/pkgconfig", "bin", "libexec"):
            if (carpeta / parte).is_dir():
                shutil.copytree(carpeta / parte, PREFIJO / parte, symlinks=True, dirs_exist_ok=True)
    # Arrastran opciones de quien las compiló, y con pkg-config sobran.
    for la in PREFIJO.glob("lib/**/*.la"):
        la.unlink()
    for pc in PREFIJO.glob("**/pkgconfig/*.pc"):
        texto = pc.read_text()
        texto = re.sub(r"@@HOMEBREW_CELLAR@@/[^/\s]+/[^/\s]+", str(PREFIJO), texto)
        texto = re.sub(r"@@HOMEBREW_PREFIX@@/opt/[^/\s]+", str(PREFIJO), texto)
        # LibRaw pide OpenMP a quien lo enlaza, y el compilador de Apple no lo tiene.
        texto = texto.replace("-Xpreprocessor -fopenmp", "")
        pc.chmod(0o644)
        pc.write_text(texto.replace("@@HOMEBREW_PREFIX@@", str(PREFIJO)))
    sueltas = [f for d in ("lib", "bin", "libexec") for f in (PREFIJO / d).iterdir()
               if f.is_file() and not f.is_symlink() and f.suffix not in (".a", ".la") and es_binario(f)]
    def prepara(f):
        suelta(f, f"{PREFIJO}/lib")
        firma(f)
    a_la_vez(prepara, sueltas)
    marca.write_text(clave)


def fuente(nombre, pieza):
    archivo = baja(pieza["url"], pieza["sha256"])
    carpeta = OBRA / "obra" / nombre
    shutil.rmtree(carpeta, ignore_errors=True)
    carpeta.mkdir(parents=True)
    orden("tar", "xf", archivo, "-C", carpeta, "--strip-components", "1")
    return carpeta


def compila(nombre, pieza, opciones, haz):
    """Compila en `hecho/nombre`, o usa lo que ya hay si nada ha cambiado."""
    hecho = OBRA / "hecho" / nombre
    marca = hecho / "listo"
    clave = json.dumps([pieza["sha256"], opciones, huella(PIEZAS)])
    if marca.exists() and marca.read_text() == clave:
        return hecho
    print(f"· Compilando {nombre} {pieza['version']}", flush=True)
    carpeta = fuente(nombre, pieza)
    shutil.rmtree(hecho, ignore_errors=True)
    haz(carpeta, hecho, opciones)
    marca.write_text(clave)
    return hecho


def con_configure(carpeta, hecho, opciones):
    orden("./configure", f"--prefix={hecho}", *opciones, cwd=carpeta)
    orden("make", "-j4", cwd=carpeta)
    orden("make", "install", cwd=carpeta)


def tesseract(carpeta, hecho, opciones):
    """El de Homebrew pide macOS 15.8. Se compila sin su configure, que necesita autoconf."""
    version = re.search(r"\d+\.\d+\.\d+", (carpeta / "VERSION").read_text())[0]
    plantilla = carpeta / "include/tesseract/version.h.in"
    texto = plantilla.read_text().replace("@PACKAGE_VERSION@", version)
    for nombre, numero in zip(("MAJOR", "MINOR", "MICRO"), version.split(".")):
        texto = texto.replace(f"@GENERIC_{nombre}_VERSION@", numero)
    plantilla.with_suffix("").write_text(texto)
    partes = [carpeta / "src" / d for d in "api arch ccmain ccstruct ccutil classify cutil dict lstm textord viewer wordrec".split()]
    # Sin las instrucciones de otros procesadores.
    codigo = [c for d in partes for c in d.glob("*.cpp") if d.name != "arch" or not re.search("avx|sse|fma|rvv", c.name)]
    programa = carpeta / "src/tesseract.cpp"
    incluye = [f"-I{d}" for d in (carpeta / "include", carpeta / "src/training/common", *partes, PREFIJO / "include", PREFIJO / "include/leptonica")]
    with concurrent.futures.ThreadPoolExecutor(4) as hilos:
        list(hilos.map(lambda c: orden("clang++", *opciones, *incluye, "-c", c, "-o", c.with_suffix(".o")), [*codigo, programa]))
    for d in ("bin", "lib"):
        (hecho / d).mkdir(parents=True)
    # Ghostscript también usa la biblioteca, y exige al menos el número con que se enlazó.
    biblioteca = hecho / "lib/libtesseract.5.dylib"
    orden("clang++", "-dynamiclib", "-install_name", f"@rpath/{biblioteca.name}", "-compatibility_version", "100", "-current_version", "100",
          *ENLACE.split(), *(c.with_suffix(".o") for c in codigo), "-lleptonica", "-framework", "Accelerate", "-o", biblioteca)
    orden("clang++", *ENLACE.split(), programa.with_suffix(".o"), biblioteca, "-lleptonica", "-o", hecho / "bin/tesseract")


ENLACE = f"-L{PREFIJO}/lib -Wl,-rpath,{PREFIJO}/lib -Wl,-headerpad_max_install_names"
FFMPEG = ["--enable-gpl", "--enable-version3", "--enable-shared", "--disable-static", "--disable-doc", "--disable-debug",
          "--disable-ffplay", "--disable-autodetect", "--enable-videotoolbox", "--enable-audiotoolbox", "--enable-zlib", "--enable-bzlib",
          "--enable-iconv", "--enable-securetransport", "--enable-pthreads", "--enable-libx264", "--enable-libx265", "--enable-libvpx", "--enable-libopus",
          "--enable-libmp3lame", "--enable-libvorbis", "--enable-libzimg", "--enable-libdav1d", "--enable-libass", "--enable-libfreetype", "--extra-libs=-liconv",
          f"--extra-cflags=-I{PREFIJO}/include", f"--extra-ldflags={ENLACE}"]
MAGICK = ["--disable-shared", "--enable-static", "--without-modules", "--disable-docs", "--disable-openmp", "--disable-dependency-tracking",
          "--enable-zero-configuration", "--without-magick-plus-plus", "--without-perl", "--without-x", "--without-gslib", "--without-fontconfig",
          "--without-pango", "--without-openexr", "--without-jxl", "--without-djvu", "--without-lqr", "--without-fftw", "--without-raqm",
          "--without-zip", "--without-zstd", "--without-lzma", "--without-jbig", "--without-openjp2", "--without-gvc", "--without-wmf", "--without-uhdr", "--without-dmr",
          "--with-heic", "--with-raw", "--with-rsvg", "--with-tiff", "--with-webp", "--with-jpeg", "--with-png", "--with-lcms", "--with-freetype",
          f"CPPFLAGS=-I{PREFIJO}/include", f"LDFLAGS={ENLACE}"]


def mupdf(carpeta, hecho, opciones):
    orden("make", "-j4", "tools", *opciones, cwd=carpeta)
    (hecho / "bin").mkdir(parents=True)
    # La carpeta lleva el nombre de las opciones.
    shutil.copyfile(next(carpeta.glob("build/release*/mutool")), hecho / "bin/mutool")


# Sin Source Han Serif, 24 MB: el chino, japonés y coreano que un PDF no trae se dibujan con Droid Sans.
MUPDF = ["build=release", "HAVE_X11=no", "HAVE_GLUT=no", "HAVE_LIBCRYPTO=no", "tofu_cjk_lang=yes"]
TESSERACT = ["-std=c++17", "-O3", "-w", "-DNDEBUG", "-DFAST_FLOAT", "-DHAVE_NEON", "-DHAVE_FRAMEWORK_ACCELERATE", "-DTESS_COMMON_TRAINING_API=", '-DTESSDATA_PREFIX=""']


def preparar():
    piezas = json.loads(PIEZAS.read_text())
    formulas = piezas["formulas"]
    OBRA.mkdir(parents=True, exist_ok=True)
    monta_prefijo(formulas)
    pieza = {**piezas["compiladas"], **{n: {"version": formulas[f]["version"], **formulas[f]["fuente"]} for n, f in (("tesseract", "tesseract"), ("mupdf", "mupdf-tools"))}}
    ffmpeg, magick, tess, mu = a_la_vez(lambda x: compila(x[0], pieza[x[0]], *x[1:]),
                                    [("ffmpeg", FFMPEG, con_configure), ("imagemagick", MAGICK, con_configure), ("tesseract", TESSERACT, tesseract), ("mupdf", MUPDF, mupdf)])

    nuevo = OBRA / "motores"
    shutil.rmtree(nuevo, ignore_errors=True)
    for d in ("bin", "lib", "tessdata"):
        (nuevo / d).mkdir(parents=True)
    programas = [ffmpeg / "bin/ffmpeg", ffmpeg / "bin/ffprobe", magick / "bin/magick", tess / "bin/tesseract", mu / "bin/mutool"]
    programas += [PREFIJO / "bin" / p for p in ("gs", "qpdf", "whisper-cli")]
    siete = OBRA / "obra/7zz"
    siete.mkdir(parents=True, exist_ok=True)
    orden("tar", "xf", baja(piezas["sueltos"]["7zz"]["url"], piezas["sueltos"]["7zz"]["sha256"]), "-C", siete)
    programas.append(siete / "7zz")
    for p in programas:
        shutil.copyfile(p.resolve(), nuevo / "bin" / p.name)
    # Las partes de whisper.cpp para cada chip se cargan de la carpeta del programa.
    for p in (PREFIJO / "libexec").glob("libggml-*.so"):
        shutil.copyfile(p, nuevo / "bin" / p.name)
    orden("cc", "-O2", "-Wall", "-Wextra", "-Wno-unused-parameter", "-framework", "JavaScriptCore", AQUI / "qjs.c", "-o", nuevo / "bin/qjs")
    for p in (nuevo / "bin").iterdir():
        p.chmod(0o755)
        suelta(p, "@executable_path/../lib")

    # Solo las bibliotecas que alguien usa.
    origen, pendientes = {}, list((nuevo / "bin").iterdir())
    while pendientes:
        actual = pendientes.pop()
        for d in necesita(actual):
            if not d.startswith("@rpath"):
                continue
            pedido = d.rsplit("/", 1)[1]
            de = next(c / pedido for c in (ffmpeg / "lib", tess / "lib", PREFIJO / "lib") if (c / pedido).exists()).resolve()
            # Una misma biblioteca puede pedirse con dos nombres: va una vez, con el suyo.
            if pedido != de.name:
                orden("install_name_tool", "-change", d, f"@rpath/{de.name}", actual)
            if de.name in origen:
                continue
            origen[de.name] = de
            copia = nuevo / "lib" / de.name
            shutil.copyfile(de, copia)
            suelta(copia)
            pendientes.append(copia)
    for idioma in IDIOMAS:
        p = piezas["sueltos"][f"{idioma}.traineddata"]
        shutil.copyfile(baja(p["url"], p["sha256"]), nuevo / "tessdata" / f"{idioma}.traineddata")
    datos = next((OBRA / "paquetes/tesseract").iterdir()) / "share/tessdata"
    shutil.copytree(datos / "configs", nuevo / "tessdata/configs")
    shutil.copyfile(datos / "pdf.ttf", nuevo / "tessdata/pdf.ttf")
    # Lo que Ghostscript lee al arrancar, con sus fuentes y sus tablas de caracteres.
    gs = next((OBRA / "paquetes/ghostscript").iterdir()) / "share/ghostscript"
    for d in ("Resource", "iccprofiles"):
        shutil.copytree(gs / d, nuevo / "ghostscript" / d)
    shutil.copyfile(AQUI / "fonts.conf", nuevo / "fonts.conf")

    binarios = [f for d in ("bin", "lib") for f in (nuevo / d).iterdir()]
    for f in binarios:
        orden("strip", "-x", f)
        aisla(f)
    a_la_vez(lambda f: firma(f, *(["--entitlements", AQUI / "qjs.plist"] if f.name == "qjs" else [])), binarios)
    revisa(nuevo, binarios)
    usadas = {n for n in formulas if any(p for nombre in origen for p in (OBRA / "paquetes" / n).glob(f"*/lib/{nombre}"))}
    usadas |= {"ghostscript", "tesseract", "mupdf-tools", "qpdf", "whisper.cpp", "ggml"}
    (OBRA / "usadas.json").write_text(json.dumps(sorted(usadas)))
    shutil.rmtree(SALE, ignore_errors=True)
    shutil.copytree(nuevo, SALE)
    peso = sum(f.stat().st_size for f in SALE.rglob("*") if f.is_file())
    print(f"✓ {len(binarios)} programas y bibliotecas, {peso / 1e6:.0f} MB, en {SALE.relative_to(RAIZ)}")


def fuentes():
    """Un solo archivo con el código de las piezas cuya licencia obliga a ofrecerlo."""
    piezas = json.loads(PIEZAS.read_text())
    usadas = json.loads((OBRA / "usadas.json").read_text())
    carpeta = OBRA / "fuentes"
    shutil.rmtree(carpeta, ignore_errors=True)
    carpeta.mkdir(parents=True)
    copyleft = lambda p: re.search("GPL|MPL", p["licencia"])

    def trae(url, sha256, nombre):
        shutil.copyfile(baja(url, sha256), carpeta / f"{nombre}--{url.rsplit('/', 1)[1]}")

    def formula(nombre):
        f = piezas["formulas"][nombre]["fuente"]
        # La receta dice cómo se compiló y con qué parches.
        receta = next((OBRA / "paquetes" / nombre).glob("*/.brew/*.rb"))
        shutil.copyfile(receta, carpeta / f"{nombre}--{receta.name}")
        for url, sha in re.findall(r'patch do\s+url "([^"]+)"\s+sha256 "([0-9a-f]{64})"', receta.read_text()):
            trae(url, sha, nombre)
        if f["sha256"]:
            return trae(f["url"], f["sha256"], nombre)
        # Las que solo están en Git: la revisión exacta.
        repo = OBRA / "obra" / f"{nombre}.git"
        shutil.rmtree(repo, ignore_errors=True)
        orden("git", "init", "-q", "--bare", repo)
        orden("git", "fetch", "-q", "--depth", "1", f["url"], f["revision"], cwd=repo)
        orden("git", "archive", "--format=tar.gz", f"--prefix={nombre}/", "-o", carpeta / f"{nombre}--{f['revision'][:12]}.tar.gz", "FETCH_HEAD", cwd=repo)

    a_la_vez(formula, [n for n in usadas if copyleft(piezas["formulas"][n])])
    trae(piezas["compiladas"]["ffmpeg"]["url"], piezas["compiladas"]["ffmpeg"]["sha256"], "ffmpeg")
    siete = piezas["sueltos"]["7zz"]["fuente"]
    trae(siete["url"], siete["sha256"], "7zip")
    # Con esto se rehace todo.
    for f in ("motores.py", "piezas.json", "qjs.c", "qjs.plist", "fonts.conf"):
        shutil.copyfile(AQUI / f, carpeta / f"convertbox--{f}")
    sale = RAIZ / "target/publicar" / nombre_fuentes()
    sale.parent.mkdir(parents=True, exist_ok=True)
    orden("tar", "cf", sale, "-C", carpeta, ".")
    print(sale.relative_to(RAIZ))


def nombre_fuentes():
    """Cambia cuando cambian las piezas: la misma descarga sirve para varias versiones."""
    return f"ConvertBOX_codigo-de-los-motores_{huella(PIEZAS)[:10]}.tar"


def revisa(carpeta, binarios):
    """Nada puede apuntar a este Mac ni pedir un macOS más nuevo."""
    for f in binarios:
        if b"/opt/homebrew/" in (datos := f.read_bytes()) or str(Path.home()).encode() in datos:
            sys.exit(f"✗ {f.name} lleva escrita una ruta de este Mac")
        for d in necesita(f):
            if not d.startswith(("/usr/lib/", "/System/")) and not (d.startswith("@rpath/") and (carpeta / "lib" / d[7:]).exists()):
                sys.exit(f"✗ {f.name} necesita {d}")
        pide = re.findall(r"minos ([\d.]+)|LC_VERSION_MIN_MACOSX\n.*\n\s+version ([\d.]+)", orden("otool", "-l", f))
        if any(float(".".join((a or b).split(".")[:2])) > float(MACOS) for a, b in pide):
            sys.exit(f"✗ {f.name} pide macOS {pide}")


if __name__ == "__main__":
    match sys.argv[1:]:
        case []: preparar()
        case ["--fijar"]: fijar()
        case ["--fuentes"]: fuentes()
        case ["--nombre-fuentes"]: print(nombre_fuentes())
        case _: sys.exit(__doc__)
