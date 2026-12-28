//! Self-upgrade for `fdnode`: the Hub is the version authority, the node
//! downloads the matching binary, verifies its checksum, replaces itself and
//! restarts. The install script only downloads the first copy and starts it.

use sha2::{Digest, Sha256};
use std::path::Path;

/// Upgrade failures are surfaced to the node loop through `Display`; a
/// dedicated error type keeps `?` on filesystem calls concise.
#[derive(Debug)]
pub struct UpgradeError(String);

impl UpgradeError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for UpgradeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for UpgradeError {}

impl From<std::io::Error> for UpgradeError {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

pub const NODE_VERSION: &str = env!("CARGO_PKG_VERSION");

fn parse_version(value: &str) -> Option<Vec<u64>> {
    let trimmed = value.trim().trim_start_matches('v');
    if trimmed.is_empty() {
        return None;
    }
    let parts = trimmed
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    Some(parts)
}

/// Like REX, only upgrade to a strictly newer semantic version so a node
/// never downgrades itself when it is ahead of the Hub.
pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (parse_version(current), parse_version(candidate)) {
        (Some(current), Some(candidate)) => {
            let length = current.len().max(candidate.len());
            for index in 0..length {
                let left = current.get(index).copied().unwrap_or(0);
                let right = candidate.get(index).copied().unwrap_or(0);
                if left != right {
                    return right > left;
                }
            }
            false
        }
        _ => false,
    }
}

/// Removes staged/backup files left by a previous replacement. Best effort:
/// an undeletable file (for example the `.old` image still running on
/// Windows) must not stop the node from starting.
pub fn cleanup_leftovers(binary: &Path) {
    for extension in ["old", "old.exe", "bak"] {
        let leftover = binary.with_extension(extension);
        if !leftover.exists() {
            continue;
        }
        if let Err(error) = std::fs::remove_file(&leftover) {
            tracing::warn!(%error, path = %leftover.display(), "failed to remove upgrade leftover");
        }
    }
}

pub(crate) fn map_platform(os: &str) -> Option<&'static str> {
    match os {
        "linux" => Some("linux"),
        "macos" => Some("darwin"),
        "windows" => Some("windows"),
        _ => None,
    }
}

pub(crate) fn map_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("amd64"),
        "aarch64" => Some("arm64"),
        _ => None,
    }
}

pub fn target_for(os: &str, arch: &str) -> Result<(&'static str, &'static str), UpgradeError> {
    let platform =
        map_platform(os).ok_or_else(|| UpgradeError::new(format!("unsupported node OS: {os}")))?;
    let arch = map_arch(arch)
        .ok_or_else(|| UpgradeError::new(format!("unsupported node architecture: {arch}")))?;
    Ok((platform, arch))
}

pub fn target() -> Result<(&'static str, &'static str), UpgradeError> {
    target_for(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn binary_url(hub: &str, platform: &str, arch: &str) -> String {
    format!("{hub}/api/node-binary?platform={platform}&arch={arch}")
}

pub fn checksum_url(hub: &str, platform: &str, arch: &str) -> String {
    format!("{hub}/api/node-binary.sha256?platform={platform}&arch={arch}")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn verify_sha256(bytes: &[u8], expected: &str) -> Result<(), String> {
    let expected = expected.trim();
    if expected.is_empty() {
        return Err("Hub returned an empty node binary checksum".to_string());
    }
    if sha256_hex(bytes).eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err("node binary checksum does not match the Hub".to_string())
    }
}

async fn fetch(client: &reqwest::Client, url: &str, what: &str) -> Result<Vec<u8>, UpgradeError> {
    let response = match client.get(url).send().await {
        Ok(response) => response,
        Err(error) => return Err(UpgradeError::new(format!("{what} failed: {error}"))),
    };
    if !response.status().is_success() {
        return Err(UpgradeError::new(format!(
            "{what} failed with HTTP {}",
            response.status()
        )));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|error| UpgradeError::new(format!("{what} body failed: {error}")))
}

/// Fetches the Hub's binary for this platform, verifies its checksum and
/// returns the bytes ready to replace the running executable.
pub async fn download_verified(
    client: &reqwest::Client,
    hub: &str,
    platform: &str,
    arch: &str,
) -> Result<Vec<u8>, UpgradeError> {
    let bytes = fetch(
        client,
        &binary_url(hub, platform, arch),
        "node binary download",
    )
    .await?;
    let checksum = fetch(
        client,
        &checksum_url(hub, platform, arch),
        "node checksum download",
    )
    .await?;
    let text = String::from_utf8_lossy(&checksum);
    verify_sha256(&bytes, &text).map_err(UpgradeError::new)?;
    Ok(bytes)
}

/// Replaces `binary` atomically so a running service keeps its executable
/// until the new copy is fully written and verified.
pub fn replace_binary(binary: &Path, bytes: &[u8]) -> Result<(), UpgradeError> {
    let directory = binary.parent().ok_or_else(|| {
        UpgradeError::new(format!(
            "cannot determine directory for {}",
            binary.display()
        ))
    })?;
    let staged = directory.join(format!(".fdnode-upgrade-{}", std::process::id()));
    std::fs::write(&staged, bytes)?;
    if binary.exists() {
        let backup = binary.with_extension("bak");
        std::fs::copy(binary, &backup)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    {
        if binary.exists() {
            let old = binary.with_extension("old.exe");
            std::fs::rename(binary, &old)?;
        }
    }
    std::fs::rename(&staged, binary)?;
    Ok(())
}

pub async fn self_upgrade(
    client: &reqwest::Client,
    hub: &str,
    binary: &Path,
) -> Result<(), UpgradeError> {
    let (platform, arch) = target()?;
    let bytes = download_verified(client, hub, platform, arch).await?;
    replace_binary(binary, &bytes)
}
