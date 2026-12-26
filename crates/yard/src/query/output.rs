//! What `yard query` prints: tabs or JSON, hidden columns, and the cuts.
//!
//! Everything that came from the database, names of columns and keys too, is written without
//! control characters.

use super::{Go, RowSink};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bson::Bson;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, Write};
use switchyard_proto::databases::hides;

/// The most that is printed of an answer.
const MOST_BYTES: usize = 1 << 20;
/// The most characters of one value.
const MOST_VALUE: usize = 2000;
const HIDDEN: &str = "[hidden]";
const NO_VALUE: &str = "\\N";

/// The rows of an answer, kept until it has ended: an answer that did not end is not printed, and
/// the columns of documents are known only then.
pub struct Table {
    json: bool,
    hide: Vec<String>,
    /// The key of a `distinct`: what its `values` are the values of.
    distinct: Option<String>,
    /// Postgres: the names of the columns, cleaned, and whether each is hidden.
    columns: Vec<(String, bool)>,
    header: Option<String>,
    lines: Vec<String>,
    /// Documents shown as a table: the keys of all of them, and the values of each.
    keys: Vec<String>,
    places: HashMap<String, usize>,
    documents: Vec<Vec<(usize, String)>>,
    /// The bytes of the header and the lines, or of the keys and the values.
    size: usize,
    values: usize,
    rows: usize,
    cut: bool,
}

impl Table {
    pub fn new(json: bool, hide: &[String]) -> Self {
        Table {
            json,
            hide: hide.to_vec(),
            distinct: None,
            columns: Vec::new(),
            header: None,
            lines: Vec::new(),
            keys: Vec::new(),
            places: HashMap::new(),
            documents: Vec::new(),
            size: 0,
            values: 0,
            rows: 0,
            cut: false,
        }
    }

