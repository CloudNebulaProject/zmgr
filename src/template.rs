use std::path::Path;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;

/// A zone creation template.
#[allow(dead_code)]
pub struct Template {
    pub name: String,
    pub brand: String,
    pub autoboot: bool,
    pub ip_type: String,
    pub pool: String,
}

impl Template {
    /// Load a template from `/etc/zmgr/templates/<name>.kdl`.
    pub fn load(registry: &Path, name: &str) -> Result<Self> {
        let path = registry.join("templates").join(format!("{name}.kdl"));
        if !path.exists() {
            return Err(ZmgrError::TemplateNotFound {
                name: name.to_string(),
            }
            .into());
        }
        let doc = kdl_util::read_document(&path)?;
        let ctx = format!("template '{name}'");

        // The template node wraps the children
        let template_node = doc.get("template").ok_or_else(|| ZmgrError::MissingField {
            field: "template".to_string(),
            context: ctx.clone(),
        })?;
        let children = template_node.children().ok_or_else(|| ZmgrError::MissingField {
            field: "template children".to_string(),
            context: ctx.clone(),
        })?;

        let brand = kdl_util::get_string(children, "brand")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "brand".to_string(),
                context: ctx.clone(),
            })?;

        let autoboot = kdl_util::get_bool(children, "autoboot").unwrap_or(false);

        let ip_type = kdl_util::get_string(children, "ip-type")
            .unwrap_or_else(|| "exclusive".to_string());

        let pool = kdl_util::get_string(children, "pool")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "pool".to_string(),
                context: ctx.clone(),
            })?;

        Ok(Template {
            name: name.to_string(),
            brand,
            autoboot,
            ip_type,
            pool,
        })
    }

    /// List all template names.
    pub fn list(registry: &Path) -> Result<Vec<String>> {
        let dir = registry.join("templates");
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

    /// Write default templates derived from the existing scripts.
    pub fn write_defaults(registry: &Path) -> Result<()> {
        let dir = registry.join("templates");
        std::fs::create_dir_all(&dir).map_err(ZmgrError::Io)?;

        std::fs::write(
            dir.join("oi.kdl"),
            r#"template "oi" {
  brand "ipkg"
  autoboot #false
  ip-type "exclusive"
  pool "internal"
}
"#,
        )
        .map_err(ZmgrError::Io)?;

        std::fs::write(
            dir.join("ofl.kdl"),
            r#"template "ofl" {
  brand "nlipkg"
  autoboot #true
  ip-type "exclusive"
  pool "ofl"
}
"#,
        )
        .map_err(ZmgrError::Io)?;

        Ok(())
    }
}
