#!/usr/bin/env python3
"""Reúne en AVISOS-DE-TERCEROS.txt las licencias de lo que la app lleva dentro.

Lo llama publica.sh. Hace falta haber ejecutado antes `npm ci`. Los textos que un paquete
no trae están en scripts/avisos; si aparece otro sin texto, se detiene y lo dice.
"""
import json, os, re, subprocess, sys
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
EXTRA = RAIZ / "scripts/avisos"
DESTINO = "aarch64-apple-darwin"
ES_AVISO = re.compile(r"^(un)?licen[cs]e|^copying|^notice|^patents|^authors$|^l?gpl", re.I)
CODIGO = (".rs", ".c", ".h", ".js", ".ts", ".html", ".toml", ".json", ".spdx", ".py")
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def cargo(*args):
    return subprocess.run(["cargo", *args], cwd=RAIZ, check=True, capture_output=True, text=True).stdout


def lee(ruta):
    return Path(ruta).read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()


def textos(carpeta, licencia):
    """Los avisos de un paquete. Si deja elegir y una opción es MIT, basta con ella."""
    hallados = []
    for base, dirs, files in os.walk(carpeta):
        dirs[:] = sorted(d for d in dirs if d not in ("node_modules", "tests", "examples", "target"))
        hallados += [Path(base, f) for f in sorted(files) if ES_AVISO.match(f) and Path(f).suffix.lower() not in CODIGO]
    elige = "MIT" in re.split(r"\s+OR\s+|\s*/\s*", licencia) and "AND" not in licencia
    if elige and any(re.search(r"mit", f.name, re.I) for f in hallados):
        hallados = [f for f in hallados if not re.search(r"apache|zlib|unlicense|bsd|isc|0bsd|cc0", f.name, re.I)]
    return [t for t in dict.fromkeys(lee(f) for f in hallados) if len(t) > 20]


def piezas():
    arbol = cargo("tree", "--locked", "-p", "convertbox-app", "-e", "normal", "--target", DESTINO, "--prefix", "none", "--format", "{p}")
    usadas = {tuple(l.split()[:2]) for l in arbol.splitlines() if l.strip()}
    paquetes = json.loads(cargo("metadata", "--locked", "--format-version", "1", "--filter-platform", DESTINO))["packages"]
    propios = {p["name"]: p for p in paquetes if (p["name"], "v" + p["version"]) in usadas and p["source"]}
    carpeta = lambda nombre: Path(propios[nombre]["manifest_path"]).parent

    versiones = set(re.findall(rf"^{DESTINO}\t.*?/ms@([\d.]+)/", lee(carpeta("ort-sys") / "build/download/dist.tsv"), re.M))
    onnx = [EXTRA / f"onnxruntime-{v}.txt" for v in versiones]
    if len(onnx) != 1 or not onnx[0].exists():
        sys.exit(f"Falta el aviso de ONNX Runtime {versiones} en {EXTRA}: LICENSE y ThirdPartyNotices.txt de su repositorio.")
    yield f"ONNX Runtime {versiones.pop()}", "MIT", "https://github.com/microsoft/onnxruntime", [lee(onnx[0])]
    yield "Biblioteca estándar de Rust", "MIT OR Apache-2.0", "https://github.com/rust-lang/rust", [lee(EXTRA / "rust.txt")]

    for nombre in ("react", "react-dom", "scheduler", "@tauri-apps/api"):
        dir = RAIZ / "node_modules" / nombre
        info = json.loads(lee(dir / "package.json"))
        yield f"{nombre} {info['version']}", info["license"], f"https://www.npmjs.com/package/{nombre}", textos(dir, info["license"])

    for p in (p for p in paquetes if propios.get(p["name"]) and (p["name"], "v" + p["version"]) in usadas and p["source"]):
        nombre, licencia = p["name"], p["license"] or ""
        avisos = textos(Path(p["manifest_path"]).parent, licencia)
        if nombre == "alloc-stdlib":  # mismo repositorio
            avisos = textos(carpeta("alloc-no-stdlib"), licencia)
        elif nombre == "selectors" and not avisos:
            avisos = textos(carpeta("cssparser"), licencia)
        elif nombre.startswith(("objc2", "block2", "dispatch2")) and not avisos:
            avisos = [lee(EXTRA / "objc2.txt")]
        elif (EXTRA / f"{nombre}.txt").exists() and not avisos:
            avisos = [lee(EXTRA / f"{nombre}.txt")]
        elif nombre == "libwebp-sys":  # trae el aviso de libwebp, pero no el suyo
            avisos.insert(0, f"Copyright (c) {', '.join(p['authors'])}\n\n{MIT}")
        yield f"{nombre} {p['version']}", licencia, f"https://crates.io/crates/{nombre}/{p['version']}", avisos


