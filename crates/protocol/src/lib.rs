pub const INITIALIZE: &str = "initialize";
pub const SESSION_LIST: &str = "session/list";
pub const SESSION_RESUME: &str = "session/resume";
pub const DEFAULT_INITIALIZE_TIMEOUT_MS: u64 = 2000;

/// ACP protocol version implemented by this client.
pub const PROTOCOL_VERSION: u64 = 1;

/// Message a node signs when joining: the admission token is one-time and
/// delivered out of band, and the signature proves possession of the key that
/// owns the advertised fingerprint.
pub fn join_signing_payload(token: &str) -> String {
    format!("foundry-node-join:{token}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_payload_binds_the_token() {
        assert_eq!(join_signing_payload("abc"), "foundry-node-join:abc");
        assert_ne!(join_signing_payload("abc"), join_signing_payload("abd"));
    }
}
