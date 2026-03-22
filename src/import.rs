use std::path::Path;

use crate::error::Result;
use crate::exec;
use crate::pool::Pool;
use crate::template::Template;
use crate::zone::{Zone, ZoneNet};

/// Import existing zones from the system into the registry.
///
/// For each zone reported by `zoneadm list -cp` that is not already in the
/// registry, we parse its `zonecfg info` output to extract configuration and
/// create a registry entry.
pub fn import_zones(registry: &Path, filter_name: Option<&str>) -> Result<Vec<String>> {
    let system_zones = exec::zoneadm_list()?;
    let templates = Template::list(registry)?;
    let pools = Pool::list(registry)?;

    let mut imported = Vec::new();

    for entry in &system_zones {
        // Skip if already in registry
        if Zone::exists(registry, &entry.name) {
            continue;
        }

        // If user specified a filter, only import that zone
        if let Some(filter) = filter_name {
            if entry.name != filter {
                continue;
            }
        }

        // Skip bhyve zones — those belong to vm-manager
        if entry.brand == "bhyve" {
            continue;
        }

        // Get zonecfg info for details
        let info = match exec::zonecfg_info(&entry.name) {
            Ok(info) => info,
            Err(e) => {
                eprintln!("warning: cannot read config for zone '{}': {e}", entry.name);
                continue;
            }
        };

        // Parse all network interfaces from zonecfg info
        let mut nets = parse_zonecfg_nets(&info, &entry.name, &pools, registry);

        // Match to a template by brand
        let template_name = match_template(&entry.brand, &templates, registry);

        // Try to use template net names if we matched a template
        if let Some(ref tname) = template_name {
            if let Ok(tmpl) = crate::template::Template::load(registry, tname) {
                if tmpl.nets.len() == nets.len() {
                    for (i, tnet) in tmpl.nets.iter().enumerate() {
                        nets[i].name = tnet.name.clone();
                    }
                }
            }
        }

        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let zone = Zone {
            name: entry.name.clone(),
            template: template_name.unwrap_or_else(|| entry.brand.clone()),
            nets,
            created: today,
        };

        zone.write(registry)?;
        imported.push(entry.name.clone());
    }

    Ok(imported)
}

/// Parse network interfaces from `zonecfg info` output.
///
/// zonecfg info outputs net blocks like:
/// ```text
/// net:
///     allowed-address: 10.1.0.5/24
///     physical: myzone0
///     defrouter: 10.1.0.1
/// ```
fn parse_zonecfg_nets(
    info: &str,
    zone_name: &str,
    pool_names: &[String],
    registry: &Path,
) -> Vec<ZoneNet> {
    let mut nets = Vec::new();
    let mut in_net = false;
    let mut address = String::new();
    let mut physical = String::new();
    let mut defrouter = String::new();

    for line in info.lines() {
        let trimmed = line.trim();

        if trimmed == "net:" {
            // Flush previous net if we had one
            if in_net && (!address.is_empty() || !physical.is_empty()) {
                let stub = match_pool_stub(&address, pool_names, registry);
                nets.push(ZoneNet {
                    name: format!("net{}", nets.len()),
                    address: address.clone(),
                    gateway: defrouter.clone(),
                    vnic: physical.clone(),
                    stub: stub.unwrap_or_default(),
                });
            }
            in_net = true;
            address.clear();
            physical.clear();
            defrouter.clear();
            continue;
        }

        // A new non-net section ends the net block
        if !trimmed.starts_with('[') && trimmed.ends_with(':') && trimmed != "net:" {
            if in_net && (!address.is_empty() || !physical.is_empty()) {
                let stub = match_pool_stub(&address, pool_names, registry);
                nets.push(ZoneNet {
                    name: format!("net{}", nets.len()),
                    address: address.clone(),
                    gateway: defrouter.clone(),
                    vnic: physical.clone(),
                    stub: stub.unwrap_or_default(),
                });
            }
            in_net = false;
            continue;
        }

        if in_net {
            if let Some(val) = trimmed.strip_prefix("allowed-address:") {
                address = val.trim().trim_matches('"').to_string();
            } else if let Some(val) = trimmed.strip_prefix("physical:") {
                physical = val.trim().trim_matches('"').to_string();
            } else if let Some(val) = trimmed.strip_prefix("defrouter:") {
                defrouter = val.trim().trim_matches('"').to_string();
            }
        }
    }

    // Flush last net block
    if in_net && (!address.is_empty() || !physical.is_empty()) {
        let stub = match_pool_stub(&address, pool_names, registry);
        nets.push(ZoneNet {
            name: format!("net{}", nets.len()),
            address,
            gateway: defrouter,
            vnic: physical,
            stub: stub.unwrap_or_default(),
        });
    }

    // If no nets found, create a placeholder
    if nets.is_empty() {
        nets.push(ZoneNet {
            name: "default".to_string(),
            address: String::new(),
            gateway: String::new(),
            vnic: format!("{zone_name}0"),
            stub: String::new(),
        });
    }

    nets
}

/// Match a brand to a template name.
fn match_template(brand: &str, template_names: &[String], registry: &Path) -> Option<String> {
    for name in template_names {
        if let Ok(t) = Template::load(registry, name) {
            if t.brand == brand {
                return Some(name.clone());
            }
        }
    }
    None
}

/// Find which pool contains the given address and return its stub.
fn match_pool_stub(address: &str, pool_names: &[String], registry: &Path) -> Option<String> {
    let ip_str = address.split('/').next()?;
    let ip: std::net::Ipv4Addr = ip_str.parse().ok()?;

    for name in pool_names {
        if let Ok(pool) = Pool::load(registry, name) {
            if pool.network.contains(&ip) {
                return Some(pool.stub.clone());
            }
        }
    }
    None
}
