// thiserror derive generates false-positive unused_assignments warnings
// for fields used in #[error("...{field}...")] format strings
#![allow(unused_assignments)]

mod config;
mod error;
mod exec;
mod import;
mod kdl_util;
mod pool;
mod publisher;
mod template;
mod zone;

use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::path::Path;

use clap::{Parser, Subcommand};

use crate::config::Config;
use crate::error::{Result, ZmgrError};
use crate::pool::Pool;
use crate::publisher::Publisher;
use crate::template::Template;
use crate::zone::{Zone, ZoneNet};

#[derive(Parser)]
#[command(name = "zmgr", about = "illumos zone manager")]
struct Cli {
    /// Registry path (default: /etc/zmgr)
    #[arg(long, default_value = "/etc/zmgr")]
    registry: String,

    /// Show what would be done without executing system commands
    #[arg(long, short = 'n')]
    dry_run: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize the registry with default templates and pools
    Init {
        /// Overwrite existing registry
        #[arg(long)]
        force: bool,
    },
    /// Create a new zone
    Create {
        /// Zone name
        name: String,
        /// Template to use (default from config)
        #[arg(short, long)]
        template: Option<String>,
    },
    /// Destroy a managed zone
    Destroy {
        /// Zone name
        name: String,
    },
    /// List managed zones
    List,
    /// Show zone status (registry + system state)
    Status {
        /// Zone name (omit for all)
        name: Option<String>,
    },
    /// Import existing zones into the registry
    Import {
        /// Only import this specific zone
        name: Option<String>,
    },
    /// Manage templates
    Template {
        #[command(subcommand)]
        action: TemplateAction,
    },
    /// Manage IPAM pools
    Pool {
        #[command(subcommand)]
        action: PoolAction,
    },
    /// Manage IPS publishers
    Publisher {
        #[command(subcommand)]
        action: PublisherAction,
    },
}

#[derive(Subcommand)]
enum TemplateAction {
    /// List available templates
    List,
    /// Show template details
    Show { name: String },
}

#[derive(Subcommand)]
enum PoolAction {
    /// List available pools
    List,
    /// Show pool details and allocations
    Show { name: String },
}

#[derive(Subcommand)]
enum PublisherAction {
    /// List configured publishers
    List,
    /// Add a publisher
    Add {
        /// Publisher name (e.g., openindiana.org)
        name: String,
        /// Origin URL
        origin: String,
    },
    /// Remove a publisher
    Remove {
        /// Publisher filename stem
        name: String,
    },
}

fn main() -> miette::Result<()> {
    let cli = Cli::parse();
    let registry = std::path::PathBuf::from(&cli.registry);

    let dry_run = cli.dry_run;

    match cli.command {
        Commands::Init { force } => cmd_init(&registry, force),
        Commands::Create { name, template } => {
            cmd_create(&registry, &name, template.as_deref(), dry_run)
        }
        Commands::Destroy { name } => cmd_destroy(&registry, &name, dry_run),
        Commands::List => cmd_list(&registry),
        Commands::Status { name } => cmd_status(&registry, name.as_deref()),
        Commands::Import { name } => cmd_import(&registry, name.as_deref()),
        Commands::Template { action } => match action {
            TemplateAction::List => cmd_template_list(&registry),
            TemplateAction::Show { name } => cmd_template_show(&registry, &name),
        },
        Commands::Pool { action } => match action {
            PoolAction::List => cmd_pool_list(&registry),
            PoolAction::Show { name } => cmd_pool_show(&registry, &name),
        },
        Commands::Publisher { action } => match action {
            PublisherAction::List => cmd_publisher_list(&registry),
            PublisherAction::Add { name, origin } => cmd_publisher_add(&registry, &name, &origin),
            PublisherAction::Remove { name } => cmd_publisher_remove(&registry, &name),
        },
    }
}

fn cmd_init(registry: &Path, force: bool) -> Result<()> {
    if registry.join("config.kdl").exists() && !force {
        return Err(ZmgrError::AlreadyInitialized {
            path: registry.display().to_string(),
        }
        .into());
    }

    std::fs::create_dir_all(registry).map_err(ZmgrError::Io)?;
    std::fs::create_dir_all(registry.join("zones")).map_err(ZmgrError::Io)?;

    Config::write_default(registry)?;
    Template::write_defaults(registry)?;
    Pool::write_defaults(registry)?;
    Publisher::write_defaults(registry)?;

    println!("Initialized zmgr registry at {}", registry.display());
    println!("  config.kdl         — global settings");
    println!("  templates/         — zone templates (oi, ofl, router)");
    println!("  pools/             — IPAM pools (internal, ofl, public)");
    println!("  publishers/        — IPS publishers (openindiana)");
    println!("  zones/             — zone registry (empty)");
    Ok(())
}

