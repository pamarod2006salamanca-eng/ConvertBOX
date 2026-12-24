//! Ordenar las líneas que se han leído en una imagen, como las leería una persona.

/// Una línea y su sitio, en fracciones de la imagen y con el origen arriba a la izquierda.
#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Line {
    fn middle(&self) -> f64 {
        self.y + self.h / 2.0
    }
}

pub fn join(mut lines: Vec<Line>) -> String {
    lines.sort_by(|a, b| a.middle().total_cmp(&b.middle()));
    let mut out = Vec::new();
    read(lines, &mut out);
    out.join("\n")
}

/// Con columnas, cada una entera. Lo que las cruza, como un título, las corta.
fn read(lines: Vec<Line>, out: &mut Vec<String>) {
    let Some(x) = gutter(&lines) else { return rows(lines, out) };
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for line in lines {
        match side(&line, x) {
            Some(false) => left.push(line),
            Some(true) => right.push(line),
            None => {
                read(std::mem::take(&mut left), out);
                read(std::mem::take(&mut right), out);
                out.push(line.text);
            }
        }
    }
    read(left, out);
    read(right, out);
}

/// `true` si queda a la derecha de `x`; nada si lo cruza.
fn side(line: &Line, x: f64) -> Option<bool> {
    const SLACK: f64 = 0.005;
    if line.x >= x - SLACK {
        Some(true)
    } else if line.x + line.w <= x + SLACK {
        Some(false)
    } else {
        None
    }
}

/// Dónde empieza la segunda columna. Hacen falta varias líneas largas a cada
/// lado: los precios de un tique van con su producto, no en otra columna.
fn gutter(lines: &[Line]) -> Option<f64> {
    let (crossing, x) = lines
        .iter()
        .filter_map(|start| {
            // Cuántas líneas y letras hay a la izquierda y a la derecha.
            let (mut crossing, mut count, mut letters) = (0, [0; 2], [0; 2]);
            for line in lines {
                match side(line, start.x) {
                    Some(right) => {
                        count[right as usize] += 1;
                        letters[right as usize] += line.text.chars().count();
                    }
                    None => crossing += 1,
                }
            }
            (0..2).all(|i| count[i] >= 3 && letters[i] >= count[i] * 15).then_some((crossing, start.x))
        })
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))?;
    (crossing * 4 <= lines.len()).then_some(x)
}

/// Los trozos que están a la misma altura forman una sola línea.
fn rows(lines: Vec<Line>, out: &mut Vec<String>) {
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        match rows.last_mut() {
            Some(row) if line.middle() - row[0].middle() < row[0].h.min(line.h) / 2.0 => row.push(line),
            _ => rows.push(vec![line]),
        }
    }
    for mut row in rows {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        out.push(row.into_iter().map(|l| l.text).collect::<Vec<_>>().join(" "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64, w: f64) -> Line {
        Line { text: text.into(), x, y, w, h: 0.04 }
    }

    #[test]
    fn cada_precio_va_con_su_producto() {
        let lines = vec![
            line("1,20", 0.8, 0.105, 0.1), line("Café con leche largo", 0.1, 0.1, 0.4), line("Tostada con tomate", 0.1, 0.2, 0.4),
            line("2,50", 0.8, 0.198, 0.1), line("3,70", 0.8, 0.3, 0.1), line("Total con impuestos", 0.1, 0.3, 0.3),
        ];
        assert_eq!(join(lines), "Café con leche largo 1,20\nTostada con tomate 2,50\nTotal con impuestos 3,70");
    }

    #[test]
    fn lee_las_columnas_enteras_debajo_del_titulo() {
        let mut lines = vec![line("Un título que cruza la página", 0.1, 0.05, 0.8)];
        for (n, y) in [0.2, 0.3, 0.4].into_iter().enumerate() {
            lines.push(line(&format!("derecha, línea larga {n}"), 0.55, y, 0.35));
            lines.push(line(&format!("izquierda, línea larga {n}"), 0.1, y + 0.005, 0.38));
        }
        let text = join(lines);
        let first: Vec<_> = text.lines().map(|l| (l.split([' ', ',']).next().unwrap(), l.chars().last().unwrap())).collect();
        assert_eq!(first, [("Un", 'a'), ("izquierda", '0'), ("izquierda", '1'), ("izquierda", '2'), ("derecha", '0'), ("derecha", '1'), ("derecha", '2')]);
    }
}
