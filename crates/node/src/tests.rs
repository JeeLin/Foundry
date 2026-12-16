//! Shared test fixtures for the node crate's `#[cfg(test)]` suites.
//!
//! The probe and wire test modules both spawn throwaway mock agents; the
//! helpers below were previously mirrored verbatim in both files (guarded
//! by the former scripts/check.sh C9 drift gate) and are now converged to
//! this single `#[cfg(test)]`-gated module (v0.11.1 round-5 L156 fix).
//! Editing a helper here touches both suites at once; the duplicated
//! mirror and its C9 gate are gone.

pub mod testsupport {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[cfg(unix)]
    pub fn make_script_executable(path: &std::path::Path) {
        let mut permissions = std::fs::metadata(path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).expect("chmod script");
    }
    #[cfg(not(unix))]
    pub fn make_script_executable(_path: &std::path::Path) {}
    /// Name used for a runnable agent fixture. Only Windows needs the suffix:
    /// `CreateProcess` resolves the executable by extension, so a suffix-less
    /// file is rejected with `%1 is not a valid Win32 application` (os error
    /// 193) no matter which permissions it has.
    /// Uppercase `.CMD` matches the case of the PATHEXT candidate returned by
    /// [`bin_candidates`], so `find_bin("name", path)` resolves to the exact
    /// written path even on the case-insensitive Windows filesystem.
    #[cfg(windows)]
    pub fn script_name(name: &str) -> String {
        format!("{name}.CMD")
    }
    #[cfg(not(windows))]
    pub fn script_name(name: &str) -> String {
        name.to_owned()
    }
    /// Fixture body for a runnable agent on Windows. `cmd.exe` needs `@echo off`;
    /// POSIX-only body commands are translated first (see [`cmd_fixture_body`]).
    ///
    /// IMPORTANT: never use `type con` here. `con` is the console device on
    /// Windows and ignores redirected stdin, so with a pipe or `Stdio::null()`
    /// it waits for keyboard input forever (observed as a hung test on the
    /// GitHub `windows-latest` runner). Windows fixtures never drain stdin:
    /// since `fc0e4fd` the probe keeps stdin open until the initialize
    /// response arrives, so a drain-to-EOF wrapper waits forever. The one
    /// request line below is simply left unconsumed (the probe closes the
    /// pipe after its response), which is exactly what `head -n 1 >/dev/null`
    /// never needed either.
    pub fn windows_script_body(body: &str) -> String {
        format!("@echo off\r\n{}\r\n", cmd_fixture_body(body))
    }
    #[cfg(windows)]
    pub fn script_body(body: &str) -> String {
        windows_script_body(body)
    }
    #[cfg(not(windows))]
    pub fn script_body(body: &str) -> String {
        format!("#!/bin/sh\n{body}\n")
    }
    /// Translate a POSIX-authored fixture body into equivalent `cmd.exe`
    /// commands. Fixtures are written once in shell syntax and shared by both
    /// platforms; four constructs do not carry over to `cmd.exe`:
    ///   * `head -n 1 >/dev/null; ` reads one stdin line — dropped: Windows
    ///     fixtures leave stdin unconsumed (see [`windows_script_body`]).
    ///
    ///   * `; ` is not a command separator in `cmd.exe` — use a newline.
    ///
    ///   * `echo 'x'` prints the quotes literally — strip them.
    ///
    ///   * `sleep 30` does not exist — `ping` is a portable delay.
    ///
    /// Pure string substitution so the rendering is unit-testable on any host;
    /// the Windows runner still executes the generated script for real.
    pub fn cmd_fixture_body(body: &str) -> String {
        body.replace("head -n 1 >/dev/null; ", "")
            .replace("; ", "\r\n")
            .replace('\'', "")
            .replace("sleep 30", "ping -n 31 127.0.0.1 >nul")
    }
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    pub struct ScanTmp {
        pub dir: PathBuf,
    }
    impl ScanTmp {
        pub fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "fdnode-scan-{}-{}",
                std::process::id(),
                NEXT_TMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self { dir }
        }