fn cmd_create(
    registry: &Path,
    name: &str,
    template_name: Option<&str>,
    dry_run: bool,
) -> Result<()> {
    config::ensure_initialized(registry)?;

    if Zone::exists(registry, name) {
        return Err(ZmgrError::ZoneExists {
            name: name.to_string(),
        }
        .into());
    }

    let cfg = Config::load(registry)?;
    let tmpl_name = template_name.unwrap_or(&cfg.default_template);
    let tmpl = Template::load(registry, tmpl_name)?;

    // Collect all allocated IPs across all zones
    let zones = Zone::list(registry)?;
    let used_ips = Zone::all_allocated_ips(&zones);

    // Resolve each network attachment: load pool, allocate IP, name VNIC
    let mut zone_nets = Vec::new();
    for (idx, tnet) in tmpl.nets.iter().enumerate() {
        let pool = Pool::load(registry, &tnet.pool)?;
        let ip = pool.allocate(&used_ips)?;
        let prefix_len = pool.network.prefix_len();
        let address = format!("{ip}/{prefix_len}");
        let vnic = format!("{name}{idx}");
        let gateway = pool.gateway.to_string();
        let stub = pool.stub.clone();

        zone_nets.push((tnet, pool, ZoneNet {
            name: tnet.name.clone(),
            address,
            gateway,
            vnic,
            stub,
        }));
    }

    // Build zonecfg commands
    let autoboot = if tmpl.autoboot { "true" } else { "false" };
    let mut zonecfg_cmds = format!(
        "create -b\n\
         set zonepath={}/{name}\n\
         set brand={}\n\
         set autoboot={autoboot}\n\
         set ip-type={}\n",
        cfg.zonepath_prefix, tmpl.brand, tmpl.ip_type
    );

    for (_, _, znet) in &zone_nets {
        zonecfg_cmds.push_str(&format!(
            "add net\n\
             set physical={}\n\
             set allowed-address={}\n\
             set defrouter={}\n\
             end\n",
            znet.vnic, znet.address, znet.gateway
        ));
    }

    zonecfg_cmds.push_str("verify\ncommit\n");

    if dry_run {
        println!("[dry-run] Would create zone '{name}'");
        println!();
        println!("  template:  {tmpl_name}");
        println!("  brand:     {}", tmpl.brand);
        println!("  zonepath:  {}/{name}", cfg.zonepath_prefix);
        println!("  autoboot:  {}", tmpl.autoboot);
        println!("  networks:  {}", zone_nets.len());
        println!();
        for (tnet, pool, znet) in &zone_nets {
            println!("  net \"{}\" (pool: {})", tnet.name, tnet.pool);
            println!("    address: {}", znet.address);
            println!("    gateway: {}", znet.gateway);
            println!("    vnic:    {} (on stub {})", znet.vnic, pool.stub);
        }
        println!();
        println!("Commands that would be executed:");
        println!();
        for (_, pool, znet) in &zone_nets {
            println!("  dladm create-vnic -l {} {}", pool.stub, znet.vnic);
        }
        println!();
        println!("  zonecfg -z {name} <<EOF");
        for line in zonecfg_cmds.lines() {
            println!("  {line}");
        }
        println!("  EOF");
        println!();
        println!("  zoneadm -z {name} install");
        if tmpl.autoboot {
            println!("  zoneadm -z {name} boot");
        }
        println!();
        println!("Registry entry that would be written:");
        println!("  {}/zones/{name}.kdl", registry.display());
        return Ok(());
    }

    // Create VNICs
    for (_, _, znet) in &zone_nets {
        exec::dladm_create_vnic(&znet.vnic, &znet.stub)?;
    }

    exec::zonecfg_create(name, &zonecfg_cmds)?;
    exec::zoneadm_install(name)?;

    // Write registry entry
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let nets: Vec<ZoneNet> = zone_nets
        .into_iter()
        .map(|(_, _, znet)| znet)
        .collect();
    let zone = Zone {
        name: name.to_string(),
        template: tmpl_name.to_string(),
        nets,
        created: today,
    };
    zone.write(registry)?;

    println!("Created zone '{name}'");
    println!("  template:  {tmpl_name}");
    println!("  brand:     {}", tmpl.brand);
    for net in &zone.nets {
        println!("  net \"{}\":  {} via {} ({})", net.name, net.address, net.vnic, net.gateway);
    }

    if tmpl.autoboot {
        exec::zoneadm_boot(name)?;
        println!("  status:    booted");
    } else {
        println!("  status:    installed (autoboot=false)");
        println!("  hint:      run `zoneadm -z {name} boot` to start");
    }

    Ok(())
}

