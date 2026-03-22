use std::path::Path;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;

/// An IPS publisher configuration.
pub struct Publisher {
    pub name: String,
    pub origin: String,
}

impl Publisher {
    /// Load a publisher from `/etc/zmgr/publishers/<name>.kdl`.
    pub fn load(registry: &Path, name: &str) -> Result<Self> {
        let path = registry.join("publishers").join(format!("{name}.kdl"));
        if !path.exists() {
            return Err(ZmgrError::MissingField {
                field: "publisher".to_string(),
                context: format!("publishers/{name}.kdl"),
            }
            .into());
        }
        let doc = kdl_util::read_document(&path)?;
        let ctx = format!("publisher '{name}'");

        let pub_node = doc
            .get("publisher")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "publisher".to_string(),
                context: ctx.clone(),
            })?;

        let pub_name = pub_node
            .entries()
            .first()
            .and_then(|e| e.value().as_string())
            .unwrap_or(name)
            .to_string();

        let children = pub_node.children().ok_or_else(|| ZmgrError::MissingField {
            field: "publisher children".to_string(),
            context: ctx.clone(),
        })?;

        let origin = kdl_util::get_string(children, "origin").ok_or_else(|| {
            ZmgrError::MissingField {
                field: "origin".to_string(),
                context: ctx.clone(),
            }
        })?;

        Ok(Publisher {
            name: pub_name,
            origin,
        })
    }

    /// List all publisher names.
    pub fn list(registry: &Path) -> Result<Vec<String>> {
        let dir = registry.join("publishers");
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(ZmgrError::Io)? {
            let entry = entry.map_err(ZmgrError::Io)?;
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "kdl") {
                if let Some(stem) = path.file_stem() {
                    names.push(stem.to_string_lossy().to_string());
                }
            }
        }
        names.sort();
        Ok(names)
    }

    /// Add a new publisher.
    pub fn add(registry: &Path, name: &str, origin: &str) -> Result<()> {
        let dir = registry.join("publishers");
        std::fs::create_dir_all(&dir).map_err(ZmgrError::Io)?;
        // Use the last segment of the publisher name as the filename
        let filename = name.replace('.', "_");
        let path = dir.join(format!("{filename}.kdl"));
        let content = format!(
            r#"publisher "{name}" {{
  origin "{origin}"
}}
"#
        );
        std::fs::write(&path, content).map_err(ZmgrError::Io)?;
        Ok(())
    }

    /// Remove a publisher by filename stem or publisher name.
    pub fn remove(registry: &Path, name: &str) -> Result<()> {
        let dir = registry.join("publishers");

        // Try exact filename stem first
        let path = dir.join(format!("{name}.kdl"));
        if path.exists() {
            std::fs::remove_file(&path).map_err(ZmgrError::Io)?;
            return Ok(());
        }

        // Try matching by publisher name inside the KDL files
        if dir.exists() {
            for entry in std::fs::read_dir(&dir).map_err(ZmgrError::Io)? {
                let entry = entry.map_err(ZmgrError::Io)?;
                let fpath = entry.path();
                if fpath.extension().is_some_and(|e| e == "kdl") {
                    if let Some(stem) = fpath.file_stem() {
                        if let Ok(pub_) = Publisher::load(registry, &stem.to_string_lossy()) {
                            if pub_.name == name {
                                std::fs::remove_file(&fpath).map_err(ZmgrError::Io)?;
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Write default publishers.
    pub fn write_defaults(registry: &Path) -> Result<()> {
        let dir = registry.join("publishers");
        std::fs::create_dir_all(&dir).map_err(ZmgrError::Io)?;
        std::fs::write(
            dir.join("openindiana.kdl"),
            r#"publisher "openindiana.org" {
  origin "https://pkg.openindiana.org/hipster"
}
"#,
        )
        .map_err(ZmgrError::Io)?;
        Ok(())
    }
}