    /// Whether rows were left out because of the size.
    pub fn cut(&self) -> bool {
        self.cut
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn finish(self, out: &mut dyn Write) -> io::Result<()> {
        if let Some(header) = &self.header {
            writeln!(out, "{header}")?;
        }
        for line in &self.lines {
            writeln!(out, "{line}")?;
        }
        if !self.documents.is_empty() {
            writeln!(out, "{}", self.keys.join("\t"))?;
        }
        for document in &self.documents {
            let mut cells = vec![NO_VALUE; self.keys.len()];
            for (place, value) in document {
                cells[*place] = value;
            }
            writeln!(out, "{}", cells.join("\t"))?;
        }
        Ok(())
    }

    fn line(&mut self, line: String) -> Go {
        if self.size + line.len() + 1 > MOST_BYTES {
            self.cut = true;
            return Go::Stop;
        }
        self.size += line.len() + 1;
        self.rows += 1;
        self.lines.push(line);
        Go::More
    }

    /// The answer is that of a `distinct` of `key`.
    pub fn distinct(&mut self, key: &str) {
        self.distinct = Some(clean(key));
    }

    /// A pattern is held against the key alone, against the dotted path from the top, and
    /// against each part of a key that has dots.
    fn hidden(&self, key: &str, path: &str) -> bool {
        hides(&self.hide, key)
            || (path != key && hides(&self.hide, path))
            || (key.contains('.') && key.split('.').any(|part| hides(&self.hide, part)))
    }

    /// Whether a field at the top is hidden, and the path that its own fields go on from.
    fn top(&self, key: &str) -> (bool, String) {
        match &self.distinct {
            Some(of) if key == "values" => {
                (self.hidden(key, key) || self.hidden(of, of), of.clone())
            }
            _ => (self.hidden(key, key), key.to_string()),
        }
    }

    /// Writes `value` as JSON, with the fields hidden at any depth. It gives up once the text is
    /// longer than all that is printed.
    fn json_of(&self, value: &Bson, path: &str, to: &mut String) {
        if to.len() > MOST_BYTES {
            return;
        }
        match value {
            Bson::Document(document) => self.json_of_document(document, path, to),
            Bson::Array(list) => {
                to.push('[');
                for (at, value) in list.iter().enumerate() {
                    if at > 0 {
                        to.push(',');
                    }
                    self.json_of(value, path, to);
                }
                to.push(']');
            }
            Bson::String(text) => string(text, to),
            Bson::JavaScriptCodeWithScope(code) => {
                to.push_str("{\"$code\":");
                string(&code.code, to);
                to.push_str(",\"$scope\":");
                self.json_of_document(&code.scope, path, to);
                to.push('}');
            }
            other => self.json_of_value(&extended(other), to),
        }
    }

    /// `path` leads to the document; it is empty for a whole row.
    fn json_of_document(&self, document: &bson::Document, path: &str, to: &mut String) {
        to.push('{');
        for (at, (key, value)) in document.iter().enumerate() {
            if to.len() > MOST_BYTES {
                return;
            }
            if at > 0 {
                to.push(',');
            }
            let key = clean(key);
            string(&key, to);
            to.push(':');
            let (hidden, path) = if path.is_empty() {
                self.top(&key)
            } else {
                let path = format!("{path}.{key}");
                (self.hidden(&key, &path), path)
            };
            if hidden {
                string(HIDDEN, to);
            } else {
                self.json_of(value, &path, to);
            }
        }
        to.push('}');
    }

    /// The extended JSON of a value that is neither a document nor a list.
    fn json_of_value(&self, value: &Value, to: &mut String) {
        match value {
            Value::String(text) => string(text, to),
            Value::Array(list) => {
                to.push('[');
                for (at, value) in list.iter().enumerate() {
                    if at > 0 {
                        to.push(',');
                    }
                    self.json_of_value(value, to);
                }
                to.push(']');
            }
            Value::Object(object) => {
                to.push('{');
                for (at, (key, value)) in object.iter().enumerate() {
                    if at > 0 {
                        to.push(',');
                    }
                    string(key, to);
                    to.push(':');
                    self.json_of_value(value, to);
                }
                to.push('}');
            }
            other => to.push_str(&other.to_string()),
        }
    }

    /// One value of a document in a table.
    fn cell(&self, key: &str, value: &Bson) -> String {
        let (hidden, path) = self.top(key);
        if hidden {
            return HIDDEN.into();
        }
        match value {
            Bson::Null | Bson::Undefined => NO_VALUE.into(),
            Bson::String(text) => escaped(text),
            other => {
                let mut json = String::new();
                self.json_of(other, &path, &mut json);
                escaped(&json)
            }
        }
    }

    fn table_row(&mut self, document: &bson::Document) -> Go {
        let mut keys: Vec<String> = Vec::new();
        let mut added: HashMap<String, usize> = HashMap::new();
        let mut row = Vec::with_capacity(document.len());
        let (mut bytes, mut new_bytes) = (0, 0);
        for (key, value) in document {
            let key = clean(key);
            let cell = self.cell(&key, value);
            bytes += cell.len();
            let place = match self.places.get(&key).or_else(|| added.get(&key)) {
                Some(&place) => place,
                None => {
                    let place = self.keys.len() + keys.len();
                    let name = escaped(&key);
                    new_bytes += name.len();
                    keys.push(name);
                    added.insert(key, place);
                    place
                }
            };
            row.push((place, cell));
            if bytes + new_bytes > MOST_BYTES {
                break;
            }
        }
        // Every row has a tab or a line end for each column, and `\N` where it lacks one.
        let columns = self.keys.len() + keys.len();
        let lines = self.documents.len() + 1;
        let values = self.values + row.len();
        let size = self.size + bytes + new_bytes;
        let whole =
            size + (lines + 1) * columns.max(1) + 2 * (lines * columns).saturating_sub(values);
        if whole > MOST_BYTES {
            self.cut = true;
            return Go::Stop;
        }
        self.size = size;
        self.values = values;
        self.rows += 1;
        self.keys.extend(keys);
        self.places.extend(added);
        self.documents.push(row);
        Go::More
    }
}

impl RowSink for Table {
    fn columns(&mut self, names: &[String]) {
        self.columns = names
            .iter()
            .map(|name| {
                let name = clean(name);
                let hidden = self.hidden(&name, &name);
                (name, hidden)
            })
            .collect();
        if !self.json {
            let header: Vec<String> = self.columns.iter().map(|(n, _)| escaped(n)).collect();
            let header = header.join("\t");
            if header.len() < MOST_BYTES {
                self.size = header.len() + 1;
                self.header = Some(header);
            } else {
                self.cut = true;
            }
        }
    }

