use std::path::Path;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;

/// A managed zone registry entry.
pub struct Zone {
    pub name: String,
    pub template: String,
    pub address: String,
    pub gateway: String,
    pub vnic: String,
    pub stub: String,
    pub created: String,
}

impl Zone {
    /// Load a zone from `/etc/zmgr/zones/<name>.kdl`.
    pub fn load(registry: &Path, name: &str) -> Result<Self> {
        let path = registry.join("zones").join(format!("{name}.kdl"));
        if !path.exists() {
            return Err(ZmgrError::ZoneNotFound {
                name: name.to_string(),
            }
            .into());
        }
        Self::load_from_path(&path)
    }

    fn load_from_path(path: &Path) -> Result<Self> {
        let doc = kdl_util::read_document(path)?;
        let ctx = path.display().to_string();

        let zone_node = doc.get("zone").ok_or_else(|| ZmgrError::MissingField {
            field: "zone".to_string(),
            context: ctx.clone(),
        })?;

        let name = zone_node
            .entries()
            .first()
            .and_then(|e| e.value().as_string())
            .ok_or_else(|| ZmgrError::MissingField {
                field: "zone name argument".to_string(),
                context: ctx.clone(),
            })?
            .to_string();

        let children = zone_node.children().ok_or_else(|| ZmgrError::MissingField {
            field: "zone children".to_string(),
            context: ctx.clone(),
        })?;

        Ok(Zone {
            name: name.clone(),
            template: kdl_util::get_string(children, "template")
                .unwrap_or_default(),
            address: kdl_util::get_string(children, "address")
                .unwrap_or_default(),
            gateway: kdl_util::get_string(children, "gateway")
                .unwrap_or_default(),
            vnic: kdl_util::get_string(children, "vnic")
                .unwrap_or_default(),
            stub: kdl_util::get_string(children, "stub")
                .unwrap_or_default(),
            created: kdl_util::get_string(children, "created")
                .unwrap_or_default(),
        })
    }

    /// Write this zone to the registry.
    pub fn write(&self, registry: &Path) -> Result<()> {
        let dir = registry.join("zones");
        std::fs::create_dir_all(&dir).map_err(ZmgrError::Io)?;
        let path = dir.join(format!("{}.kdl", self.name));
        let content = format!(
            r#"zone "{}" {{
  template "{}"
  address "{}"
  gateway "{}"
  vnic "{}"
  stub "{}"
  created "{}"
}}
"#,
            self.name, self.template, self.address, self.gateway, self.vnic, self.stub, self.created
        );
        std::fs::write(&path, content).map_err(ZmgrError::Io)?;
        Ok(())
    }

    /// Delete this zone's registry entry.
    pub fn delete(registry: &Path, name: &str) -> Result<()> {
        let path = registry.join("zones").join(format!("{name}.kdl"));
        if path.exists() {
            std::fs::remove_file(&path).map_err(ZmgrError::Io)?;
        }
        Ok(())
    }

    /// List all zone registry entries.
    pub fn list(registry: &Path) -> Result<Vec<Zone>> {
        let dir = registry.join("zones");
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut zones = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(ZmgrError::Io)? {
            let entry = entry.map_err(ZmgrError::Io)?;
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "kdl") {
                match Zone::load_from_path(&path) {
                    Ok(z) => zones.push(z),
                    Err(e) => {
                        eprintln!("warning: skipping {}: {e}", path.display());
                    }
                }
            }
        }
        zones.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(zones)
    }

    /// Check if a zone exists in the registry.
    pub fn exists(registry: &Path, name: &str) -> bool {
        registry
            .join("zones")
            .join(format!("{name}.kdl"))
            .exists()
    }
}