def motores():
    """Los programas incluidos y sus bibliotecas. Antes hay que ejecutar scripts/motores/motores.py."""
    obra = Path(os.environ.get("MOTORES_OBRA", Path.home() / "Library/Caches/convertbox-motores"))
    piezas = json.loads(lee(RAIZ / "scripts/motores/piezas.json"))
    propio = lambda nombre, carpeta: [lee(EXTRA / f"{nombre}.txt")] if (EXTRA / f"{nombre}.txt").exists() else textos(carpeta, "")
    for nombre, carpeta in (("ffmpeg", "obra/ffmpeg"), ("imagemagick", "obra/imagemagick")):
        p = piezas["compiladas"][nombre]
        # Del código completo, solo los textos de la carpeta principal.
        avisos = [lee(f) for f in sorted((obra / carpeta).iterdir()) if f.is_file() and ES_AVISO.match(f.name)]
        yield f"{nombre} {p['version']}", p["licencia"], p["web"], avisos
    for nombre in json.loads(lee(obra / "usadas.json")):
        p = piezas["formulas"][nombre]
        yield f"{nombre} {p['version']}", p["licencia"], p["web"], propio(nombre, obra / "paquetes" / nombre)
    p = piezas["sueltos"]["7zz"]
    yield f"7-Zip {p['version']}", p["licencia"], p["web"], [lee(obra / "obra/7zz/License.txt")]
    yield "tessdata_fast", "Apache-2.0", "https://github.com/tesseract-ocr/tessdata_fast", [lee(EXTRA / "tessdata.txt")]


def main():
    lista = [*motores(), *piezas()]
    if faltan := [n for n, _, _, avisos in lista if not avisos]:
        sys.exit("Sin texto de licencia: " + ", ".join(faltan))
    grupos = {}
    for nombre, _, _, avisos in lista:
        for texto in avisos:
            clave = re.sub(r"\s+", " ", texto)
            grupos.setdefault(clave, (texto, []))[1].append(nombre)
    raya = "=" * 78
    sale = [
        "AVISOS DE TERCEROS DE CONVERTBOX", "",
        "ConvertBOX lleva dentro las piezas libres de esta lista. Cada una es de sus",
        "autores y conserva su licencia, que está más abajo. El código fuente de cada",
        "una está en la dirección que la acompaña. El de los programas incluidos con",
        "licencia GPL, AGPL, LGPL o MPL, en la versión exacta, con sus parches y la",
        "forma de compilarlos, se descarga junto a la app:",
        "https://github.com/pamarod2006salamanca-eng/ConvertBOX/releases/tag/actualizador", "",
        "ConvertBOX los ejecuta como programas aparte, desde Contents/Resources/motores.",
        "yt-dlp, Pandoc, LibreOffice y Calibre no vienen con la app: se descargan de sus",
        "webs oficiales al activarlos, cada uno con su licencia.", "", raya, "PIEZAS", raya, "",
        *(f"{n} ({l})\n    {u}" for n, l, u, _ in lista), "",
    ]
    for texto, nombres in grupos.values():
        sale += [raya, "LICENCIA DE: " + ", ".join(nombres), raya, "", texto, ""]
    (RAIZ / "AVISOS-DE-TERCEROS.txt").write_text("\n".join(sale) + "\n", encoding="utf-8")
    print(f"✓ {len(lista)} piezas y {len(grupos)} textos en AVISOS-DE-TERCEROS.txt")


main()
