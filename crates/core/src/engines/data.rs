//! Datos estructurados, dentro de la propia app.

use super::{Engine, Task, other_pairs};
use crate::{Error, JobContext, Result, graph::Conversion, text};
use async_trait::async_trait;
use serde_json::{Map, Number, Value};
use std::path::PathBuf;

pub struct Data;

const NAME: &str = "Datos";
const ALL: &[&str] = &["json", "yaml", "toml", "xml", "csv"];

#[async_trait]
impl Engine for Data {
    fn package(&self) -> Option<&'static str> {
        None
    }

    fn available(&self) -> bool {
        true
    }

    fn conversions(&self) -> Vec<Conversion> {
        other_pairs(ALL, ALL, 10)
    }

    fn weight(&self, _: &str) -> usize {
        1
    }

    async fn run(&self, task: &Task<'_>, _: &JobContext) -> Result<Vec<PathBuf>> {
        let stem = task.input.file_stem().unwrap_or_default().to_string_lossy();
        let out = task.work_dir.join(format!("{stem}.{}", task.to));
        let (input, from, to, path) = (task.input.to_path_buf(), task.from, task.to, out.clone());
        tokio::task::spawn_blocking(move || -> Result<()> {
            let value = read(&text::read(&input)?, from).map_err(|e| Error::engine(NAME, format!("el archivo no es válido: {e}")))?;
            let content = write(value, to).map_err(|e| Error::engine(NAME, e))?;
            Ok(std::fs::write(path, content)?)
        })
        .await
        .map_err(|e| Error::engine(NAME, e))??;
        Ok(vec![out])
    }
}

type Parsed<T> = std::result::Result<T, String>;

fn read(content: &str, from: &str) -> Parsed<Value> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    match from {
        "json" => serde_json::from_str(content).map_err(|e| text(&e)),
        "yaml" => read_yaml(content),
        "toml" => content.parse::<toml::Table>().map(|t| from_toml(t.into())).map_err(|e| text(&e)),
        "xml" => {
            let doc = roxmltree::Document::parse(content).map_err(|e| text(&e))?;
            let root = doc.root_element();
            Ok(Value::Object(Map::from_iter([(xml_name(&root), from_xml(root))])))
        }
        _ => read_csv(content),
    }
}

fn write(value: Value, to: &str) -> Parsed<String> {
    match to {
        "json" => serde_json::to_string_pretty(&value).map(|s| s + "\n").map_err(|e| e.to_string()),
        "yaml" => serde_yaml_ng::to_string(&value).map_err(|e| e.to_string()),
        "toml" => {
            // En TOML lo de fuera siempre es una tabla.
            let table = match value {
                Value::Object(_) => value,
                other => serde_json::json!({ "items": other }),
            };
            toml::to_string_pretty(&to_toml(table)?).map_err(|e| e.to_string())
        }
        "xml" => {
            let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
            match value {
                Value::Object(map) if map.len() == 1 && !map.values().next().unwrap().is_array() => {
                    let (name, value) = map.into_iter().next().unwrap();
                    write_xml(&mut out, &name, &value, 0);
                }
                Value::Array(items) => write_xml(&mut out, "root", &serde_json::json!({ "item": items }), 0),
                other => write_xml(&mut out, "root", &other, 0),
            }
            Ok(out)
        }
        _ => write_csv(&value),
    }
}

// --- YAML ---------------------------------------------------------------

fn read_yaml(content: &str) -> Parsed<Value> {
    use serde::Deserialize;
    let mut documents = serde_yaml_ng::Deserializer::from_str(content)
        .map(|d| serde_yaml_ng::Value::deserialize(d).map_err(|e| e.to_string()).and_then(from_yaml))
        .collect::<Parsed<Vec<_>>>()?;
    Ok(if documents.len() == 1 { documents.remove(0) } else { Value::Array(documents) })
}

