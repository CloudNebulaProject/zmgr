use std::path::Path;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;

/// A network attachment in a template.
pub struct TemplateNet {
    /// Logical name for this network (used in zone registry and VNIC naming).
    pub name: String,
    /// IPAM pool to allocate from.
    pub pool: String,
}

/// A zone creation template.
#[allow(dead_code)]
pub struct Template {
    pub name: String,
    pub brand: String,
    pub autoboot: bool,
    pub ip_type: String,
    pub nets: Vec<TemplateNet>,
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

        // Parse network attachments: either `net` blocks or legacy `pool` field
        let mut nets = Vec::new();
        for node in children.nodes() {
            if node.name().to_string() == "net" {
                let net_name = node
                    .entries()
                    .first()
                    .and_then(|e| e.value().as_string())
                    .ok_or_else(|| ZmgrError::MissingField {
                        field: "net name argument".to_string(),
                        context: ctx.clone(),
                    })?
                    .to_string();

                let net_children = node.children().ok_or_else(|| ZmgrError::MissingField {
                    field: format!("net '{net_name}' children"),
                    context: ctx.clone(),
                })?;

                let pool = kdl_util::get_string(net_children, "pool")
                    .ok_or_else(|| ZmgrError::MissingField {
                        field: format!("pool in net '{net_name}'"),
                        context: ctx.clone(),
                    })?;

                nets.push(TemplateNet {
                    name: net_name,
                    pool,
                });
            }
        }

        // Backward compat: if no `net` blocks, look for a single `pool` field
        if nets.is_empty() {
            if let Some(pool) = kdl_util::get_string(children, "pool") {
                nets.push(TemplateNet {
                    name: "default".to_string(),
                    pool,
                });
            }
        }

        if nets.is_empty() {
            return Err(ZmgrError::MissingField {
                field: "at least one net block (or pool field)".to_string(),
                context: ctx,
            }
            .into());
        }

        Ok(Template {
            name: name.to_string(),
            brand,
            autoboot,
            ip_type,
            nets,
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

        // Single-net templates (backward compatible with pool field)
        std::fs::write(
            dir.join("oi.kdl"),
            r#"template "oi" {
  brand "ipkg"
  autoboot #false
  ip-type "exclusive"
  net "internal" {
    pool "internal"
  }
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
  net "ofl" {
    pool "ofl"
  }
}
"#,
        )
        .map_err(ZmgrError::Io)?;

        // Multi-net template example: router with internal + public
        std::fs::write(
            dir.join("router.kdl"),
            r#"template "router" {
  brand "ipkg"
  autoboot #true
  ip-type "exclusive"
  net "internal" {
    pool "internal"
  }
  net "public" {
    pool "public"
  }
}
"#,
        )
        .map_err(ZmgrError::Io)?;

        Ok(())
    }
}