    fn row(&mut self, values: &[Option<&[u8]>]) -> Go {
        if self.cut {
            return Go::Stop;
        }
        let mut line = String::new();
        if self.json {
            line.push('{');
        }
        for (at, (value, (name, hidden))) in values.iter().zip(&self.columns).enumerate() {
            if at > 0 {
                line.push(if self.json { ',' } else { '\t' });
            }
            if self.json {
                string(name, &mut line);
                line.push(':');
            }
            match value {
                _ if *hidden && self.json => string(HIDDEN, &mut line),
                _ if *hidden => line.push_str(HIDDEN),
                None if self.json => line.push_str("null"),
                None => line.push_str(NO_VALUE),
                Some(bytes) => match std::str::from_utf8(bytes) {
                    Ok(text) if self.json => string(text, &mut line),
                    Ok(text) => line.push_str(&escaped(text)),
                    Err(_) if self.json => string(&hex(bytes), &mut line),
                    Err(_) => line.push_str(&hex(bytes)),
                },
            }
            if line.len() > MOST_BYTES {
                break;
            }
        }
        if self.json {
            line.push('}');
        }
        self.line(line)
    }

    fn document(&mut self, document: &bson::Document) -> Go {
        if self.cut {
            return Go::Stop;
        }
        if !self.json {
            return self.table_row(document);
        }
        let mut line = String::new();
        self.json_of_document(document, "", &mut line);
        self.line(line)
    }
}

/// The relaxed extended JSON of a value that holds no other one. `bson` writes it only with a
/// feature that `yard` does not have.
fn extended(value: &Bson) -> Value {
    match value {
        Bson::Boolean(v) => json!(v),
        Bson::Int32(v) => json!(v),
        Bson::Int64(v) => json!(v),
        Bson::Double(v) if v.is_finite() => json!(v),
        Bson::Double(v) => {
            let sign = if v.is_sign_negative() { "-" } else { "" };
            let what = if v.is_nan() { "NaN" } else { "Infinity" };
            json!({"$numberDouble": format!("{sign}{what}")})
        }
        Bson::ObjectId(v) => json!({"$oid": v.to_hex()}),
        Bson::DateTime(v) => {
            // Relaxed JSON has a date as text from 1970 to 9999.
            let text = (v.timestamp_millis() >= 0)
                .then(|| v.try_to_rfc3339_string().ok())
                .flatten();
            match text {
                Some(text) => json!({ "$date": text }),
                None => json!({"$date": {"$numberLong": v.timestamp_millis().to_string()}}),
            }
        }
        Bson::Decimal128(v) => json!({"$numberDecimal": v.to_string()}),
        Bson::Binary(v) => json!({"$binary": {
            "base64": STANDARD.encode(&v.bytes),
            "subType": format!("{:02x}", u8::from(v.subtype)),
        }}),
        Bson::Timestamp(v) => json!({"$timestamp": {"t": v.time, "i": v.increment}}),
        Bson::RegularExpression(v) => json!({"$regularExpression": {
            "pattern": v.pattern.as_str(),
            "options": v.options.as_str(),
        }}),
        Bson::JavaScriptCode(code) => json!({ "$code": code }),
        Bson::Symbol(v) => json!({ "$symbol": v }),
        Bson::Undefined => json!({"$undefined": true}),
        Bson::MinKey => json!({"$minKey": 1}),
        Bson::MaxKey => json!({"$maxKey": 1}),
        // Its parts are not to be had; what is not JSON is no value.
        other => serde_json::to_value(other).unwrap_or(Value::Null),
    }
}

/// Without control characters, but for tabs and line ends, which are written as escapes.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'))
        .collect()
}

/// The first [`MOST_VALUE`] characters, and `…` when there were more.
fn short(text: &str) -> String {
    let mut chars = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'));
    let mut short: String = chars.by_ref().take(MOST_VALUE).collect();
    if chars.next().is_some() {
        short.push('…');
    }
    short
}

/// A value in a table.
fn escaped(text: &str) -> String {
    let mut escaped = String::new();
    for c in short(text).chars() {
        match c {
            '\t' => escaped.push_str("\\t"),
            '\n' => escaped.push_str("\\n"),
            '\\' => escaped.push_str("\\\\"),
            c => escaped.push(c),
        }
    }
    escaped
}

/// A JSON string.
fn string(text: &str, to: &mut String) {
    // A string is always JSON.
    to.push_str(&Value::from(short(text)).to_string());
}

/// Bytes that are no UTF-8.
fn hex(bytes: &[u8]) -> String {
    let mut hex = String::from("\\x");
    for byte in bytes.iter().take(MOST_VALUE / 2) {
        let _ = write!(hex, "{byte:02x}");
    }
    if bytes.len() > MOST_VALUE / 2 {
        hex.push('…');
    }
    hex
}
