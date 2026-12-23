//! De palabras con su tiempo a subtítulos cómodos de leer y a texto corrido.

use std::fmt::Write;

/// Dos líneas de 42 letras: la medida habitual en cine y televisión.
const LINE: usize = 42;
const CUE: usize = 2 * LINE;
const MAX_SECONDS: f64 = 7.0;
const MIN_SECONDS: f64 = 1.0;
/// Una pausa así separa dos subtítulos; una más larga, dos párrafos.
const PAUSE: f64 = 0.8;
const PARAGRAPH: f64 = 1.5;
/// A partir de esta longitud, cualquier final de frase con respiro abre párrafo.
const LONG_PARAGRAPH: usize = 600;

/// El texto conserva el espacio de delante, que algunos idiomas no usan.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

fn length(words: &[Word]) -> usize {
    words.iter().map(|w| w.text.chars().count()).sum()
}

fn text(words: &[Word]) -> String {
    words.iter().map(|w| w.text.as_str()).collect::<String>().trim().into()
}

fn ends_sentence(word: &Word) -> bool {
    word.text.trim_end_matches(['"', '»', '”', '\'', ')']).ends_with(['.', '?', '!', '…', '。', '？', '！'])
}

/// Un trozo larguísimo, como los del chino, que no separa palabras.
fn cut_long(word: Word) -> Vec<Word> {
    let letters: Vec<char> = word.text.chars().collect();
    if letters.len() <= LINE {
        return vec![word];
    }
    let each = (word.end - word.start) / letters.len() as f64;
    let size = LINE / 2;
    letters
        .chunks(size)
        .enumerate()
        .map(|(n, part)| {
            let start = word.start + each * (n * size) as f64;
            Word { text: part.iter().collect(), start, end: start + each * part.len() as f64 }
        })
        .collect()
}

pub fn cues(words: Vec<Word>) -> Vec<Cue> {
    let words: Vec<Word> = words.into_iter().filter(|w| !w.text.trim().is_empty()).flat_map(cut_long).collect();
    let mut out = Vec::new();
    let mut from = 0;
    for i in 0..words.len() {
        let pause = words.get(i + 1).map_or(f64::MAX, |next| next.start - words[i].end);
        if pause >= PAUSE || ends_sentence(&words[i]) {
            split(&words[from..=i], &mut out);
            from = i + 1;
        }
    }
    for i in 0..out.len() {
        let next = out.get(i + 1).map_or(f64::MAX, |c: &Cue| c.start);
        let cue = &mut out[i];
        // Lo bastante para leerlo, sin pisar al siguiente.
        cue.end = cue.end.max(cue.start + MIN_SECONDS).min(next).max(cue.start);
    }
    out
}

/// Parte por la mitad lo que no cabe, mejor detrás de una coma.
fn split(words: &[Word], out: &mut Vec<Cue>) {
    let (Some(first), Some(last)) = (words.first(), words.last()) else { return };
    let total = length(words);
    if words.len() == 1 || total <= CUE && last.end - first.start <= MAX_SECONDS {
        out.push(Cue { start: first.start, end: last.end, text: wrap(&text(words)) });
        return;
    }
    let mut left = 0;
    let best = (1..words.len())
        .min_by_key(|&i| {
            left = length(&words[..i]);
            let comma = words[i - 1].text.ends_with([',', ';', ':', '，', '、']);
            left.abs_diff(total - left) + if comma { 0 } else { total / 4 }
        })
        .unwrap_or(1);
    split(&words[..best], out);
    split(&words[best..], out);
}

/// Reparte en dos líneas parecidas.
fn wrap(text: &str) -> String {
    let total = text.chars().count();
    if total <= LINE {
        return text.into();
    }
    let cut = text.char_indices().enumerate().filter(|(_, (_, c))| *c == ' ').min_by_key(|(n, _)| n.abs_diff(total - n));
    match cut {
        Some((_, (at, _))) => format!("{}\n{}", &text[..at], &text[at + 1..]),
        None => text.into(),
    }
}

fn stamp(seconds: f64, mark: char) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}{mark}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub fn srt(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (n, c) in cues.iter().enumerate() {
        let _ = write!(out, "{}\n{} --> {}\n{}\n\n", n + 1, stamp(c.start, ','), stamp(c.end, ','), c.text);
    }
    out
}

pub fn vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for c in cues {
        // En este formato, estos signos abren una etiqueta.
        let text = c.text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let _ = write!(out, "{} --> {}\n{text}\n\n", stamp(c.start, '.'), stamp(c.end, '.'));
    }
    out
}

/// Texto corrido, con un párrafo nuevo tras cada pausa larga.
pub fn plain(words: &[Word]) -> String {
    let mut out = String::new();
    let mut from = 0;
    for i in 0..words.len() {
        let pause = words.get(i + 1).map_or(f64::MAX, |next| next.start - words[i].end);
        let long = ends_sentence(&words[i]) && pause >= 0.3 && length(&words[from..=i]) > LONG_PARAGRAPH;
        if pause >= PARAGRAPH || long {
            let paragraph = text(&words[from..=i]);
            if !paragraph.is_empty() {
                let _ = writeln!(out, "{}{paragraph}", if out.is_empty() { "" } else { "\n" });
            }
            from = i + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una palabra cada 0,3 s, desde `start`.
    fn words(text: &str, start: f64) -> Vec<Word> {
        text.split(' ').enumerate().map(|(i, w)| Word { text: format!(" {w}"), start: start + i as f64 * 0.3, end: start + i as f64 * 0.3 + 0.28 }).collect()
    }

    #[test]
    fn los_subtitulos_se_leen_bien() {
        let mut all = words("Hola. La respuesta depende del ordenador, del tamaño del archivo que se quiera convertir y del tipo de conversión elegida en cada caso.", 0.0);
        all.extend(words("Y otra cosa", 20.0));
        let cues = cues(all.clone());
        assert_eq!(cues[0].text, "Hola.");
        for (i, c) in cues.iter().enumerate() {
            assert!(c.text.lines().count() <= 2 && c.text.lines().all(|l| l.chars().count() <= LINE + 4), "{c:?}");
            assert!(c.end > c.start && cues.get(i + 1).is_none_or(|n| n.start >= c.end), "{c:?}");
            assert!(c.text.split_whitespace().count() > 1 || i == 0, "palabra suelta: {c:?}");
        }
        assert_eq!(cues.last().unwrap().text, "Y otra cosa");
        // Ni falta ni sobra nada.
        let joined = cues.iter().map(|c| c.text.replace('\n', " ")).collect::<Vec<_>>().join(" ");
        assert_eq!(joined, text(&all));
    }

    #[test]
    fn formatos() {
        let cues = [Cue { start: 3661.5, end: 3662.0, text: "a < b".into() }];
        assert_eq!(srt(&cues), "1\n01:01:01,500 --> 01:01:02,000\na < b\n\n");
        assert_eq!(vtt(&cues), "WEBVTT\n\n01:01:01.500 --> 01:01:02.000\na &lt; b\n\n");
        let mut all = words("Uno dos.", 0.0);
        all.extend(words("Tres.", 10.0));
        assert_eq!(plain(&all), "Uno dos.\n\nTres.\n");
    }

    #[test]
    fn idiomas_sin_espacios() {
        let cues = cues(vec![Word { text: "字".repeat(200), start: 0.0, end: 40.0 }]);
        assert!(cues.len() >= 3 && cues.iter().all(|c| c.text.chars().count() <= CUE), "{cues:?}");
        assert_eq!(cues.iter().map(|c| c.text.chars().filter(|c| *c == '字').count()).sum::<usize>(), 200);
    }
}
