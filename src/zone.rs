use std::net::Ipv4Addr;
use std::path::Path;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;

/// A network attachment in a zone registry entry.
pub struct ZoneNet {
    /// Logical name (matches the template net name).
    pub name: String,
    pub address: String,
    pub gateway: String,
    pub vnic: String,
    pub stub: String,
}

/// A managed zone registry entry.
pub struct Zone {
    pub name: String,
    pub template: String,
    pub nets: Vec<ZoneNet>,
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

        let template = kdl_util::get_string(children, "template").unwrap_or_default();
        let created = kdl_util::get_string(children, "created").unwrap_or_default();

        // Parse net blocks
        let mut nets = Vec::new();
        for node in children.nodes() {
            if node.name().to_string() == "net" {
                let net_name = node
                    .entries()
                    .first()
                    .and_then(|e| e.value().as_string())
                    .unwrap_or("default")
                    .to_string();

                let net_children = node.children();
                let (address, gateway, vnic, stub) = if let Some(nc) = net_children {
                    (
                        kdl_util::get_string(nc, "address").unwrap_or_default(),
                        kdl_util::get_string(nc, "gateway").unwrap_or_default(),
                        kdl_util::get_string(nc, "vnic").unwrap_or_default(),
                        kdl_util::get_string(nc, "stub").unwrap_or_default(),
                    )
                } else {
                    Default::default()
                };

                nets.push(ZoneNet {
                    name: net_name,
                    address,
                    gateway,
                    vnic,
                    stub,
                });
            }
        }

        // Backward compat: flat address/vnic/stub/gateway fields (single net)
        if nets.is_empty() {
            let address = kdl_util::get_string(children, "address").unwrap_or_default();
            let gateway = kdl_util::get_string(children, "gateway").unwrap_or_default();
            let vnic = kdl_util::get_string(children, "vnic").unwrap_or_default();
            let stub = kdl_util::get_string(children, "stub").unwrap_or_default();
            if !address.is_empty() || !vnic.is_empty() {
                nets.push(ZoneNet {
                    name: "default".to_string(),
                    address,
                    gateway,
                    vnic,
                    stub,
                });
            }
        }

        Ok(Zone {
            name,
            template,
            nets,
            created,
        })
    }

    /// Write this zone to the registry.
    pub fn write(&self, registry: &Path) -> Result<()> {
        let dir = registry.join("zones");
        std::fs::create_dir_all(&dir).map_err(ZmgrError::Io)?;
        let path = dir.join(format!("{}.kdl", self.name));

        let mut content = format!("zone \"{}\" {{\n", self.name);
        content.push_str(&format!("  template \"{}\"\n", self.template));
        content.push_str(&format!("  created \"{}\"\n", self.created));
        for net in &self.nets {
            content.push_str(&format!("  net \"{}\" {{\n", net.name));
            content.push_str(&format!("    address \"{}\"\n", net.address));
            content.push_str(&format!("    gateway \"{}\"\n", net.gateway));
            content.push_str(&format!("    vnic \"{}\"\n", net.vnic));
            content.push_str(&format!("    stub \"{}\"\n", net.stub));
            content.push_str("  }\n");
        }
        content.push_str("}\n");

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

    /// Collect all allocated IPs across all zones' nets.
    pub fn all_allocated_ips(zones: &[Zone]) -> Vec<Ipv4Addr> {
        zones
            .iter()
            .flat_map(|z| &z.nets)
            .filter_map(|net| {
                net.address
                    .split('/')
                    .next()
                    .and_then(|ip| ip.parse::<Ipv4Addr>().ok())
            })
            .collect()
    }

    /// Check if a zone exists in the registry.
    pub fn exists(registry: &Path, name: &str) -> bool {
        registry
            .join("zones")
            .join(format!("{name}.kdl"))
            .exists()
    }
}