fn cmd_destroy(registry: &Path, name: &str, dry_run: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let zone = Zone::load(registry, name)?;

    if dry_run {
        println!("[dry-run] Would destroy zone '{name}'");
        println!();
        println!("  template:  {}", zone.template);
        for net in &zone.nets {
            println!("  net \"{}\":  {} via {}", net.name, net.address, net.vnic);
        }
        println!();
        println!("Commands that would be executed:");
        println!();
        println!("  zoneadm -z {name} halt");
        println!("  zoneadm -z {name} uninstall -F");
        println!("  zonecfg -z {name} delete -F");
        for net in &zone.nets {
            println!("  dladm delete-vnic {}", net.vnic);
        }
        println!();
        println!("Registry entry that would be removed:");
        println!("  {}/zones/{name}.kdl", registry.display());
        return Ok(());
    }

    // Halt if running (ignore errors — zone may already be halted)
    let _ = exec::zoneadm_halt(name);

    // Uninstall
    if let Err(e) = exec::zoneadm_uninstall(name) {
        eprintln!("warning: zoneadm uninstall: {e}");
    }

    // Delete zonecfg
    if let Err(e) = exec::zonecfg_delete(name) {
        eprintln!("warning: zonecfg delete: {e}");
    }

    // Delete all VNICs
    for net in &zone.nets {
        if let Err(e) = exec::dladm_delete_vnic(&net.vnic) {
            eprintln!("warning: dladm delete-vnic {}: {e}", net.vnic);
        }
    }

    // Remove from registry
    Zone::delete(registry, name)?;

    println!("Destroyed zone '{name}'");
    Ok(())
}

fn cmd_list(registry: &Path) -> Result<()> {
    config::ensure_initialized(registry)?;

    let zones = Zone::list(registry)?;
    if zones.is_empty() {
        println!("No managed zones. Use `zmgr create <name>` or `zmgr import`.");
        return Ok(());
    }

    println!(
        "{:<20} {:<10} {:<10} {}",
        "NAME", "TEMPLATE", "NETS", "ADDRESSES"
    );
    for z in &zones {
        let addrs: Vec<&str> = z.nets.iter().map(|n| n.address.as_str()).collect();
        println!(
            "{:<20} {:<10} {:<10} {}",
            z.name,
            z.template,
            z.nets.len(),
            addrs.join(", ")
        );
    }
    Ok(())
}

fn cmd_status(registry: &Path, name: Option<&str>) -> Result<()> {
    config::ensure_initialized(registry)?;

    let system_zones = exec::zoneadm_list()?;
    let registry_zones = Zone::list(registry)?;

    if let Some(name) = name {
        let reg = registry_zones.iter().find(|z| z.name == name);
        let sys = system_zones.iter().find(|z| z.name == name);

        match (reg, sys) {
            (Some(r), Some(s)) => {
                println!("Zone: {name}");
                println!("  template:  {}", r.template);
                println!("  brand:     {}", s.brand);
                println!("  state:     {}", s.state);
                println!("  path:      {}", s.path);
                println!("  uuid:      {}", s.uuid);
                println!("  created:   {}", r.created);
                println!("  networks:");
                for net in &r.nets {
                    println!(
                        "    {:<12} {} via {} (gw {})",
                        net.name, net.address, net.vnic, net.gateway
                    );
                }
            }
            (Some(r), None) => {
                println!("Zone: {name} (in registry but not on system)");
                println!("  template:  {}", r.template);
                for net in &r.nets {
                    println!("    {:<12} {}", net.name, net.address);
                }
            }
            (None, Some(s)) => {
                println!("Zone: {name} (on system but not in registry)");
                println!("  brand:     {}", s.brand);
                println!("  state:     {}", s.state);
                println!("  hint:      run `zmgr import {name}` to add to registry");
            }
            (None, None) => {
                return Err(ZmgrError::ZoneNotFound {
                    name: name.to_string(),
                }
                .into());
            }
        }
    } else {
        println!(
            "{:<20} {:<10} {:<12} {:<10} {}",
            "NAME", "TEMPLATE", "STATE", "REGISTRY", "ADDRESSES"
        );

        let mut seen = HashSet::new();

        for r in &registry_zones {
            let state = system_zones
                .iter()
                .find(|s| s.name == r.name)
                .map(|s| s.state.as_str())
                .unwrap_or("absent");
            let addrs: Vec<&str> = r.nets.iter().map(|n| n.address.as_str()).collect();
            println!(
                "{:<20} {:<10} {:<12} {:<10} {}",
                r.name, r.template, state, "yes", addrs.join(", ")
            );
            seen.insert(r.name.clone());
        }

        for s in &system_zones {
            if !seen.contains(&s.name) && s.brand != "bhyve" {
                println!(
                    "{:<20} {:<10} {:<12} {:<10} {}",
                    s.name, s.brand, s.state, "no", "-"
                );
            }
        }
    }

    Ok(())
}

