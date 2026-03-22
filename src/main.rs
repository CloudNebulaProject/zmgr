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
mod validate;
mod zone;

use std::collections::HashSet;
use std::io::{IsTerminal, Write};
use std::net::Ipv4Addr;
use std::path::Path;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;

use crate::config::Config;
use crate::error::{Result, ZmgrError};
use crate::pool::Pool;
use crate::publisher::Publisher;
use crate::template::Template;
use crate::zone::{Zone, ZoneNet};

#[derive(Parser)]
#[command(name = "zmgr", version, about = "illumos zone manager")]
struct Cli {
    /// Registry path (default: /etc/zmgr)
    #[arg(long, default_value = "/etc/zmgr")]
    registry: String,

    /// Show what would be done without executing system commands
    #[arg(long, short = 'n')]
    dry_run: bool,

    /// Skip confirmation prompts (for scripting)
    #[arg(long, short = 'y')]
    yes: bool,

    /// Output in JSON format (for scripting)
    #[arg(long)]
    json: bool,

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
    /// Boot a zone
    Boot {
        /// Zone name
        name: String,
    },
    /// Halt a zone
    Halt {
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
    /// Validate registry configuration
    Validate,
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
    /// Generate shell completions
    Completions {
        /// Shell to generate completions for
        shell: Shell,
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
    let yes = cli.yes;
    let json = cli.json;

    match cli.command {
        Commands::Init { force } => cmd_init(&registry, force),
        Commands::Create { name, template } => {
            cmd_create(&registry, &name, template.as_deref(), dry_run)
        }
        Commands::Destroy { name } => cmd_destroy(&registry, &name, dry_run, yes),
        Commands::Boot { name } => cmd_boot(&registry, &name),
        Commands::Halt { name } => cmd_halt(&registry, &name),
        Commands::List => cmd_list(&registry, json),
        Commands::Status { name } => cmd_status(&registry, name.as_deref(), json),
        Commands::Import { name } => cmd_import(&registry, name.as_deref()),
        Commands::Validate => cmd_validate(&registry),
        Commands::Template { action } => match action {
            TemplateAction::List => cmd_template_list(&registry, json),
            TemplateAction::Show { name } => cmd_template_show(&registry, &name, json),
        },
        Commands::Pool { action } => match action {
            PoolAction::List => cmd_pool_list(&registry, json),
            PoolAction::Show { name } => cmd_pool_show(&registry, &name, json),
        },
        Commands::Publisher { action } => match action {
            PublisherAction::List => cmd_publisher_list(&registry, json),
            PublisherAction::Add { name, origin } => cmd_publisher_add(&registry, &name, &origin),
            PublisherAction::Remove { name } => cmd_publisher_remove(&registry, &name),
        },
        Commands::Completions { shell } => {
            clap_complete::generate(
                shell,
                &mut Cli::command(),
                "zmgr",
                &mut std::io::stdout(),
            );
            Ok(())
        }
    }
}

// --- Confirmation helpers ---

/// Ask the user to type the zone name to confirm a destructive operation.
/// Returns Ok(true) if confirmed, Ok(false) if declined.
fn confirm_destroy(name: &str, zone: &Zone) -> Result<bool> {
    if !std::io::stdin().is_terminal() {
        eprintln!("error: destructive operation requires --yes (-y) in non-interactive mode");
        return Ok(false);
    }

    println!("Zone '{name}' will be permanently destroyed:");
    for net in &zone.nets {
        println!("  net \"{}\": {} via {}", net.name, net.address, net.vnic);
    }
    println!();
    println!("  - zoneadm halt + uninstall");
    println!("  - zonecfg delete");
    for net in &zone.nets {
        println!("  - dladm delete-vnic {}", net.vnic);
    }
    println!("  - remove registry entry");
    println!();
    print!("Type zone name to confirm: ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;

    let mut input = String::new();
    std::io::stdin()
        .read_line(&mut input)
        .map_err(ZmgrError::Io)?;

    Ok(input.trim() == name)
}

// --- Commands ---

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

        zone_nets.push((
            tnet,
            pool,
            ZoneNet {
                name: tnet.name.clone(),
                address,
                gateway,
                vnic,
                stub,
            },
        ));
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
        println!();
        println!("Note: IP allocation is tentative. Actual address may differ if");
        println!("other zones are created first.");
        return Ok(());
    }

    // --- Execute with step-by-step progress ---

    let total_steps = zone_nets.len() + 3 + if tmpl.autoboot { 1 } else { 0 };
    let mut step = 0;

    println!("Creating zone '{name}' (template: {tmpl_name})...");

    // Track created VNICs for rollback
    let mut created_vnics: Vec<String> = Vec::new();

    // Create VNICs
    for (_, _, znet) in &zone_nets {
        step += 1;
        print!("  [{step}/{total_steps}] Creating VNIC {} on {}... ", znet.vnic, znet.stub);
        std::io::stdout().flush().map_err(ZmgrError::Io)?;
        match exec::dladm_create_vnic(&znet.vnic, &znet.stub) {
            Ok(()) => {
                println!("done");
                created_vnics.push(znet.vnic.clone());
            }
            Err(e) => {
                println!("FAILED");
                print_partial_failure(name, &created_vnics, false, false);
                return Err(e);
            }
        }
    }

    // Configure zone
    step += 1;
    print!("  [{step}/{total_steps}] Configuring zone via zonecfg... ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;
    match exec::zonecfg_create(name, &zonecfg_cmds) {
        Ok(()) => println!("done"),
        Err(e) => {
            println!("FAILED");
            print_partial_failure(name, &created_vnics, false, false);
            return Err(e);
        }
    }

    // Install zone
    step += 1;
    print!("  [{step}/{total_steps}] Installing zone (this may take a while)... ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;
    match exec::zoneadm_install(name) {
        Ok(()) => println!("done"),
        Err(e) => {
            println!("FAILED");
            print_partial_failure(name, &created_vnics, true, false);
            return Err(e);
        }
    }

    // Write registry entry
    step += 1;
    print!("  [{step}/{total_steps}] Writing registry entry... ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let nets: Vec<ZoneNet> = zone_nets.into_iter().map(|(_, _, znet)| znet).collect();
    let zone = Zone {
        name: name.to_string(),
        template: tmpl_name.to_string(),
        nets,
        created: today,
    };
    zone.write(registry)?;
    println!("done");

    // Boot if autoboot
    if tmpl.autoboot {
        step += 1;
        print!("  [{step}/{total_steps}] Booting zone... ");
        std::io::stdout().flush().map_err(ZmgrError::Io)?;
        exec::zoneadm_boot(name)?;
        println!("done");
    }

    println!();
    println!("Zone '{name}' created successfully.");
    for net in &zone.nets {
        println!(
            "  net \"{}\": {} via {} (gw {})",
            net.name, net.address, net.vnic, net.gateway
        );
    }

    Ok(())
}

/// Print cleanup guidance after a partial failure during create.
fn print_partial_failure(
    name: &str,
    created_vnics: &[String],
    zone_configured: bool,
    zone_installed: bool,
) {
    eprintln!();
    eprintln!("Partial state left behind:");
    if zone_installed {
        eprintln!("  - zone '{name}' is installed");
    }
    if zone_configured {
        eprintln!("  - zone '{name}' is configured in zonecfg");
    }
    for vnic in created_vnics {
        eprintln!("  - VNIC '{vnic}' was created");
    }
    eprintln!();
    eprintln!("To clean up manually:");
    if zone_installed {
        eprintln!("  zoneadm -z {name} uninstall -F");
    }
    if zone_configured {
        eprintln!("  echo 'delete -F' | zonecfg -z {name}");
    }
    for vnic in created_vnics {
        eprintln!("  dladm delete-vnic {vnic}");
    }
}

fn cmd_destroy(registry: &Path, name: &str, dry_run: bool, yes: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let zone = Zone::load(registry, name)?;

    if dry_run {
        println!("[dry-run] Would destroy zone '{name}'");
        println!();
        println!("  template:  {}", zone.template);
        for net in &zone.nets {
            println!("  net \"{}\": {} via {}", net.name, net.address, net.vnic);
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

    // Require confirmation unless --yes
    if !yes {
        if !confirm_destroy(name, &zone)? {
            println!("Aborted.");
            return Ok(());
        }
        println!();
    }

    let vnic_count = zone.nets.len();
    let total_steps = 3 + vnic_count + 1; // halt+uninstall+zonecfg + vnics + registry
    let mut step = 0;

    println!("Destroying zone '{name}'...");

    // Halt
    step += 1;
    print!("  [{step}/{total_steps}] Halting zone... ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;
    match exec::zoneadm_halt(name) {
        Ok(()) => println!("done"),
        Err(_) => println!("skipped (not running)"),
    }

    // Uninstall
    step += 1;
    print!("  [{step}/{total_steps}] Uninstalling zone... ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;
    match exec::zoneadm_uninstall(name) {
        Ok(()) => println!("done"),
        Err(e) => {
            println!("warning");
            eprintln!("    {e}");
        }
    }

    // Delete zonecfg
    step += 1;
    print!("  [{step}/{total_steps}] Deleting zone configuration... ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;
    match exec::zonecfg_delete(name) {
        Ok(()) => println!("done"),
        Err(e) => {
            println!("warning");
            eprintln!("    {e}");
        }
    }

    // Delete VNICs
    for net in &zone.nets {
        step += 1;
        print!("  [{step}/{total_steps}] Deleting VNIC {}... ", net.vnic);
        std::io::stdout().flush().map_err(ZmgrError::Io)?;
        match exec::dladm_delete_vnic(&net.vnic) {
            Ok(()) => println!("done"),
            Err(e) => {
                println!("warning");
                eprintln!("    {e}");
            }
        }
    }

    // Remove from registry
    step += 1;
    print!("  [{step}/{total_steps}] Removing registry entry... ");
    std::io::stdout().flush().map_err(ZmgrError::Io)?;
    Zone::delete(registry, name)?;
    println!("done");

    println!();
    println!("Zone '{name}' destroyed.");
    Ok(())
}

fn cmd_boot(registry: &Path, name: &str) -> Result<()> {
    config::ensure_initialized(registry)?;
    if !Zone::exists(registry, name) {
        return Err(ZmgrError::ZoneNotFound {
            name: name.to_string(),
        }
        .into());
    }
    exec::zoneadm_boot(name)?;
    println!("Zone '{name}' booted.");
    Ok(())
}

fn cmd_halt(registry: &Path, name: &str) -> Result<()> {
    config::ensure_initialized(registry)?;
    if !Zone::exists(registry, name) {
        return Err(ZmgrError::ZoneNotFound {
            name: name.to_string(),
        }
        .into());
    }
    exec::zoneadm_halt(name)?;
    println!("Zone '{name}' halted.");
    Ok(())
}

// --- Table helper ---

/// Print a table with auto-sized columns. Last column is unbounded.
fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    let col_count = headers.len();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.len()).collect();

    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < col_count - 1 {
                // Don't measure last column (unbounded)
                widths[i] = widths[i].max(cell.len());
            }
        }
    }

    // Print header
    for (i, h) in headers.iter().enumerate() {
        if i < col_count - 1 {
            print!("{:<width$}  ", h, width = widths[i]);
        } else {
            print!("{}", h);
        }
    }
    println!();

    // Print rows
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < col_count - 1 {
                print!("{:<width$}  ", cell, width = widths[i]);
            } else {
                print!("{}", cell);
            }
        }
        println!();
    }
}

fn cmd_list(registry: &Path, json: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let zones = Zone::list(registry)?;

    if json {
        let out: Vec<serde_json::Value> = zones
            .iter()
            .map(|z| {
                serde_json::json!({
                    "name": z.name,
                    "template": z.template,
                    "created": z.created,
                    "nets": z.nets.iter().map(|n| serde_json::json!({
                        "name": n.name,
                        "address": n.address,
                        "gateway": n.gateway,
                        "vnic": n.vnic,
                        "stub": n.stub,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

    if zones.is_empty() {
        println!("No managed zones. Use `zmgr create <name>` or `zmgr import`.");
        return Ok(());
    }

    let rows: Vec<Vec<String>> = zones
        .iter()
        .map(|z| {
            let addrs: Vec<&str> = z.nets.iter().map(|n| n.address.as_str()).collect();
            vec![
                z.name.clone(),
                z.template.clone(),
                z.nets.len().to_string(),
                addrs.join(", "),
            ]
        })
        .collect();
    print_table(&["NAME", "TEMPLATE", "NETS", "ADDRESSES"], &rows);
    Ok(())
}

fn cmd_status(registry: &Path, name: Option<&str>, json: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let system_zones = exec::zoneadm_list()?;
    let registry_zones = Zone::list(registry)?;

    if let Some(name) = name {
        let reg = registry_zones.iter().find(|z| z.name == name);
        let sys = system_zones.iter().find(|z| z.name == name);

        if json {
            let mut obj = serde_json::Map::new();
            obj.insert("name".into(), name.into());
            if let Some(r) = reg {
                obj.insert("template".into(), r.template.clone().into());
                obj.insert("created".into(), r.created.clone().into());
                obj.insert("in_registry".into(), true.into());
                let nets: Vec<serde_json::Value> = r.nets.iter().map(|n| serde_json::json!({
                    "name": n.name, "address": n.address,
                    "gateway": n.gateway, "vnic": n.vnic, "stub": n.stub,
                })).collect();
                obj.insert("nets".into(), nets.into());
            } else {
                obj.insert("in_registry".into(), false.into());
            }
            if let Some(s) = sys {
                obj.insert("brand".into(), s.brand.clone().into());
                obj.insert("state".into(), s.state.clone().into());
                obj.insert("path".into(), s.path.clone().into());
                obj.insert("uuid".into(), s.uuid.clone().into());
                obj.insert("on_system".into(), true.into());
            } else {
                obj.insert("on_system".into(), false.into());
            }
            println!("{}", serde_json::to_string_pretty(&serde_json::Value::Object(obj)).unwrap());
            return Ok(());
        }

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
        if json {
            let mut entries = Vec::new();
            let mut seen = HashSet::new();
            for r in &registry_zones {
                let state = system_zones.iter().find(|s| s.name == r.name)
                    .map(|s| s.state.as_str()).unwrap_or("absent");
                entries.push(serde_json::json!({
                    "name": r.name, "template": r.template, "state": state,
                    "in_registry": true,
                    "addresses": r.nets.iter().map(|n| &n.address).collect::<Vec<_>>(),
                }));
                seen.insert(r.name.clone());
            }
            for s in &system_zones {
                if !seen.contains(&s.name) && s.brand != "bhyve" {
                    entries.push(serde_json::json!({
                        "name": s.name, "brand": s.brand, "state": s.state,
                        "in_registry": false,
                    }));
                }
            }
            println!("{}", serde_json::to_string_pretty(&entries).unwrap());
            return Ok(());
        }

        let mut rows = Vec::new();
        let mut seen = HashSet::new();

        for r in &registry_zones {
            let state = system_zones
                .iter()
                .find(|s| s.name == r.name)
                .map(|s| s.state.as_str())
                .unwrap_or("absent");
            let addrs: Vec<&str> = r.nets.iter().map(|n| n.address.as_str()).collect();
            rows.push(vec![
                r.name.clone(),
                r.template.clone(),
                state.to_string(),
                "yes".to_string(),
                addrs.join(", "),
            ]);
            seen.insert(r.name.clone());
        }

        for s in &system_zones {
            if !seen.contains(&s.name) && s.brand != "bhyve" {
                rows.push(vec![
                    s.name.clone(),
                    s.brand.clone(),
                    s.state.clone(),
                    "no".to_string(),
                    "-".to_string(),
                ]);
            }
        }

        print_table(&["NAME", "TEMPLATE", "STATE", "REGISTRY", "ADDRESSES"], &rows);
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

fn cmd_validate(registry: &Path) -> Result<()> {
    config::ensure_initialized(registry)?;

    println!("Validating registry at {}...", registry.display());
    let ok = validate::run(registry)?;

    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

fn cmd_template_list(registry: &Path, json: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let names = Template::list(registry)?;

    if json {
        let mut out = Vec::new();
        for name in &names {
            let tmpl = Template::load(registry, name)?;
            out.push(serde_json::json!({
                "name": name,
                "brand": tmpl.brand,
                "autoboot": tmpl.autoboot,
                "ip_type": tmpl.ip_type,
                "nets": tmpl.nets.iter().map(|n| serde_json::json!({
                    "name": n.name, "pool": n.pool,
                })).collect::<Vec<_>>(),
            }));
        }
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

    if names.is_empty() {
        println!("No templates defined.");
        return Ok(());
    }

    let mut rows = Vec::new();
    for name in &names {
        let tmpl = Template::load(registry, name)?;
        let net_desc: Vec<String> = tmpl
            .nets
            .iter()
            .map(|n| format!("{}:{}", n.name, n.pool))
            .collect();
        rows.push(vec![
            name.clone(),
            tmpl.brand,
            net_desc.join(", "),
            tmpl.autoboot.to_string(),
        ]);
    }
    print_table(&["NAME", "BRAND", "NETS", "AUTOBOOT"], &rows);
    Ok(())
}

fn cmd_template_show(registry: &Path, name: &str, json: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let tmpl = Template::load(registry, name)?;

    if json {
        let out = serde_json::json!({
            "name": name,
            "brand": tmpl.brand,
            "autoboot": tmpl.autoboot,
            "ip_type": tmpl.ip_type,
            "nets": tmpl.nets.iter().map(|n| serde_json::json!({
                "name": n.name, "pool": n.pool,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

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

fn cmd_pool_list(registry: &Path, json: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let names = Pool::list(registry)?;
    let zones = Zone::list(registry)?;
    let used_ips = Zone::all_allocated_ips(&zones);

    if json {
        let mut out = Vec::new();
        for name in &names {
            let pool = Pool::load(registry, name)?;
            let allocated = used_ips.iter().filter(|ip| pool.network.contains(*ip)).count();
            out.push(serde_json::json!({
                "name": name,
                "network": pool.network.to_string(),
                "gateway": pool.gateway.to_string(),
                "stub": pool.stub,
                "allocated": allocated,
                "total": pool.total_addresses(),
            }));
        }
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

    if names.is_empty() {
        println!("No pools defined.");
        return Ok(());
    }

    let mut rows = Vec::new();
    for name in &names {
        let pool = Pool::load(registry, name)?;
        let allocated = used_ips.iter().filter(|ip| pool.network.contains(*ip)).count();
        let total = pool.total_addresses();
        rows.push(vec![
            name.clone(),
            pool.network.to_string(),
            pool.stub.clone(),
            format!("{}/{}", allocated, total),
        ]);
    }
    print_table(&["NAME", "NETWORK", "STUB", "USED"], &rows);
    Ok(())
}

fn cmd_pool_show(registry: &Path, name: &str, json: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let pool = Pool::load(registry, name)?;
    let zones = Zone::list(registry)?;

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

    if json {
        let out = serde_json::json!({
            "name": name,
            "network": pool.network.to_string(),
            "gateway": pool.gateway.to_string(),
            "stub": pool.stub,
            "addresses": pool.source_description(),
            "total": pool.total_addresses(),
            "allocations": allocations.iter().map(|(zn, nn, addr)| serde_json::json!({
                "address": addr, "zone": zn, "net": nn,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

    println!("Pool: {name}");
    println!("  network:     {}", pool.network);
    println!("  gateway:     {}", pool.gateway);
    println!("  stub:        {}", pool.stub);
    println!("  addresses:   {}", pool.source_description());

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

fn cmd_publisher_list(registry: &Path, json: bool) -> Result<()> {
    config::ensure_initialized(registry)?;

    let names = Publisher::list(registry)?;

    if json {
        let mut out = Vec::new();
        for name in &names {
            let pub_ = Publisher::load(registry, name)?;
            out.push(serde_json::json!({
                "name": pub_.name,
                "origin": pub_.origin,
            }));
        }
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

    if names.is_empty() {
        println!("No publishers configured.");
        return Ok(());
    }

    let mut rows = Vec::new();
    for name in &names {
        let pub_ = Publisher::load(registry, name)?;
        rows.push(vec![pub_.name, pub_.origin]);
    }
    print_table(&["NAME", "ORIGIN"], &rows);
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
