use std::net::Ipv4Addr;
use std::path::Path;

use ipnet::Ipv4Net;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;

/// How addresses are defined in the pool.
pub enum AddressSource {
    /// Contiguous range (range-start to range-end).
    Range {
        start: Ipv4Addr,
        end: Ipv4Addr,
    },
    /// Explicit list of addresses.
    List(Vec<Ipv4Addr>),
}

/// An IPAM address pool.
pub struct Pool {
    pub name: String,
    pub network: Ipv4Net,
    pub gateway: Ipv4Addr,
    pub stub: String,
    pub source: AddressSource,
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

        // Determine address source: explicit list or range
        let source = if let Some(addr_node) = children.get("addresses") {
            // Explicit address list
            let addr_children = addr_node.children().ok_or_else(|| ZmgrError::MissingField {
                field: "addresses children".to_string(),
                context: ctx.clone(),
            })?;
            let mut addrs = Vec::new();
            for node in addr_children.nodes() {
                if node.name().to_string() == "address" {
                    let ip_str = node
                        .entries()
                        .first()
                        .and_then(|e| e.value().as_string())
                        .ok_or_else(|| ZmgrError::MissingField {
                            field: "address value".to_string(),
                            context: ctx.clone(),
                        })?;
                    let ip: Ipv4Addr =
                        ip_str.parse().map_err(|_| ZmgrError::MissingField {
                            field: format!("address (invalid IP: {ip_str})"),
                            context: ctx.clone(),
                        })?;
                    addrs.push(ip);
                }
            }
            if addrs.is_empty() {
                return Err(ZmgrError::MissingField {
                    field: "at least one address".to_string(),
                    context: ctx,
                }
                .into());
            }
            AddressSource::List(addrs)
        } else {
            // Range-based
            let range_start_str = kdl_util::get_string(children, "range-start")
                .ok_or_else(|| ZmgrError::MissingField {
                    field: "range-start (or addresses block)".to_string(),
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

            AddressSource::Range {
                start: range_start,
                end: range_end,
            }
        };

        Ok(Pool {
            name: name.to_string(),
            network,
            gateway,
            stub,
            source,
        })
    }

    /// Allocate the next free IP from this pool.
    /// `used` is the set of IPs already allocated across all zones.
    pub fn allocate(&self, used: &[Ipv4Addr]) -> Result<Ipv4Addr> {
        let in_pool: Vec<Ipv4Addr> = used
            .iter()
            .copied()
            .filter(|ip| self.network.contains(ip))
            .collect();

        match &self.source {
            AddressSource::Range { start, end } => {
                let s = u32::from(*start);
                let e = u32::from(*end);
                for candidate in s..=e {
                    let ip = Ipv4Addr::from(candidate);
                    if !in_pool.contains(&ip) {
                        return Ok(ip);
                    }
                }
                Err(ZmgrError::PoolExhausted {
                    pool: self.name.clone(),
                    range_start: start.to_string(),
                    range_end: end.to_string(),
                }
                .into())
            }
            AddressSource::List(addrs) => {
                for addr in addrs {
                    if !in_pool.contains(addr) {
                        return Ok(*addr);
                    }
                }
                let first = addrs.first().unwrap();
                let last = addrs.last().unwrap();
                Err(ZmgrError::PoolExhausted {
                    pool: self.name.clone(),
                    range_start: first.to_string(),
                    range_end: last.to_string(),
                }
                .into())
            }
        }
    }

    /// Total number of allocatable addresses.
    pub fn total_addresses(&self) -> u32 {
        match &self.source {
            AddressSource::Range { start, end } => {
                u32::from(*end) - u32::from(*start) + 1
            }
            AddressSource::List(addrs) => addrs.len() as u32,
        }
    }

    /// Human-readable description of the address source.
    pub fn source_description(&self) -> String {
        match &self.source {
            AddressSource::Range { start, end } => {
                format!("{start} - {end}")
            }
            AddressSource::List(addrs) => {
                if addrs.len() <= 5 {
                    let strs: Vec<String> = addrs.iter().map(|a| a.to_string()).collect();
                    strs.join(", ")
                } else {
                    format!("{} addresses", addrs.len())
                }
            }
        }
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

        // Example public pool with explicit address list
        std::fs::write(
            dir.join("public.kdl"),
            r#"// Example public pool — replace with your hoster's actual addresses
// 203.0.113.0/28 is RFC 5737 documentation range, not routable
pool "public" {
  network "203.0.113.0/28"
  gateway "203.0.113.1"
  stub "pubstub0"
  addresses {
    address "203.0.113.2"
    address "203.0.113.3"
    address "203.0.113.4"
    address "203.0.113.5"
  }
}
"#,
        )
        .map_err(ZmgrError::Io)?;

        Ok(())
    }
}
