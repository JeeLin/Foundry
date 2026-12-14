use include_dir::{include_dir, Dir};

/// Web session lifetime shared by server-side expiry and browser cookie age.
/// Stored as milliseconds because expiry uses Unix millis; HTTP converts it to
/// whole seconds for `Max-Age`.
pub const SESSION_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

pub mod auth;
pub mod git;
pub mod http;
pub mod ingress;
pub mod scheduling;

static WEB_DIST: Dir<'_> = include_dir!("$FD_WEB_DIST");

/// Returns the bytes of the embedded `index.html`, when present.
pub fn index_html() -> Option<&'static [u8]> {
    asset("index.html")
}

/// Returns the bytes of an embedded asset by its relative path, when present.
pub fn asset(path: &str) -> Option<&'static [u8]> {
    WEB_DIST.get_file(path).map(|file| file.contents())
}

#[cfg(test)]
mod tests {
    use super::{asset, index_html, SESSION_TTL_MS};

    #[test]
    fn index_html_is_present_and_non_empty() {
        let html = index_html().expect("index.html should be embedded");
        assert!(!html.is_empty());
    }

    #[test]
    fn asset_finds_index_html() {
        let html = asset("index.html").expect("index.html should be an embedded asset");
        assert!(!html.is_empty());
    }

    #[test]
    fn asset_returns_none_for_missing_file() {
        assert!(asset("definitely-missing-file").is_none());
    }

    #[test]
    fn session_ttl_is_seven_days_in_milliseconds() {
        // Independent golden value: deliberately NOT derived from the
        // definition of SESSION_TTL_MS. Changing the constant must require a
        // conscious update here instead of silently passing the same formula.
        assert_eq!(SESSION_TTL_MS, 604_800_000);
    }
}