        pub fn write_script(&self, name: &str, body: &str) -> String {
            let path = self.dir.join(script_name(name));
            fs::write(&path, script_body(body)).expect("write script");
            make_script_executable(&path);
            path.to_string_lossy().into_owned()
        }

        /// Write an interactive mock agent that keeps stdin available.
        pub fn write_interactive_script(&self, name: &str, body: &str) -> String {
            let path = self.dir.join(script_name(name));
            fs::write(&path, interactive_script_body(body)).expect("write script");
            make_script_executable(&path);
            path.to_string_lossy().into_owned()
        }

        pub fn path(&self) -> String {
            self.dir.to_string_lossy().into_owned()
        }
    }
    impl Drop for ScanTmp {
        fn drop(&mut self) {
            // Cleanup failure only leaks a temp dir into $TMPDIR; report it
            // descriptively instead of swallowing the error silently.
            if let Err(error) = fs::remove_dir_all(&self.dir) {
                eprintln!(
                    "node: removing scan temp dir {} failed: {error}",
                    self.dir.display()
                );
            }
        }
    }
    pub const READY_RESPONSE: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false},"sessionCapabilities":{"list":{},"resume":{}}}}}"#;

    /// Fixture body for a long-lived interactive agent that reads JSON-RPC
    /// requests from stdin and answers on stdout (wire suite's
    /// `write_interactive_script`); kept here with the shared `ScanTmp`.
    #[cfg(windows)]
    pub fn interactive_script_body(body: &str) -> String {
        let normalized = body.replace("\r\n", "\n").replace('\n', "\r\n");
        format!("@echo off\r\n{normalized}\r\n")
    }
    #[cfg(not(windows))]
    pub fn interactive_script_body(body: &str) -> String {
        format!("#!/bin/sh\n{body}\n")
    }

    /// Shared assertion body for the probe and wire suites: POSIX fixtures
    /// translate into equivalent `cmd.exe` commands (stdin drain dropped,
    /// `;` split, quotes stripped, `sleep 30` replaced by `ping`).
    pub fn assert_cmd_fixture_body_translates_posix_fixtures() {
        // ready response: drop the one-line stdin read and the single quotes
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; echo '{\"ok\":true}'"),
            "echo {\"ok\":true}"
        );
        // nonzero exit: `;` becomes a real command separator
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; echo '{\"ok\":true}'; exit 7"),
            "echo {\"ok\":true}\r\nexit 7"
        );
        // malformed json fixture
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; echo 'not json'"),
            "echo not json"
        );
        // exit-only fixture: nothing to translate but the drain
        assert_eq!(cmd_fixture_body("head -n 1 >/dev/null; exit 0"), "exit 0");
        // hung/timeout fixtures: sleep has a portable replacement
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; sleep 30"),
            "ping -n 31 127.0.0.1 >nul"
        );
        // stdin-closed fixture: passes through unchanged
        assert_eq!(cmd_fixture_body("echo never-runs"), "echo never-runs");
    }

    /// Shared assertion body for the probe and wire suites: a Windows
    /// fixture leaves stdin unconsumed (the probe holds stdin open until
    /// the initialize response arrives) and never drains via `type con`.
    pub fn assert_windows_script_body_leaves_stdin_unconsumed() {
        let body = windows_script_body("head -n 1 >/dev/null; echo '{\"ok\":true}'");
        // No stdin drain: the probe holds stdin open until the response, so
        // a drain-to-EOF wrapper would deadlock the fixture (fc0e4fd).
        assert!(body.starts_with("@echo off\r\n"));
        assert!(
            !body.contains("find /v"),
            "stdin drain-to-EOF deadlocks the probe"
        );
        assert!(body.contains("echo {\"ok\":true}"));
        // Regression: `type con` reads the console and hangs under a pipe/null
        // stdin on windows-latest; it must never appear in a fixture.
        assert!(!body.contains("type con"), "console device drain hangs");
    }
}
