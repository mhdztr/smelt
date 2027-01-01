//! Native JSON converter: accepts full IDM `Document` JSON, a JSON array of
//! objects (converted to a table for `json -> xlsx/csv/pdf/html/md`), or a
//! single JSON object (converted to a key-value table).

use serde_json::{Map, Value};
use smelt_detect::Format;

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native JSON reader.
pub struct JsonReader;

/// The native JSON writer.
pub struct JsonWriter;

impl Reader for JsonReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let value: Value = serde_json::from_slice(input).map_err(|e| ReadError::Parse {
            format: "json".to_string(),
            message: format!("invalid json: {e}"),
        })?;

        // 1. Direct IDM Document JSON.
        if let Ok(doc) = serde_json::from_value::<Document>(value.clone())
            && doc.validate().is_ok()
        {
            return Ok(doc);
        }

        // 2. JSON array of objects -> structured table.
        if let Value::Array(items) = &value {
            if items.is_empty() {
                return Ok(Document {
                    meta: Metadata::default(),
                    blocks: Vec::new(),
                });
            }
            if items.iter().all(Value::is_object) {
                let mut headers: Vec<String> = Vec::new();
                for item in items {
                    if let Value::Object(map) = item {
                        for k in map.keys() {
                            if !headers.contains(k) {
                                headers.push(k.clone());
                            }
                        }
                    }
                }
                let header_cells: Vec<Vec<Inline>> = headers
                    .iter()
                    .map(|h| vec![Inline::Text(h.clone())])
                    .collect();
                let mut rows = Vec::new();
                for item in items {
                    if let Value::Object(map) = item {
                        let row: Vec<Vec<Inline>> = headers
                            .iter()
                            .map(|h| match map.get(h) {
                                Some(v) => {
                                    let s = value_to_string(v);
                                    if s.is_empty() {
                                        Vec::new()
                                    } else {
                                        vec![Inline::Text(s)]
                                    }
                                }
                                None => Vec::new(),
                            })
                            .collect();
                        rows.push(row);
                    }
                }
                return Ok(Document {
                    meta: Metadata::default(),
                    blocks: vec![Block::Table {
                        align: vec![Align::None; headers.len()],
                        header: header_cells,
                        rows,
                    }],
                });
            }
            // Array of scalars -> unordered list.
            let list_items = items
                .iter()
                .map(|v| {
                    vec![Block::Paragraph {
                        inlines: vec![Inline::Text(value_to_string(v))],
                    }]
                })
                .collect();
            return Ok(Document {
                meta: Metadata::default(),
                blocks: vec![Block::List {
                    ordered: false,
                    start: 0,
                    items: list_items,
                }],
            });
        }

        // 3. Generic JSON object -> 2-column key/value table.
        if let Value::Object(map) = &value {
            return Ok(object_to_doc(map));
        }

        Ok(Document {
            meta: Metadata::default(),
            blocks: vec![Block::Paragraph {
                inlines: vec![Inline::Text(value_to_string(&value))],
            }],
        })
    }
}

impl Writer for JsonWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        serde_json::to_vec_pretty(doc).map_err(|e| WriteError::Serialize {
            format: "json".to_string(),
            message: format!("json serialize error: {e}"),
        })
    }
}

fn object_to_doc(map: &Map<String, Value>) -> Document {
    let rows = map
        .iter()
        .map(|(k, v)| {
            vec![
                vec![Inline::Text(k.clone())],
                vec![Inline::Text(value_to_string(v))],
            ]
        })
        .collect();
    Document {
        meta: Metadata::default(),
        blocks: vec![Block::Table {
            align: vec![Align::None, Align::None],
            header: vec![
                vec![Inline::Text("Key".to_string())],
                vec![Inline::Text("Value".to_string())],
            ],
            rows,
        }],
    }
}

fn value_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_idm_roundtrip() {
        let doc = Document {
            meta: Metadata {
                title: Some("Spec".to_string()),
                author: None,
            },
            blocks: vec![Block::Heading {
                level: 1,
                inlines: vec![Inline::Text("Hello".to_string())],
            }],
        };
        let bytes = JsonWriter.write(&doc, Format::Json).expect("write json");
        let parsed = JsonReader.read(&bytes, Format::Json).expect("read json");
        assert_eq!(parsed, doc);
    }

    #[test]
    fn json_array_of_objects_becomes_table() {
        let input = br#"[{"name":"Alice","score":95},{"name":"Bob","score":88}]"#;
        let doc = JsonReader.read(input, Format::Json).expect("parse array");
        match &doc.blocks[0] {
            Block::Table { header, rows, .. } => {
                assert_eq!(header.len(), 2);
                assert_eq!(rows.len(), 2);
            }
            other => panic!("expected table, got {other:?}"),
        }
    }
}
