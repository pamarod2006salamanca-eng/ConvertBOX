//! Busca la cadena de conversiones más barata entre dos formatos.

use std::collections::HashMap;

pub const MAX_STEPS: usize = 3;
/// Cada paso de más puede perder calidad, animación o metadatos: una conversión
/// directa gana salvo que sea muchísimo peor.
const STEP_COST: u32 = 50;

/// Una conversión directa. `cost` sube con la lentitud y la pérdida de calidad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conversion {
    pub from: &'static str,
    pub to: &'static str,
    pub cost: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub engine: usize,
    pub conversion: Conversion,
}

type Best = HashMap<&'static str, (u32, Vec<Edge>)>;

/// Mejores rutas desde `from` a todo lo alcanzable en `MAX_STEPS` pasos.
pub fn routes(edges: &[Edge], from: &str) -> Best {
    let mut best: Best = HashMap::new();
    let mut frontier: Vec<(&str, u32, Vec<Edge>)> = vec![(from, 0, vec![])];
    for _ in 0..MAX_STEPS {
        let mut next: Best = HashMap::new();
        for (node, cost, path) in &frontier {
            for edge in edges.iter().filter(|e| e.conversion.from == *node) {
                let to = edge.conversion.to;
                let total = cost + edge.conversion.cost + STEP_COST;
                let known = [&best, &next].iter().filter_map(|m| m.get(to)).map(|b| b.0).min();
                if to == from || known.is_some_and(|k| k <= total) {
                    continue;
                }
                let mut path = path.clone();
                path.push(*edge);
                next.insert(to, (total, path));
            }
        }
        frontier = next.iter().map(|(n, (c, p))| (*n, *c, p.clone())).collect();
        // Con costes iguales, siempre la misma ruta.
        frontier.sort_by_key(|(node, cost, _)| (*cost, *node));
        best.extend(next);
    }
    best
}

pub fn route(edges: &[Edge], from: &str, to: &str) -> Option<Vec<Edge>> {
    if from == to {
        // Recomprimir o redimensionar sin cambiar de formato.
        return edges
            .iter()
            .filter(|e| e.conversion.from == from && e.conversion.to == to)
            .min_by_key(|e| e.conversion.cost)
            .map(|e| vec![*e]);
    }
    routes(edges, from).remove(to).map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(engine: usize, from: &'static str, to: &'static str, cost: u32) -> Edge {
        Edge { engine, conversion: Conversion { from, to, cost } }
    }
    fn names(path: Option<Vec<Edge>>) -> Vec<&'static str> {
        path.unwrap_or_default().iter().map(|e| e.conversion.to).collect()
    }

    #[test]
    fn prefiere_el_paso_directo_salvo_que_sea_mucho_peor() {
        let through_b = [e(0, "a", "b", 5), e(1, "b", "c", 5)];
        let with = |cost| [&through_b[..], &[e(0, "a", "c", cost)]].concat();
        assert_eq!(names(route(&with(20), "a", "c")), ["c"]);
        assert_eq!(names(route(&with(200), "a", "c")), ["b", "c"]);
    }

    #[test]
    fn los_empates_se_resuelven_siempre_igual() {
        let edges = ["z", "b", "m"].map(|via| [e(0, "a", via, 5), e(0, via, "c", 5)]).concat();
        for _ in 0..20 {
            assert_eq!(names(route(&edges, "a", "c")), ["b", "c"]);
        }
    }

    #[test]
    fn respeta_el_maximo_de_pasos() {
        let edges = [e(0, "a", "b", 1), e(0, "b", "c", 1), e(0, "c", "d", 1), e(0, "d", "e", 1)];
        assert_eq!(names(route(&edges, "a", "d")), ["b", "c", "d"]);
        assert!(route(&edges, "a", "e").is_none());
    }

    #[test]
    fn mismo_formato_solo_con_conversion_directa() {
        let edges = [e(0, "a", "b", 1), e(0, "b", "a", 1), e(1, "b", "b", 3)];
        assert!(route(&edges, "a", "a").is_none());
        assert_eq!(names(route(&edges, "b", "b")), ["b"]);
    }

    #[test]
    fn entre_motores_iguales_gana_el_mas_barato() {
        let edges = [e(0, "a", "b", 9), e(1, "a", "b", 2)];
        assert_eq!(route(&edges, "a", "b").unwrap()[0].engine, 1);
    }
}
