//! `trowel bundle` — a diagnostic archive for support (HUB-073).
//!
//! A bundle is made to be **sent to someone**: attached to an email, posted in
//! a thread, handed to whoever is helping. Everything here follows from that.
//!
//! ## Two defences, in this order
//!
//! **An allowlist of files.** Only files this module names are read at all.
//! The alternative — sweep up `/etc/tendrix` and `/var/lib/tendrix` and redact
//! what looks secret — fails in the one direction that matters: a file nobody
//! anticipated (`pollen-refresh-token`, say) ends up in the archive because no
//! pattern matched it. An allowlist fails the other way, and the cost of that
//! failure is "support asks for one more file".
//!
//! **Redaction of what is allowed through.** The allowed files are not
//! themselves secret, but they contain secrets: a cloud endpoint with a
//! password in the URL, a log line carrying a bearer token. So every byte that
//! goes in is passed through [`redact`] first.
//!
//! Files that are *entirely* secret — a DER private key, the token table,
//! Mosquitto's password file — are not redacted. They are not included.
//! Redacting a private key would mean deciding which of its bytes are secret,
//! and the answer is all of them.
//!
//! ## What is deliberately given up
//!
//! The databases are not included. `cambium.db` and `rings.db` say where
//! someone's garden is, when their house is empty (PRD-018's away mode) and
//! what they grow — personal data (SEC-020) that is almost never what a
//! support question needs. If one is needed, the person can be asked.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Context as _;

/// What a redacted value is replaced with. Visible, so a reader can tell the
/// difference between "there was nothing here" and "there was something and
/// you are not seeing it".
pub const REDACTED: &str = "«redacted»";

/// Where a hub keeps its things.
#[derive(Debug, Clone)]
pub struct BundlePaths {
    pub etc: PathBuf,
    pub var: PathBuf,
    pub mosquitto_conf: PathBuf,
}

impl BundlePaths {
    #[must_use]
    pub fn standard() -> Self {
        Self {
            etc: PathBuf::from("/etc/tendrix"),
            var: PathBuf::from("/var/lib/tendrix"),
            mosquitto_conf: PathBuf::from("/etc/mosquitto"),
        }
    }
}

/// What went in and what did not.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub included: Vec<String>,
    /// Named, so the person can see what was held back rather than wonder why
    /// support cannot reproduce the problem.
    pub excluded: Vec<String>,
    pub redactions: usize,
}

/// Builds the archive at `out`.
///
/// # Errors
/// If a source file cannot be read or the archive cannot be written.
pub fn build(paths: &BundlePaths, out: &Path, logs: &str, status: &str) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let file = std::fs::File::create(out).with_context(|| format!("creating {}", out.display()))?;
    let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);

    for (source, name) in allowed(paths, &mut report) {
        let raw = match std::fs::read_to_string(&source) {
            Ok(text) => text,
            Err(e) => {
                // A file that is not text is not one of ours: skipping it is
                // the safe reading, and the report says it happened.
                report
                    .excluded
                    .push(format!("{} (unreadable as text: {e})", source.display()));
                continue;
            }
        };
        let cleaned = redact(&raw);
        report.redactions += cleaned.matches(REDACTED).count();
        append(&mut tar, &name, cleaned.as_bytes())?;
        report.included.push(name);
    }

    let logs = redact(logs);
    report.redactions += logs.matches(REDACTED).count();
    append(&mut tar, "logs.txt", logs.as_bytes())?;
    report.included.push("logs.txt".to_owned());

    let status = redact(status);
    report.redactions += status.matches(REDACTED).count();
    append(&mut tar, "status.txt", status.as_bytes())?;
    report.included.push("status.txt".to_owned());

    let manifest = manifest(&report);
    append(&mut tar, "MANIFEST", manifest.as_bytes())?;

    tar.into_inner()
        .context("finishing the archive")?
        .finish()
        .context("compressing the archive")?;
    Ok(report)
}

fn append<W: std::io::Write>(
    tar: &mut tar::Builder<W>,
    name: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(body.len() as u64);
    header.set_mode(0o600);
    header.set_mtime(0);
    header.set_cksum();
    tar.append_data(&mut header, name, body)
        .with_context(|| format!("adding {name}"))?;
    Ok(())
}

fn manifest(report: &Report) -> String {
    let mut s = String::from(
        "Tendrix diagnostic bundle.\n\n\
         Secrets are redacted, and files that are entirely secret are not\n\
         included at all. The databases are left out on purpose: they hold\n\
         where the garden is and when the house is empty.\n\n\
         Included:\n",
    );
    for name in &report.included {
        s.push_str(&format!("  {name}\n"));
    }
    s.push_str("\nWithheld:\n");
    for name in &report.excluded {
        s.push_str(&format!("  {name}\n"));
    }
    s.push_str(&format!("\nRedactions: {}\n", report.redactions));
    s
}

