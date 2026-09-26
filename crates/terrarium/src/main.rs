//! `terrarium [scenario…] [--out DIR]`
//!
//! Runs the named scenarios (default: all) and writes, per scenario,
//! `<DIR>/<scenario>/hourly.csv` and `events.log`, plus `<DIR>/report.md`.

use std::path::PathBuf;
use std::process::ExitCode;

use tendrix_terrarium::run::{hourly_csv, report, run_baseline, run_tendrix};
use tendrix_terrarium::scenarios;

fn main() -> ExitCode {
    let mut out = PathBuf::from("terrarium-out");
    let mut keys = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => match args.next() {
                Some(d) => out = PathBuf::from(d),
                None => return usage("--out needs a directory"),
            },
            "--list" => {
                for s in scenarios::all() {
                    println!("{:<18} {}", s.key, s.title);
                }
                return ExitCode::SUCCESS;
            }
            "-h" | "--help" => return usage(""),
            k => keys.push(k.to_owned()),
        }
    }

    let selected: Vec<_> = if keys.is_empty() {
        scenarios::all()
    } else {
        let mut v = Vec::new();
        for k in &keys {
            match scenarios::by_key(k) {
                Some(s) => v.push(s),
                None => return usage(&format!("unknown scenario '{k}' (try --list)")),
            }
        }
        v
    };

    let mut md = String::from(
        "# Terrarium report\n\nEach scenario runs twice on identical virtual gardens: once with \
         Tendrix (Cambium + Heartwood) and once with a fixed daily irrigation timer. In both, the \
         person checks the garden every 3 days at 18:00; with Tendrix they also react to alerts \
         (leaks within 4 h, tank refills within 12 h). Values are *Tendrix / timer*.\n\n",
    );
    for sc in &selected {
        let t = run_tendrix(sc);
        let b = run_baseline(sc);
        md.push_str(&report(sc, &t, &b));
        md.push('\n');

        let dir = out.join(sc.key);
        if let Err(e) = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join("hourly.csv"), hourly_csv(sc, &t, &b)))
            .and_then(|()| std::fs::write(dir.join("events.log"), t.log.join("\n") + "\n"))
        {
            eprintln!("error writing {}: {e}", dir.display());
            return ExitCode::FAILURE;
        }
    }
    print!("{md}");
    if let Err(e) = std::fs::write(out.join("report.md"), &md) {
        eprintln!("error writing report: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn usage(err: &str) -> ExitCode {
    if !err.is_empty() {
        eprintln!("error: {err}\n");
    }
    eprintln!("usage: terrarium [SCENARIO…] [--out DIR] [--list]");
    if err.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
