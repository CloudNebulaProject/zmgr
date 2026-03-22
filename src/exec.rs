use std::process::Command;

use crate::error::{Result, ZmgrError};

/// Run a command and return stdout, or a diagnostic error.
fn run(cmd: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(cmd)
        .args(args)
        .output()
        .map_err(ZmgrError::Io)?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        Err(ZmgrError::CommandFailed {
            command: format!("{cmd} {}", args.join(" ")),
            stderr: stderr.clone(),
            help_msg: format!("Command exited with {}. stderr: {stderr}", output.status),
        }
        .into())
    }
}

/// Pipe input to a command's stdin.
fn run_with_stdin(cmd: &str, args: &[&str], input: &str) -> Result<String> {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ZmgrError::Io)?;

    if let Some(ref mut stdin) = child.stdin {
        stdin.write_all(input.as_bytes()).map_err(ZmgrError::Io)?;
    }

    let output = child.wait_with_output().map_err(ZmgrError::Io)?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        Err(ZmgrError::CommandFailed {
            command: format!("{cmd} {}", args.join(" ")),
            stderr: stderr.clone(),
            help_msg: format!("Command exited with {}. stderr: {stderr}", output.status),
        }
        .into())
    }
}

// --- dladm ---

pub fn dladm_create_vnic(name: &str, stub: &str) -> Result<()> {
    // Check if VNIC already exists
    if dladm_vnic_exists(name)? {
        return Ok(());
    }
    run("dladm", &["create-vnic", "-l", stub, name])?;
    Ok(())
}

pub fn dladm_delete_vnic(name: &str) -> Result<()> {
    if !dladm_vnic_exists(name)? {
        return Ok(());
    }
    run("dladm", &["delete-vnic", name])?;
    Ok(())
}

fn dladm_vnic_exists(name: &str) -> Result<bool> {
    let result = Command::new("dladm")
        .args(["show-vnic", name])
        .output()
        .map_err(ZmgrError::Io)?;
    Ok(result.status.success())
}

// --- zonecfg ---

/// Configure a zone using zonecfg commands piped to stdin.
pub fn zonecfg_create(zone_name: &str, zonecfg_commands: &str) -> Result<()> {
    run_with_stdin("zonecfg", &["-z", zone_name], zonecfg_commands)?;
    Ok(())
}

/// Get zone configuration info.
pub fn zonecfg_info(zone_name: &str) -> Result<String> {
    run("zonecfg", &["-z", zone_name, "info"])
}

/// Delete zone configuration.
pub fn zonecfg_delete(zone_name: &str) -> Result<()> {
    run_with_stdin("zonecfg", &["-z", zone_name], "delete -F\n")?;
    Ok(())
}

// --- zoneadm ---

pub fn zoneadm_install(zone_name: &str) -> Result<()> {
    run("zoneadm", &["-z", zone_name, "install"])?;
    Ok(())
}

pub fn zoneadm_uninstall(zone_name: &str) -> Result<()> {
    run("zoneadm", &["-z", zone_name, "uninstall", "-F"])?;
    Ok(())
}

pub fn zoneadm_boot(zone_name: &str) -> Result<()> {
    run("zoneadm", &["-z", zone_name, "boot"])?;
    Ok(())
}

pub fn zoneadm_halt(zone_name: &str) -> Result<()> {
    run("zoneadm", &["-z", zone_name, "halt"])?;
    Ok(())
}

/// Parsed entry from `zoneadm list -cp`.
#[allow(dead_code)]
pub struct ZoneadmEntry {
    pub id: String,
    pub name: String,
    pub state: String,
    pub path: String,
    pub uuid: String,
    pub brand: String,
    pub ip_type: String,
}

/// List all zones via `zoneadm list -cp`.
pub fn zoneadm_list() -> Result<Vec<ZoneadmEntry>> {
    let output = run("zoneadm", &["list", "-cp"])?;
    let mut entries = Vec::new();

    for line in output.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 7 && fields[1] != "global" {
            entries.push(ZoneadmEntry {
                id: fields[0].to_string(),
                name: fields[1].to_string(),
                state: fields[2].to_string(),
                path: fields[3].to_string(),
                uuid: fields[4].to_string(),
                brand: fields[5].to_string(),
                ip_type: fields[6].to_string(),
            });
        }
    }

    Ok(entries)
}
