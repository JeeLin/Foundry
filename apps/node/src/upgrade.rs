//! Self-upgrade for `fdnode`: the Hub is the version authority, the node
//! downloads the matching binary, verifies its checksum, replaces itself and
//! restarts. The install script only downloads the first copy and starts it.

use sha2::{Digest, Sha256};
use std::path::Path;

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
        _ => !candidate.is_empty() && candidate != current,
    }
}

/// Removes staged/backup files left by a previous replacement. Best effort:
/// an undeletable file (for example the `.old` image still running on
/// Windows) must not stop the node from starting.
pub fn cleanup_leftovers(binary: &Path) {
    for extension in ["old", "bak"] {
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

pub fn target() -> Result<(&'static str, &'static str), String> {
    let platform = map_platform(std::env::consts::OS)
        .ok_or_else(|| format!("unsupported node OS: {}", std::env::consts::OS))?;
    let arch = map_arch(std::env::consts::ARCH)
        .ok_or_else(|| format!("unsupported node architecture: {}", std::env::consts::ARCH))?;
    Ok((platform, arch))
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

/// Fetches the Hub's binary for this platform, verifies its checksum and
/// returns the bytes ready to replace the running executable.
pub async fn download_verified(
    client: &reqwest::Client,
    hub: &str,
    platform: &str,
    arch: &str,
) -> Result<Vec<u8>, String> {
    let binary = client
        .get(binary_url(hub, platform, arch))
        .send()
        .await
        .map_err(|error| format!("node binary download failed: {error}"))?;
    if !binary.status().is_success() {
        return Err(format!(
            "node binary download failed with HTTP {}",
            binary.status()
        ));
    }
    let bytes = binary
        .bytes()
        .await
        .map_err(|error| format!("node binary body failed: {error}"))?;
    let checksum = client
        .get(checksum_url(hub, platform, arch))
        .send()
        .await
        .map_err(|error| format!("node checksum download failed: {error}"))?;
    if !checksum.status().is_success() {
        return Err(format!(
            "node checksum download failed with HTTP {}",
            checksum.status()
        ));
    }
    let text = checksum
        .text()
        .await
        .map_err(|error| format!("node checksum body failed: {error}"))?;
    verify_sha256(&bytes, &text)?;
    Ok(bytes.to_vec())
}

/// Replaces `binary` atomically so a running service keeps its executable
/// until the new copy is fully written and verified.
pub fn replace_binary(binary: &Path, bytes: &[u8]) -> Result<(), String> {
    let directory = binary
        .parent()
        .ok_or_else(|| format!("cannot determine directory for {}", binary.display()))?;
    let staged = directory.join(format!(".fdnode-upgrade-{}", std::process::id()));
    std::fs::write(&staged, bytes)
        .map_err(|error| format!("cannot write {}: {error}", staged.display()))?;
    if binary.exists() {
        let backup = binary.with_extension("bak");
        std::fs::copy(binary, &backup)
            .map_err(|error| format!("cannot back up {}: {error}", binary.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("cannot chmod {}: {error}", staged.display()))?;
    }
    #[cfg(windows)]
    {
        if binary.exists() {
            let old = binary.with_extension("old.exe");
            std::fs::rename(binary, &old)
                .map_err(|error| format!("cannot move running binary aside: {error}"))?;
        }
    }
    std::fs::rename(&staged, binary).map_err(|error| {
        format!(
            "cannot replace {} with {}: {error}",
            binary.display(),
            staged.display()
        )
    })
}

pub async fn self_upgrade(
    client: &reqwest::Client,
    hub: &str,
    binary: &Path,
) -> Result<(), String> {
    let (platform, arch) = target()?;
    let bytes = download_verified(client, hub, platform, arch).await?;
    replace_binary(binary, &bytes)
}
