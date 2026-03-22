use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::path::Path;

use crate::config::Config;
use crate::error::Result;
use crate::pool::Pool;
use crate::template::Template;
use crate::zone::Zone;

struct ValidationResult {
    errors: Vec<String>,
    warnings: Vec<String>,
}

impl ValidationResult {
    fn new() -> Self {
        Self {
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn error(&mut self, msg: impl Into<String>) {
        self.errors.push(msg.into());
    }

    fn warn(&mut self, msg: impl Into<String>) {
        self.warnings.push(msg.into());
    }
}

/// Run all validation checks and print results. Returns true if no errors.
pub fn run(registry: &Path) -> Result<bool> {
    let mut result = ValidationResult::new();

    // 1. Config
    print!("  config.kdl ");
    match Config::load(registry) {
        Ok(cfg) => {
            println!("{:.<30} ok", "");
            validate_config(&cfg, registry, &mut result);
        }
        Err(e) => {
            println!("{:.<30} ERROR", "");
            result.error(format!("config.kdl: {e}"));
        }
    }

    // 2. Templates
    let template_names = Template::list(registry).unwrap_or_default();
    let mut templates: HashMap<String, Template> = HashMap::new();
    for name in &template_names {
        let label = format!("templates/{name}.kdl ");
        print!("  {label}");
        match Template::load(registry, name) {
            Ok(tmpl) => {
                println!("{:.<30} ok", "");
                templates.insert(name.clone(), tmpl);
            }
            Err(e) => {
                println!("{:.<30} ERROR", "");
                result.error(format!("templates/{name}.kdl: {e}"));
            }
        }
    }

    // 3. Pools
    let pool_names = Pool::list(registry).unwrap_or_default();
    let mut pools: HashMap<String, Pool> = HashMap::new();
    for name in &pool_names {
        let label = format!("pools/{name}.kdl ");
        print!("  {label}");
        match Pool::load(registry, name) {
            Ok(pool) => {
                println!("{:.<30} ok", "");
                pools.insert(name.clone(), pool);
            }
            Err(e) => {
                println!("{:.<30} ERROR", "");
                result.error(format!("pools/{name}.kdl: {e}"));
            }
        }
    }

    // 4. Zones
    let zones = Zone::list(registry).unwrap_or_default();
    let zones_dir = registry.join("zones");
    if zones_dir.exists() {
        let count = zones.len();
        print!("  zones/ ({count} zones) ");
        println!("{:.<25} ok", "");
    }

    // --- Cross-file validation ---

    // Template → Pool referential integrity
    for (tname, tmpl) in &templates {
        for net in &tmpl.nets {
            if !pools.contains_key(&net.pool) {
                result.error(format!(
                    "templates/{tname}.kdl: net '{}' references pool '{}' which does not exist",
                    net.name, net.pool
                ));
            }
        }
    }

    // Config → Template referential integrity
    if let Ok(cfg) = Config::load(registry) {
        if !templates.contains_key(&cfg.default_template) && !template_names.is_empty() {
            result.warn(format!(
                "config.kdl: default-template '{}' does not exist",
                cfg.default_template
            ));
        }
    }

    // Pool sanity checks
    for (pname, pool) in &pools {
        // Gateway in network
        if !pool.network.contains(&pool.gateway) {
            result.error(format!(
                "pools/{pname}.kdl: gateway {} is not in network {}",
                pool.gateway, pool.network
            ));
        }

        // Range/addresses within network
        match &pool.source {
            crate::pool::AddressSource::Range { start, end } => {
                if !pool.network.contains(start) {
                    result.error(format!(
                        "pools/{pname}.kdl: range-start {start} is not in network {}",
                        pool.network
                    ));
                }
                if !pool.network.contains(end) {
                    result.error(format!(
                        "pools/{pname}.kdl: range-end {end} is not in network {}",
                        pool.network
                    ));
                }
                if u32::from(*start) > u32::from(*end) {
                    result.error(format!(
                        "pools/{pname}.kdl: range-start {start} is after range-end {end}"
                    ));
                }
            }
            crate::pool::AddressSource::List(addrs) => {
                for addr in addrs {
                    if !pool.network.contains(addr) {
                        result.error(format!(
                            "pools/{pname}.kdl: address {addr} is not in network {}",
                            pool.network
                        ));
                    }
                }
            }
        }

        // Pool utilization warning
        let used: usize = zones
            .iter()
            .flat_map(|z| &z.nets)
            .filter_map(|n| {
                n.address
                    .split('/')
                    .next()
                    .and_then(|s| s.parse::<Ipv4Addr>().ok())
            })
            .filter(|ip| pool.network.contains(ip))
            .count();
        let total = pool.total_addresses() as usize;
        if total > 0 {
            let pct = (used * 100) / total;
            if pct >= 90 {
                result.warn(format!(
                    "pools/{pname}.kdl: {used}/{total} addresses allocated ({pct}%)"
                ));
            }
        }
    }

    // Duplicate IP check across all zones
    let mut ip_owners: HashMap<Ipv4Addr, Vec<String>> = HashMap::new();
    for z in &zones {
        for net in &z.nets {
            if let Some(ip) = net
                .address
                .split('/')
                .next()
                .and_then(|s| s.parse::<Ipv4Addr>().ok())
            {
                ip_owners
                    .entry(ip)
                    .or_default()
                    .push(format!("{}:{}", z.name, net.name));
            }
        }
    }
    for (ip, owners) in &ip_owners {
        if owners.len() > 1 {
            result.error(format!(
                "zones: duplicate IP {ip} allocated to: {}",
                owners.join(", ")
            ));
        }
    }

    // Print summary
    println!();
    if result.warnings.is_empty() && result.errors.is_empty() {
        println!("No issues found.");
    } else {
        for w in &result.warnings {
            println!("  warning: {w}");
        }
        for e in &result.errors {
            println!("  error: {e}");
        }
        println!();
        println!(
            "{} error(s), {} warning(s)",
            result.errors.len(),
            result.warnings.len()
        );
    }

    Ok(result.errors.is_empty())
}

fn validate_config(cfg: &Config, _registry: &Path, result: &mut ValidationResult) {
    // Check zonepath prefix is absolute
    if !cfg.zonepath_prefix.starts_with('/') {
        result.warn(format!(
            "config.kdl: zonepath-prefix '{}' is not an absolute path",
            cfg.zonepath_prefix
        ));
    }
}
