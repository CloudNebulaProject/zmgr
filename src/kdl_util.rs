use std::path::Path;

use kdl::KdlDocument;

use crate::error::{Result, ZmgrError};

/// Read and parse a KDL file.
pub fn read_document(path: &Path) -> Result<KdlDocument> {
    let content = std::fs::read_to_string(path).map_err(ZmgrError::Io)?;
    let doc: KdlDocument = content.parse().map_err(|e| ZmgrError::KdlParse {
        path: path.display().to_string(),
        source: e,
    })?;
    Ok(doc)
}

/// Get a string value from a top-level node: `name "value"`
pub fn get_string(doc: &KdlDocument, name: &str) -> Option<String> {
    doc.get(name)
        .and_then(|node| node.entries().first())
        .and_then(|entry| entry.value().as_string())
        .map(|s| s.to_string())
}

/// Get a bool value from a top-level node: `name true`
pub fn get_bool(doc: &KdlDocument, name: &str) -> Option<bool> {
    doc.get(name)
        .and_then(|node| node.entries().first())
        .and_then(|entry| entry.value().as_bool())
}
