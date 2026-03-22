use std::path::Path;

use crate::error::{Result, ZmgrError};
use crate::kdl_util;

/// Global zmgr configuration.
pub struct Config {
    pub zonepath_prefix: String,
    pub default_template: String,
}

impl Config {
    pub fn load(registry: &Path) -> Result<Self> {
        let path = registry.join("config.kdl");
        let doc = kdl_util::read_document(&path)?;

        let zonepath_prefix = kdl_util::get_string(&doc, "zonepath-prefix")
            .unwrap_or_else(|| "/zones".to_string());
        let default_template = kdl_util::get_string(&doc, "default-template")
            .unwrap_or_else(|| "oi".to_string());

        Ok(Config {
            zonepath_prefix,
            default_template,
        })
    }

    pub fn write_default(registry: &Path) -> Result<()> {
        let content = r#"zonepath-prefix "/zones"
default-template "oi"
"#;
        let path = registry.join("config.kdl");
        std::fs::write(&path, content).map_err(ZmgrError::Io)?;
        Ok(())
    }
}

pub fn ensure_initialized(registry: &Path) -> Result<()> {
    if !registry.join("config.kdl").exists() {
        return Err(ZmgrError::NotInitialized {
            path: registry.display().to_string(),
        }
        .into());
    }
    Ok(())
}