fn from_yaml(value: serde_yaml_ng::Value) -> Parsed<Value> {
    use serde_yaml_ng::Value as Y;
    Ok(match value {
        Y::Null => Value::Null,
        Y::Bool(b) => b.into(),
        Y::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => i.into(),
            (_, Some(u)) => u.into(),
            _ => n.as_f64().and_then(Number::from_f64).map_or_else(|| n.to_string().into(), Value::Number),
        },
        Y::String(s) => s.into(),
        Y::Sequence(items) => Value::Array(items.into_iter().map(from_yaml).collect::<Parsed<_>>()?),
        Y::Mapping(mut map) => {
            serde_yaml_ng_merge(&mut map)?;
            let mut object = Map::new();
            for (key, value) in map {
                let key = match from_yaml(key)? {
                    Value::String(s) => s,
                    other => other.to_string(),
                };
                object.insert(key, from_yaml(value)?);
            }
            Value::Object(object)
        }
        Y::Tagged(tagged) => from_yaml(tagged.value)?,
    })
}

/// Resuelve `<<: *plantilla`.
fn serde_yaml_ng_merge(map: &mut serde_yaml_ng::Mapping) -> Parsed<()> {
    if !map.contains_key("<<") {
        return Ok(());
    }
    let mut value = serde_yaml_ng::Value::Mapping(std::mem::take(map));
    value.apply_merge().map_err(|e| e.to_string())?;
    if let serde_yaml_ng::Value::Mapping(merged) = value {
        *map = merged;
    }
    Ok(())
}

// --- TOML ---------------------------------------------------------------

fn from_toml(value: toml::Value) -> Value {
    use toml::Value as T;
    match value {
        T::String(s) => s.into(),
        T::Integer(i) => i.into(),
        T::Float(f) => Number::from_f64(f).map_or_else(|| f.to_string().into(), Value::Number),
        T::Boolean(b) => b.into(),
        T::Datetime(d) => d.to_string().into(),
        T::Array(items) => Value::Array(items.into_iter().map(from_toml).collect()),
        T::Table(table) => Value::Object(table.into_iter().map(|(k, v)| (k, from_toml(v))).collect()),
    }
}

/// TOML no tiene nulos: una clave nula se omite, como si no estuviera.
fn to_toml(value: Value) -> Parsed<toml::Value> {
    use toml::Value as T;
    Ok(match value {
        Value::Null => return Err("TOML no admite listas con valores nulos.".into()),
        Value::Bool(b) => T::Boolean(b),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => T::Integer(i),
            (_, Some(f)) if !n.is_u64() => T::Float(f),
            _ => T::String(n.to_string()),
        },
        Value::String(s) => T::String(s),
        Value::Array(items) => T::Array(items.into_iter().map(to_toml).collect::<Parsed<_>>()?),
        Value::Object(map) => T::Table(
            map.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| Ok((k, to_toml(v)?))).collect::<Parsed<_>>()?,
        ),
    })
}

// --- XML ----------------------------------------------------------------

fn xml_name(node: &roxmltree::Node) -> String {
    let tag = node.tag_name();
    match tag.namespace().and_then(|ns| node.lookup_prefix(ns)).filter(|p| !p.is_empty()) {
        Some(prefix) => format!("{prefix}:{}", tag.name()),
        None => tag.name().to_string(),
    }
}

/// Atributos como `@nombre`, texto como `#text` y repetidos como lista.
fn from_xml(node: roxmltree::Node) -> Value {
    let mut object = Map::new();
    for attribute in node.attributes() {
        object.insert(format!("@{}", attribute.name()), attribute.value().into());
    }
    let mut words = String::new();
    for child in node.children() {
        if child.is_text() {
            words += child.text().unwrap_or_default();
        } else if child.is_element() {
            let (name, value) = (xml_name(&child), from_xml(child));
            match object.get_mut(&name) {
                Some(Value::Array(items)) => items.push(value),
                Some(first) => *first = Value::Array(vec![first.take(), value]),
                None => drop(object.insert(name, value)),
            }
        }
    }
    let words = words.trim();
    if object.is_empty() {
        return if words.is_empty() { Value::Null } else { words.into() };
    }
    if !words.is_empty() {
        object.insert("#text".into(), words.into());
    }
    Value::Object(object)
}

