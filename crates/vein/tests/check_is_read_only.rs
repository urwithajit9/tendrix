//! `tendrix-vein check` must change nothing (P1-T16a).
//!
//! Its own doc comment says "render and validate, change nothing", and it did
//! not: `load_or_create_credentials` ran before the `check_only` branch, so
//! the command generated service credentials and wrote the token files as a
//! side effect.
//!
//! That is not a tidiness point. The natural thing for an installer to do
//! after editing `site.toml` is run `sudo tendrix-vein check` — and that
//! created `/var/lib/tendrix/vein` owned by **root**, after which the service,
//! running as `tendrix-vein` under `ProtectSystem=strict`, could never write
//! its own credentials again. The hub then failed on every start with
//! "Permission denied" and the other four services failed as dependencies.
//!
//! So: validating is read-only, and this is the test that keeps it so.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// The binary this test was built alongside.
fn vein() -> PathBuf {
    let mut dir = std::env::current_exe().expect("current exe");
    dir.pop(); // deps/
    dir.pop(); // debug/ or release/
    let path = dir.join("tendrix-vein");
    assert!(
        path.exists(),
        "{} is not built; run `cargo build --workspace` first",
        path.display()
    );
    path
}

fn site_toml(dir: &Path) {
    std::fs::create_dir_all(dir.join("etc")).expect("etc");
    std::fs::write(
        dir.join("etc/site.toml"),
        "site_id = \"check\"\nname = \"Check\"\nlat = 0.0\nlon = 0.0\nutc_offset_s = 0\n",
    )
    .expect("site.toml");
}

/// Every path under the state directory, so the test can say *what* appeared
/// rather than only that something did.
fn tree(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p.clone());
            }
            out.push(p.display().to_string());
        }
    }
    out.sort();
    out
}

#[test]
fn check_writes_nothing_to_the_state_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    site_toml(dir.path());
    let var = dir.path().join("var");
    std::fs::create_dir_all(&var).expect("var");

    let out = Command::new(vein())
        .arg("check")
        .env("TENDRIX_ETC", dir.path().join("etc"))
        .env("TENDRIX_VAR", &var)
        .env("TENDRIX_BROKER_ETC", dir.path().join("broker/etc"))
        .env("TENDRIX_BROKER_VAR", dir.path().join("broker/var"))
        .output()
        .expect("run tendrix-vein check");

    let left_behind = tree(&var);
    assert!(
        left_behind.is_empty(),
        "`check` wrote {left_behind:?} — running it as root before the first \
         start is then enough to make the service permanently unable to write \
         its own credentials\nstderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// And it still has to do its job: a configuration the broker would reject
/// must fail the check, or the command is only pretending.
#[test]
fn check_still_rejects_a_configuration_the_broker_would_refuse() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("etc")).expect("etc");
    // A site id that cannot be part of an MQTT topic.
    std::fs::write(
        dir.path().join("etc/site.toml"),
        "site_id = \"bad/id\"\nname = \"Bad\"\nlat = 0.0\nlon = 0.0\nutc_offset_s = 0\n",
    )
    .expect("site.toml");

    let out = Command::new(vein())
        .arg("check")
        .env("TENDRIX_ETC", dir.path().join("etc"))
        .env("TENDRIX_VAR", dir.path().join("var"))
        .env("TENDRIX_BROKER_ETC", dir.path().join("broker/etc"))
        .env("TENDRIX_BROKER_VAR", dir.path().join("broker/var"))
        .output()
        .expect("run tendrix-vein check");
    assert!(
        !out.status.success(),
        "`check` accepted a site id that cannot appear in a topic"
    );
}

/// The failure a person actually sees has to say what went wrong. Vein logged
/// "vein failed" and nothing else: `tracing_journald` stores fields as
/// structured journal fields, so the cause was in `F_ERROR`, invisible to
/// `journalctl -u tendrix-vein` and visible only with `-o json`. An installer
/// debugging a hub that will not start should not need to know that.
#[test]
fn a_fatal_error_says_what_went_wrong_in_the_message_itself() {
    let dir = tempfile::tempdir().expect("tempdir");
    // No site.toml at all.
    std::fs::create_dir_all(dir.path().join("etc")).expect("etc");

    let out = Command::new(vein())
        .arg("check")
        .env("TENDRIX_ETC", dir.path().join("etc"))
        .env("TENDRIX_VAR", dir.path().join("var"))
        .env("RUST_LOG", "info")
        .output()
        .expect("run tendrix-vein check");

    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success());
    assert!(
        said.contains("site.toml"),
        "the failure does not name the file it could not read:\n{said}"
    );
}