/// The allowlist: the only files a bundle may contain, and the name each one
/// gets inside the archive. Everything else found alongside them is recorded
/// as withheld.
fn allowed(paths: &BundlePaths, report: &mut Report) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut taken = BTreeSet::new();

    for (dir, prefix, extension) in [
        (&paths.etc, "config", "toml"),
        (&paths.mosquitto_conf, "broker", "conf"),
    ] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        found.sort();
        for path in found {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let archived = format!("{prefix}/{name}");
            if path.extension().and_then(|e| e.to_str()) == Some(extension) {
                taken.insert(path.clone());
                out.push((path, archived));
            } else {
                report.excluded.push(path.display().to_string());
            }
        }
    }

    // `/var/lib/tendrix` holds nothing a bundle may carry — the key, the token
    // table, the databases and the safety state are all either secret or
    // personal. It is walked anyway so the manifest can say so.
    //
    // Recursively, because each service keeps its state in its own
    // subdirectory (`hub_common::paths`). Listing only the top level would
    // tell the reader "api was withheld" where what they want to know is
    // that the token table and the TLS key were.
    let mut withheld = Vec::new();
    walk(&paths.var, &taken, &mut withheld);
    withheld.sort();
    report.excluded.extend(withheld);

    out
}

/// Every file under `dir`, so the manifest can name what it held back.
fn walk(dir: &Path, taken: &BTreeSet<PathBuf>, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, taken, out);
        } else if !taken.contains(&path) {
            out.push(path.display().to_string());
        }
    }
}

// ---------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------

/// Replaces secret-looking values with [`REDACTED`], leaving everything else —
/// and the structure around it — alone.
///
/// Two failure directions, and the tests pin both. Redacting too little
/// publishes a credential. Redacting too much, or swallowing the line it was
/// on, produces an archive nobody can diagnose from and, for a config file,
/// one that no longer parses — at which point the person helping cannot tell
/// whether that was the bug.
#[must_use]
pub fn redact(text: &str) -> String {
    let Some(patterns) = patterns() else {
        // A pattern in this module failed to compile, so this function cannot
        // do its job. It withholds everything rather than passing text
        // through with one rule missing — the whole value of a bundle is that
        // it is safe to send, and a partly-applied redactor is not safe.
        // `all_patterns_compile` makes sure this never happens in a build
        // that has been tested.
        return format!("{REDACTED} (the redactor could not be built)");
    };
    let mut out = text.to_owned();
    for pattern in patterns {
        out = pattern.apply(&out);
    }
    out
}

/// Whether every pattern compiled. `redact` is useless if not, so this is
/// asserted by the tests rather than left to be discovered.
#[must_use]
pub fn redactor_is_usable() -> bool {
    patterns().is_some()
}

struct Pattern {
    re: regex::Regex,
    /// Which capture group holds the secret.
    group: usize,
}

impl Pattern {
    fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for caps in self.re.captures_iter(text) {
            let Some(m) = caps.get(self.group) else {
                continue;
            };
            out.push_str(text.get(last..m.start()).unwrap_or_default());
            out.push_str(REDACTED);
            last = m.end();
        }
        out.push_str(text.get(last..).unwrap_or_default());
        out
    }
}

fn patterns() -> Option<&'static [Pattern]> {
    use std::sync::OnceLock;
    static PATTERNS: OnceLock<Option<Vec<Pattern>>> = OnceLock::new();
    PATTERNS
        .get_or_init(build_patterns)
        .as_ref()
        .map(Vec::as_slice)
}

fn build_patterns() -> Option<Vec<Pattern>> {
    // The expressions are fixed, so a failure here is a bug in this file and
    // not something a caller can cause — but `redact` still has to behave
    // safely if one ever did fail, which is why this is an `Option` rather
    // than an unwrap.
    let p = |re: &str, group: usize| {
        Some(Pattern {
            re: regex::Regex::new(re).ok()?,
            group,
        })
    };
    Some(vec![
        // `password=…`, `api_key: …`, `TENDRIX_MQTT_TOKEN=…`. The key name
        // may have anything around the word, which is what catches the
        // environment-variable spellings; the value stops at a quote,
        // whitespace, comma or brace so the surrounding syntax survives.
        p(
            r#"(?i)[A-Za-z0-9_.\-]*(?:password|passwd|token|secret|api[_-]?key|apikey|credential)[A-Za-z0-9_.\-]*\s*[:=]\s*"?([^"\s,}]+)"?"#,
            1,
        )?,
        // `Authorization: Bearer …`, in a header or a log line.
        p(r"(?i)\bbearer\s+([A-Za-z0-9._~+/=-]{8,})", 1)?,
        // Credentials in a URL: `https://user:password@host/…`.
        p(r"://[^/\s:@]+:([^@\s/]+)@", 1)?,
        // Mosquitto's PBKDF2 records.
        p(r"(\$7\$[^\s:]+)", 1)?,
        // Private keys, however they got into a text file.
        p(
            r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----(.*?)-----END [A-Z ]*PRIVATE KEY-----",
            1,
        )?,
    ])
}

/// Writes a report in the form `trowel bundle` prints.
pub fn summarise(report: &Report, out: &Path) -> String {
    let mut s = format!("wrote {}\n", out.display());
    s.push_str(&format!(
        "  {} files, {} values redacted, {} withheld\n",
        report.included.len(),
        report.redactions,
        report.excluded.len()
    ));
    s.push_str("  withheld (secret or personal):\n");
    for name in &report.excluded {
        s.push_str(&format!("    {name}\n"));
    }
    let _ = std::io::stdout().flush();
    s
}