fn cmd_import(registry: &Path, name: Option<&str>) -> Result<()> {
    config::ensure_initialized(registry)?;

    let imported = import::import_zones(registry, name)?;

    if imported.is_empty() {
        if let Some(name) = name {
            println!("Zone '{name}' not found on system or already in registry.");
        } else {
            println!("No new zones to import.");
        }
    } else {
        for z in &imported {
            println!("Imported zone '{z}'");
        }
    }

    Ok(())
}

fn cmd_template_list(registry: &Path) -> Result<()> {
    config::ensure_initialized(registry)?;

    let names = Template::list(registry)?;
    if names.is_empty() {
        println!("No templates defined.");
        return Ok(());
    }
    for name in &names {
        let tmpl = Template::load(registry, name)?;
        let net_desc: Vec<String> = tmpl
            .nets
            .iter()
            .map(|n| format!("{}:{}", n.name, n.pool))
            .collect();
        println!(
            "{:<10} brand={:<10} nets={:<25} autoboot={}",
            name,
            tmpl.brand,
            net_desc.join(","),
            tmpl.autoboot
        );
    }
    Ok(())
}

fn cmd_template_show(registry: &Path, name: &str) -> Result<()> {
    config::ensure_initialized(registry)?;

    let tmpl = Template::load(registry, name)?;
    println!("Template: {name}");
    println!("  brand:     {}", tmpl.brand);
    println!("  autoboot:  {}", tmpl.autoboot);
    println!("  ip-type:   {}", tmpl.ip_type);
    println!("  networks:");
    for net in &tmpl.nets {
        println!("    {:<12} pool={}", net.name, net.pool);
    }
    Ok(())
}

fn cmd_pool_list(registry: &Path) -> Result<()> {
    config::ensure_initialized(registry)?;

    let names = Pool::list(registry)?;
    if names.is_empty() {
        println!("No pools defined.");
        return Ok(());
    }

    let zones = Zone::list(registry)?;
    let used_ips = Zone::all_allocated_ips(&zones);

    for name in &names {
        let pool = Pool::load(registry, name)?;
        let allocated = used_ips
            .iter()
            .filter(|ip| pool.network.contains(*ip))
            .count();
        let total = pool.total_addresses();
        println!(
            "{:<10} network={:<18} stub={:<12} used={}/{}",
            name, pool.network, pool.stub, allocated, total
        );
    }
    Ok(())
}

fn cmd_pool_show(registry: &Path, name: &str) -> Result<()> {
    config::ensure_initialized(registry)?;

    let pool = Pool::load(registry, name)?;
    let zones = Zone::list(registry)?;

    println!("Pool: {name}");
    println!("  network:     {}", pool.network);
    println!("  gateway:     {}", pool.gateway);
    println!("  stub:        {}", pool.stub);
    println!("  addresses:   {}", pool.source_description());

    // Find allocations: zone nets whose IP falls in this pool
    let mut allocations = Vec::new();
    for z in &zones {
        for net in &z.nets {
            if let Some(ip) = net
                .address
                .split('/')
                .next()
                .and_then(|s| s.parse::<Ipv4Addr>().ok())
            {
                if pool.network.contains(&ip) {
                    allocations.push((&z.name, &net.name, &net.address));
                }
            }
        }
    }

    if allocations.is_empty() {
        println!("  allocations: none");
    } else {
        println!("  allocations:");
        for (zone_name, net_name, addr) in &allocations {
            println!("    {addr} -> {zone_name} ({net_name})");
        }
    }

    Ok(())
}

fn cmd_publisher_list(registry: &Path) -> Result<()> {
    config::ensure_initialized(registry)?;

    let names = Publisher::list(registry)?;
    if names.is_empty() {
        println!("No publishers configured.");
        return Ok(());
    }
    for name in &names {
        let pub_ = Publisher::load(registry, name)?;
        println!("{:<30} {}", pub_.name, pub_.origin);
    }
    Ok(())
}

fn cmd_publisher_add(registry: &Path, name: &str, origin: &str) -> Result<()> {
    config::ensure_initialized(registry)?;
    Publisher::add(registry, name, origin)?;
    println!("Added publisher '{name}' -> {origin}");
    Ok(())
}

fn cmd_publisher_remove(registry: &Path, name: &str) -> Result<()> {
    config::ensure_initialized(registry)?;
    Publisher::remove(registry, name)?;
    println!("Removed publisher '{name}'");
    Ok(())
}
