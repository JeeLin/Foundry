//! `fdnode` node process: device identity, hub connection and heartbeat loop.

pub mod materialize;
pub mod probe;
pub mod session;
pub mod task;
pub mod update;
pub mod wire;

/// Shared #[cfg(test)] fixtures for the probe/wire suites (test-only).
#[cfg(test)]
mod tests;

/// Errors reported by the node process.
#[derive(Debug)]
pub enum NodeError {
    /// Device key or hello packet could not be built.
    Identity(String),
    /// Hub address or URL was malformed.
    Address(String),
    /// WebSocket connection or frame I/O failed.
    Transport(String),
    /// Frame encoding or decoding failed.
    Protocol(String),
    /// Task execution or task report construction failed with a readable reason.
    Task(String),
    /// Node update download, verification or state staging failed.
    Update(String),
    /// Worker staged a verified update and handed off to the supervisor.
    UpdateStaged,
}

impl std::fmt::Display for NodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Identity(msg)
            | Self::Address(msg)
            | Self::Transport(msg)
            | Self::Protocol(msg)
            | Self::Task(msg)
            | Self::Update(msg) => write!(f, "{msg}"),
            Self::UpdateStaged => write!(f, "node update staged; supervisor handoff"),
        }
    }
}

impl std::error::Error for NodeError {}

impl From<protocol::ProtocolError> for NodeError {
    fn from(error: protocol::ProtocolError) -> Self {
        Self::Protocol(error.to_string())
    }
}

impl From<identity::IdentityError> for NodeError {
    fn from(error: identity::IdentityError) -> Self {
        Self::Identity(error.to_string())
    }
}

impl From<acp::AcpError> for NodeError {
    fn from(error: acp::AcpError) -> Self {
        Self::Protocol(error.to_string())
    }
}

pub use self::probe::INITIALIZE_TIMEOUT;
pub use self::probe::{
    acp_support_list, agent_support_manifest, find_bin, launch_args_for_bin, scan_agents,
    workspace_config_for_bin, AgentSupport, ProbeResult,
};
pub(crate) use self::probe::{path_env, sanitized_environment};
pub use self::wire::{
    build_hello, connect, heartbeat_frame, hub_config_path, hub_url, hub_url_from, join_frame,
    load_hub_config, parse_hello_ack, parse_join_ack, perform_join, run_node_session,
    save_hub_config, send_heartbeat_loop, wait_for_hello_ack, HubConfig,
};
