//! Reads the lines that `metrics.rs` writes. Lines it does not understand are skipped.

use std::collections::BTreeMap;

#[derive(Debug, PartialEq)]
pub struct Sample {
    pub name: String,
    pub labels: BTreeMap<String, String>,
    pub value: f64,
}

impl Sample {
    pub fn label(&self, name: &str) -> &str {
        self.labels.get(name).map_or("", String::as_str)
    }
}

pub fn read_all(text: &str) -> impl Iterator<Item = Sample> {
    text.lines().filter(|line| !line.starts_with('#')).filter_map(read)
}

fn read(line: &str) -> Option<Sample> {
    let (name, rest) = line.split_once('{')?;
    let mut labels = BTreeMap::new();
    let mut rest = rest;
    while let Some((label, after_name)) = rest.split_once("=\"") {
        let (value, after_value) = read_quoted(after_name)?;
        labels.insert(label.to_owned(), value);
        rest = after_value.strip_prefix(',').unwrap_or(after_value);
        if rest.starts_with('}') {
            break;
        }
    }
    let value = rest.strip_prefix("} ")?.parse().ok()?;
    Some(Sample { name: name.to_owned(), labels, value })
}

/// Returns the unescaped text up to the closing quote, and what follows it.
fn read_quoted(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut characters = text.char_indices();
    while let Some((position, character)) = characters.next() {
        match character {
            '"' => return Some((value, &text[position + 1..])),
            '\\' => value.push(match characters.next()?.1 {
                'n' => '\n',
                other => other,
            }),
            other => value.push(other),
        }
    }
    None
}