fn write_xml(out: &mut String, name: &str, value: &Value, depth: usize) {
    let pad = "  ".repeat(depth);
    let tag = valid_name(name);
    match value {
        Value::Array(items) => items.iter().for_each(|item| match item {
            // Una lista dentro de otra necesita su propio elemento.
            Value::Array(_) => write_xml(out, name, &serde_json::json!({ "item": item }), depth),
            _ => write_xml(out, name, item, depth),
        }),
        Value::Object(map) => {
            *out += &format!("{pad}<{tag}");
            for (key, value) in map.iter().filter(|(k, v)| k.starts_with('@') && !v.is_object() && !v.is_array()) {
                *out += &format!(" {}=\"{}\"", valid_name(&key[1..]), escape(&plain(value)));
            }
            let children: Vec<_> =
                map.iter().filter(|(k, v)| !k.starts_with('@') || v.is_object() || v.is_array()).collect();
            match children[..] {
                [] => *out += "/>\n",
                [(key, value)] if key == "#text" => *out += &format!(">{}</{tag}>\n", escape(&plain(value))),
                _ => {
                    *out += ">\n";
                    for (key, value) in children {
                        if key == "#text" {
                            *out += &format!("{pad}  {}\n", escape(&plain(value)));
                        } else {
                            write_xml(out, key, value, depth + 1);
                        }
                    }
                    *out += &format!("{pad}</{tag}>\n");
                }
            }
        }
        Value::Null => *out += &format!("{pad}<{tag}/>\n"),
        other => *out += &format!("{pad}<{tag}>{}</{tag}>\n", escape(&plain(other))),
    }
}

/// «Código postal» no puede ser el nombre de un elemento; «Código_postal» sí.
fn valid_name(name: &str) -> String {
    let mut valid: String =
        name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') { c } else { '_' }).collect();
    if !valid.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        valid.insert(0, '_');
    }
    valid
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\t' | '\n' | '\r' => out.push(c),
            // XML no admite caracteres de control, ni siquiera codificados.
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

// --- CSV ----------------------------------------------------------------

fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn read_csv(content: &str) -> Parsed<Value> {
    let mut reader =
        csv::ReaderBuilder::new().delimiter(text::delimiter(content)).flexible(true).from_reader(content.as_bytes());
    let mut names: Vec<String> = Vec::new();
    for (i, header) in reader.headers().map_err(|e| e.to_string())?.iter().enumerate() {
        let base = if header.trim().is_empty() { format!("columna{}", i + 1) } else { header.trim().to_string() };
        // Dos columnas con el mismo nombre se pisarían.
        let mut name = base.clone();
        for n in 2.. {
            if !names.contains(&name) {
                break;
            }
            name = format!("{base}_{n}");
        }
        names.push(name);
    }
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| e.to_string())?;
        let mut row = Map::new();
        for (i, field) in record.iter().enumerate() {
            row.insert(names.get(i).cloned().unwrap_or_else(|| format!("columna{}", i + 1)), infer(field));
        }
        rows.push(Value::Object(row));
    }
    Ok(Value::Array(rows))
}

/// Solo es número lo que se puede volver a escribir exactamente igual.
fn infer(field: &str) -> Value {
    match field {
        "" => return Value::Null,
        "true" => return true.into(),
        "false" => return false.into(),
        _ => {}
    }
    if let Ok(i) = field.parse::<i64>()
        && i.to_string() == field
    {
        return i.into();
    }
    match field.parse::<f64>().ok().and_then(Number::from_f64) {
        Some(n) if n.to_string() == field => Value::Number(n),
        _ => field.into(),
    }
}

/// Lista de filas que hay en los datos, aunque esté dentro de un envoltorio.
fn rows(value: &Value) -> Option<&Vec<Value>> {
    match value {
        Value::Array(items) => Some(items),
        Value::Object(map) if map.len() == 1 => rows(map.values().next()?),
        _ => None,
    }
}

