use std::net::Ipv4Addr;
use std::path::Path;

use ipnet::Ipv4Net;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;
use crate::zone::Zone;

/// An IPAM address pool.
pub struct Pool {
    pub name: String,
    pub network: Ipv4Net,
    pub gateway: Ipv4Addr,
    pub stub: String,
    pub range_start: Ipv4Addr,
    pub range_end: Ipv4Addr,
}

impl Pool {
    /// Load a pool from `/etc/zmgr/pools/<name>.kdl`.
    pub fn load(registry: &Path, name: &str) -> Result<Self> {
        let path = registry.join("pools").join(format!("{name}.kdl"));
        if !path.exists() {
            return Err(ZmgrError::PoolNotFound {
                name: name.to_string(),
            }
            .into());
        }
        let doc = kdl_util::read_document(&path)?;
        let ctx = format!("pool '{name}'");

        let pool_node = doc.get("pool").ok_or_else(|| ZmgrError::MissingField {
            field: "pool".to_string(),
            context: ctx.clone(),
        })?;
        let children = pool_node.children().ok_or_else(|| ZmgrError::MissingField {
            field: "pool children".to_string(),
            context: ctx.clone(),
        })?;

        let network_str = kdl_util::get_string(children, "network")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "network".to_string(),
                context: ctx.clone(),
            })?;
        let network: Ipv4Net = network_str.parse().map_err(|_| ZmgrError::MissingField {
            field: format!("network (invalid CIDR: {network_str})"),
            context: ctx.clone(),
        })?;

        let gateway_str = kdl_util::get_string(children, "gateway")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "gateway".to_string(),
                context: ctx.clone(),
            })?;
        let gateway: Ipv4Addr = gateway_str.parse().map_err(|_| ZmgrError::MissingField {
            field: format!("gateway (invalid IP: {gateway_str})"),
            context: ctx.clone(),
        })?;

        let stub = kdl_util::get_string(children, "stub")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "stub".to_string(),
                context: ctx.clone(),
            })?;

        let range_start_str = kdl_util::get_string(children, "range-start")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "range-start".to_string(),
                context: ctx.clone(),
            })?;
        let range_start: Ipv4Addr =
            range_start_str
                .parse()
                .map_err(|_| ZmgrError::MissingField {
                    field: format!("range-start (invalid IP: {range_start_str})"),
                    context: ctx.clone(),
                })?;

        let range_end_str = kdl_util::get_string(children, "range-end")
            .ok_or_else(|| ZmgrError::MissingField {
                field: "range-end".to_string(),
                context: ctx.clone(),
            })?;
        let range_end: Ipv4Addr =
            range_end_str
                .parse()
                .map_err(|_| ZmgrError::MissingField {
                    field: format!("range-end (invalid IP: {range_end_str})"),
                    context: ctx.clone(),
                })?;

        Ok(Pool {
            name: name.to_string(),
            network,
            gateway,
            stub,
            range_start,
            range_end,
        })
    }

    /// Allocate the next free IP from this pool, given existing zones.
    pub fn allocate(&self, zones: &[Zone]) -> Result<Ipv4Addr> {
        let allocated: Vec<Ipv4Addr> = zones
            .iter()
            .filter_map(|z| {
                // address is stored as "x.x.x.x/prefix"
                z.address
                    .split('/')
                    .next()
                    .and_then(|ip| ip.parse::<Ipv4Addr>().ok())
            })
            .filter(|ip| self.network.contains(ip))
            .collect();

        let start = u32::from(self.range_start);
        let end = u32::from(self.range_end);

        for candidate in start..=end {
            let ip = Ipv4Addr::from(candidate);
            if !allocated.contains(&ip) {
                return Ok(ip);
            }
        }

        Err(ZmgrError::PoolExhausted {
            pool: self.name.clone(),
            range_start: self.range_start.to_string(),
            range_end: self.range_end.to_string(),
        }
        .into())
    }

    /// List all pool names.
    pub fn list(registry: &Path) -> Result<Vec<String>> {
        let dir = registry.join("pools");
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

    /// Write default pools derived from the existing scripts.
    pub fn write_defaults(registry: &Path) -> Result<()> {
        let dir = registry.join("pools");
        std::fs::create_dir_all(&dir).map_err(ZmgrError::Io)?;

        std::fs::write(
            dir.join("internal.kdl"),
            r#"pool "internal" {
  network "10.1.0.0/24"
  gateway "10.1.0.1"
  stub "oinetint0"
  range-start "10.1.0.10"
  range-end "10.1.0.250"
}
"#,
        )
        .map_err(ZmgrError::Io)?;

        std::fs::write(
            dir.join("ofl.kdl"),
            r#"pool "ofl" {
  network "192.168.10.0/24"
  gateway "192.168.10.1"
  stub "oflint0"
  range-start "192.168.10.10"
  range-end "192.168.10.250"
}
"#,
        )
        .map_err(ZmgrError::Io)?;

        Ok(())
    }
}
