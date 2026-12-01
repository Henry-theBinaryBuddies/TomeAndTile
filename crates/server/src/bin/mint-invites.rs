//! Mint invite links for every member of the campaign (ADR 0017).
//!
//! ```text
//! mint-invites --out <members.json> [--seed <snapshot.json>] [--base-url <url>] [--force]
//! ```
//!
//! * `--seed`: the same Snapshot the server loads (`TT_SEED`); default is the
//!   embedded dev seed.
//! * `--out`: the members file the server reads (`TT_MEMBERS_FILE`). Holds
//!   only `{ user_id, secret_sha256 }`. Refuses to overwrite without
//!   `--force`. On Unix it is created with mode 0600; on Windows the file
//!   gets the folder's default permissions, so keep it somewhere private.
//! * `--base-url`: the site the links point at (default
//!   `http://localhost:5173`).
//!
//! Each link `<base-url>/#invite=<secret>` is printed once to stdout with the
//! member's role and name. Nothing else ever holds the secrets: send each
//! link privately and do not save this output.

use std::io::Write as _;
use std::process::ExitCode;

use tt_contracts::v1::Snapshot;
use tt_server::auth::mint_invites;

const DEV_SEED: &str = include_str!("../../../../contracts/fixtures/seeds/pregen-table.json");
const USAGE: &str =
    "usage: mint-invites --out <members.json> [--seed <snapshot.json>] [--base-url <url>] [--force]";

struct Args {
    out: String,
    seed: Option<String>,
    base_url: String,
    force: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut out = None;
    let mut seed = None;
    let mut base_url = "http://localhost:5173".to_string();
    let mut force = false;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--out" => out = Some(value("--out")?),
            "--seed" => seed = Some(value("--seed")?),
            "--base-url" => base_url = value("--base-url")?,
            "--force" => force = true,
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument {other:?}\n{USAGE}")),
        }
    }
    let out = out.ok_or_else(|| format!("--out is required\n{USAGE}"))?;
    if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
        return Err("--base-url must start with http:// or https://".to_string());
    }
    Ok(Args {
        out,
        seed,
        base_url: base_url.trim_end_matches('/').to_string(),
        force,
    })
}

fn write_members_file(path: &str, text: &str, force: bool) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!(
                "{path} already exists; pass --force to replace it (this revokes every old link)"
            )
        } else {
            format!("cannot write {path}: {e}")
        }
    })?;
    #[cfg(unix)]
    {
        // A replaced file keeps its old mode; tighten it.
        use std::os::unix::fs::PermissionsExt as _;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    file.write_all(text.as_bytes())
        .map_err(|e| format!("cannot write {path}: {e}"))
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let seed_text = match &args.seed {
        Some(path) => {
            std::fs::read_to_string(path).map_err(|e| format!("cannot read seed {path}: {e}"))?
        }
        None => DEV_SEED.to_string(),
    };
    let seed: Snapshot = serde_json::from_str(&seed_text)
        .map_err(|e| format!("seed is not a valid Snapshot: {e}"))?;
    let (json, invites) = mint_invites(&seed.members)?;
    write_members_file(&args.out, &json, args.force)?;
    println!("Wrote {} (hashes only).", args.out);
    println!("Send each link privately. They are shown once and cannot be recovered.\n");
    for i in &invites {
        println!("{} ({}, {}):", i.display_name, i.role, i.user_id);
        println!("  {}/#invite={}", args.base_url, i.secret);
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("mint-invites: {message}");
            ExitCode::FAILURE
        }
    }
}