fn write_csv(value: &Value) -> Parsed<String> {
    let single = vec![value.clone()];
    let rows = rows(value).unwrap_or(&single);
    let mut writer = csv::WriterBuilder::new().flexible(true).from_writer(Vec::new());
    let mut write = |row: Vec<String>| writer.write_record(row).map_err(|e| e.to_string());
    if rows.iter().all(Value::is_array) {
        for row in rows {
            write(row.as_array().unwrap().iter().map(plain).collect())?;
        }
    } else {
        let mut columns: Vec<String> = Vec::new();
        let flat: Vec<Map<String, Value>> = rows.iter().map(flatten).collect();
        let mut seen = std::collections::HashSet::new();
        for key in flat.iter().flat_map(|r| r.keys()) {
            if seen.insert(key) {
                columns.push(key.clone());
            }
        }
        write(columns.clone())?;
        for row in &flat {
            write(columns.iter().map(|c| row.get(c).map(plain).unwrap_or_default()).collect())?;
        }
    }
    let bytes = writer.into_inner().map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// `{"a": {"b": 1}}` pasa a la columna `a.b`.
fn flatten(row: &Value) -> Map<String, Value> {
    fn visit(prefix: &str, value: &Value, out: &mut Map<String, Value>) {
        match value {
            Value::Object(map) if !map.is_empty() => {
                for (key, value) in map {
                    visit(&if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") }, value, out);
                }
            }
            _ => drop(out.insert(if prefix.is_empty() { "valor".into() } else { prefix.into() }, value.clone())),
        }
    }
    let mut out = Map::new();
    visit("", row, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn convert(content: &str, from: &str, to: &str) -> String {
        write(read(content, from).unwrap(), to).unwrap()
    }

    #[test]
    fn ida_y_vuelta_sin_perder_datos() {
        let original = json!({"nombre": "Ñandú & <Cía>", "no": "no", "cp": "01001", "n": 3, "x": 1.5, "sí": true,
            "lista": [1, 2], "dentro": {"z": "1e3", "a": ["b"]}});
        for format in ["yaml", "toml", "json"] {
            let there = write(original.clone(), format).unwrap();
            assert_eq!(read(&there, format).unwrap(), original, "{format}:\n{there}");
        }
    }

    #[test]
    fn xml_conserva_atributos_y_repetidos() {
        let xml = r#"<libro id="1"><autor>Ana &amp; Luis</autor><autor>Eva</autor><vacío/></libro>"#;
        let value = read(xml, "xml").unwrap();
        assert_eq!(value, json!({"libro": {"@id": "1", "autor": ["Ana & Luis", "Eva"], "vacío": null}}));
        assert_eq!(read(&write(value.clone(), "xml").unwrap(), "xml").unwrap(), value);
        assert!(convert(r#"{"Código postal": 1, "2x": null}"#, "json", "xml").contains("<Código_postal>1</Código_postal>"));
    }

    #[test]
    fn csv_no_estropea_los_codigos() {
        let csv = "cp;precio;n;n\n01001;1,5;7;\n";
        assert_eq!(read(csv, "csv").unwrap(), json!([{"cp": "01001", "precio": "1,5", "n": 7, "n_2": null}]));
        assert_eq!(infer("1.10"), json!("1.10"));
    }

    #[test]
    fn json_anidado_a_tabla() {
        assert_eq!(convert(r#"{"r":[{"a":{"b":1}},{"c":"x,y"}]}"#, "json", "csv"), "a.b,c\n1,\n,\"x,y\"\n");
        assert_eq!(convert("[[1,2],[3]]", "json", "csv"), "1,2\n3\n");
        assert_eq!(convert(r#"{"a":1,"b":[2]}"#, "json", "csv"), "a,b\n1,[2]\n");
    }

    #[test]
    fn yaml_con_plantillas_y_claves_numericas() {
        assert_eq!(read("b: &b {x: 1}\nc:\n  <<: *b\n  2: dos\n", "yaml").unwrap(), json!({"b": {"x": 1}, "c": {"2": "dos", "x": 1}}));
        assert_eq!(read("a: 1\n---\na: 2\n", "yaml").unwrap(), json!([{"a": 1}, {"a": 2}]));
    }

    #[test]
    fn toml_omite_nulos_y_envuelve_listas() {
        assert_eq!(convert("[{\"a\":null,\"b\":1}]", "json", "toml"), "[[items]]\nb = 1\n");
        assert!(read("a = ", "toml").is_err());
    }
}
