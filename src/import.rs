use std::path::Path;

use crate::error::Result;
use crate::exec;
use crate::pool::Pool;
use crate::template::Template;
use crate::zone::Zone;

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

        // Parse zonecfg info output
        let address = parse_zonecfg_field(&info, "allowed-address:")
            .unwrap_or_default();
        let vnic = parse_zonecfg_field(&info, "physical:")
            .unwrap_or_else(|| format!("{}0", entry.name));
        let gateway = parse_zonecfg_field(&info, "defrouter:")
            .unwrap_or_default();

        // Match to a template by brand
        let template = match_template(&entry.brand, &templates, registry);

        // Match to a pool by finding which pool's network contains the address
        let stub = match_pool_stub(&address, &pools, registry);

        let zone = Zone {
            name: entry.name.clone(),
            template: template.unwrap_or_else(|| entry.brand.clone()),
            address,
            gateway,
            vnic,
            stub: stub.unwrap_or_default(),
            created: String::new(), // unknown for imported zones
        };

        zone.write(registry)?;
        imported.push(entry.name.clone());
    }

    Ok(imported)
}

/// Parse a field from `zonecfg info` output.
/// Lines look like: `\tset allowed-address=10.1.0.5/24` or `\tallowed-address: 10.1.0.5/24`
fn parse_zonecfg_field(info: &str, field: &str) -> Option<String> {
    for line in info.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(field) {
            let value = rest.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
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
