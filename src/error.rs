use miette::Diagnostic;
use thiserror::Error;

#[derive(Debug, Error, Diagnostic)]
#[allow(unused_assignments, dead_code)]
pub enum ZmgrError {
    #[error("Registry not initialized at {path}")]
    #[diagnostic(
        code(zmgr::not_initialized),
        help("Run `zmgr init` to create the registry structure at {path}")
    )]
    NotInitialized { path: String },

    #[error("Registry already exists at {path}")]
    #[diagnostic(
        code(zmgr::already_initialized),
        help("The registry is already set up. Use `zmgr init --force` to reinitialize.")
    )]
    AlreadyInitialized { path: String },

    #[error("Zone '{name}' already exists in registry")]
    #[diagnostic(
        code(zmgr::zone::exists),
        help("Use `zmgr destroy {name}` first, or choose a different name.")
    )]
    ZoneExists { name: String },

    #[error("Zone '{name}' not found in registry")]
    #[diagnostic(
        code(zmgr::zone::not_found),
        help("Run `zmgr list` to see managed zones, or `zmgr import` to import existing zones.")
    )]
    ZoneNotFound { name: String },

    #[error("Template '{name}' not found")]
    #[diagnostic(
        code(zmgr::template::not_found),
        help("Run `zmgr template list` to see available templates.")
    )]
    TemplateNotFound { name: String },

    #[error("Pool '{name}' not found")]
    #[diagnostic(
        code(zmgr::pool::not_found),
        help("Run `zmgr pool list` to see available pools.")
    )]
    PoolNotFound { name: String },

    #[error("No free addresses in pool '{pool}'")]
    #[diagnostic(
        code(zmgr::ipam::exhausted),
        help("All addresses in pool '{pool}' ({range_start} - {range_end}) are allocated. \
              Destroy unused zones or expand the pool range.")
    )]
    PoolExhausted {
        pool: String,
        range_start: String,
        range_end: String,
    },

    #[error("Failed to parse KDL file: {path}")]
    #[diagnostic(code(zmgr::kdl::parse))]
    KdlParse {
        path: String,
        #[source]
        source: kdl::KdlError,
    },

    #[error("Missing required field '{field}' in {context}")]
    #[diagnostic(
        code(zmgr::kdl::missing_field),
        help("Add `{field} \"<value>\"` to {context}")
    )]
    MissingField { field: String, context: String },

    #[error("Command failed: {command}")]
    #[diagnostic(code(zmgr::exec::failed))]
    CommandFailed {
        command: String,
        stderr: String,
        #[help]
        help_msg: String,
    },

    #[error(transparent)]
    #[diagnostic(code(zmgr::io))]
    Io(#[from] std::io::Error),
}

pub type Result<T> = miette::Result<T>;
