//! Game server entry point. Configuration comes from the environment:
//!
//! * `TT_PORT` (default 8788), `TT_BIND` (default 127.0.0.1)
//! * `TT_SEED`: path to a Snapshot JSON file; unset uses the embedded dev seed
//!   (`contracts/fixtures/seeds/pregen-table.json`)
//! * `TT_MEMBERS_FILE`: path to the invite members file (ADR 0017); enables
//!   invite-link sign-in. Never combine with `TT_DEV_AUTH`.
//! * `TT_DEV_AUTH=1`: enable `dev:<user_id>` login. DEV ONLY, NOT SECURITY.
//!   Refused when `TT_PUBLIC_URL` is https or `TT_BIND` is not loopback,
//!   unless `TT_DEV_AUTH_ALLOW_REMOTE=1` is also set (#136).
//!   A `TT_BIND` that is not loopback also needs `TT_PUBLIC_URL`.
//! * `TT_LIVEKIT_URL`, `TT_LIVEKIT_API_KEY`, `TT_LIVEKIT_API_SECRET`: all
//!   three enable video and voice, none leaves it off, anything in between
//!   is a start-up error. Values are never printed.
//! * `TT_ASSET_DIR`: directory for uploaded map images (created if missing);
//!   unset turns asset upload OFF (ADR 0014)
//! * `TT_PUBLIC_URL`: optional `http://` or `https://` base for asset links;
//!   without it links use the request's Host header
//! * `TT_ASSET_QUOTA_BYTES`: most bytes the asset directory may hold (default
//!   2 GiB); a bigger upload is refused with 507 `quota_exceeded`

use std::process::ExitCode;

use tt_contracts::v1::Snapshot;
use tt_server::assets::{AssetConfig, DEFAULT_ASSET_QUOTA_BYTES};
use tt_server::auth::{choose_mode, AuthMode};
use tt_server::media::MediaConfig;
use tt_server::startup::{check_startup, StartupSettings};
use tt_server::{serve, Config};

/// The dev seed, used when `TT_SEED` is unset.
const DEV_SEED: &str = include_str!("../../../contracts/fixtures/seeds/pregen-table.json");

fn load_seed() -> Result<Snapshot, String> {
    let text = match std::env::var("TT_SEED") {
        Ok(path) => std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read TT_SEED {path}: {e}"))?,
        Err(_) => {
            eprintln!("tt-server: TT_SEED not set; using the embedded dev seed");
            DEV_SEED.to_string()
        }
    };
    serde_json::from_str(&text).map_err(|e| format!("seed is not a valid Snapshot: {e}"))
}

/// Pick the sign-in mode from `TT_DEV_AUTH` and `TT_MEMBERS_FILE`. Errors
/// name variables and entry numbers, never secrets or digests.
fn load_auth(seed: &Snapshot) -> Result<AuthMode, String> {
    let dev_auth = std::env::var("TT_DEV_AUTH").is_ok_and(|v| v == "1");
    let members_json = match std::env::var("TT_MEMBERS_FILE") {
        Ok(path) if !path.is_empty() => Some(
            std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read TT_MEMBERS_FILE {path}: {e}"))?,
        ),
        Ok(_) | Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err("TT_MEMBERS_FILE is not valid text".to_string())
        }
    };
    choose_mode(dev_auth, members_json.as_deref(), &seed.members)
}

/// Read the three LiveKit variables. Errors name variables, never values.
fn load_media() -> Result<Option<MediaConfig>, String> {
    const NAMES: [&str; 3] = [
        "TT_LIVEKIT_URL",
        "TT_LIVEKIT_API_KEY",
        "TT_LIVEKIT_API_SECRET",
    ];
    let mut values: Vec<Option<String>> = Vec::new();
    for name in NAMES {
        match std::env::var(name) {
            Ok(v) => values.push(Some(v)),
            Err(std::env::VarError::NotPresent) => values.push(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(format!("{name} is not valid text"))
            }
        }
    }
    if values.iter().all(Option::is_none) {
        return Ok(None);
    }
    let missing: Vec<&str> = NAMES
        .iter()
        .zip(&values)
        .filter(|(_, v)| v.is_none())
        .map(|(n, _)| *n)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "video and voice need all of TT_LIVEKIT_URL, TT_LIVEKIT_API_KEY and \
             TT_LIVEKIT_API_SECRET; missing: {}",
            missing.join(", ")
        ));
    }
    let mut it = values.into_iter().flatten();
    let (url, key, secret) = (
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
    );
    MediaConfig::new(url, key, secret)
        .map(Some)
        .map_err(|e| format!("invalid LiveKit settings ({e}); check the TT_LIVEKIT_* variables"))
}

/// Read `TT_ASSET_DIR` and `TT_PUBLIC_URL`, creating the directory.
fn load_assets() -> Result<Option<AssetConfig>, String> {
    let dir = match std::env::var("TT_ASSET_DIR") {
        Ok(d) if !d.is_empty() => std::path::PathBuf::from(d),
        Ok(_) | Err(std::env::VarError::NotPresent) => return Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err("TT_ASSET_DIR is not valid text".to_string())
        }
    };
    let public_url = match std::env::var("TT_PUBLIC_URL") {
        Ok(u) if u.is_empty() => None,
        Ok(u) => {
            if !(u.starts_with("http://") || u.starts_with("https://")) {
                return Err("TT_PUBLIC_URL must start with http:// or https://".to_string());
            }
            Some(u.trim_end_matches('/').to_string())
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err("TT_PUBLIC_URL is not valid text".to_string())
        }
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Err(format!("cannot create TT_ASSET_DIR {}: {e}", dir.display()));
    }
    if !dir.is_dir() {
        return Err(format!("TT_ASSET_DIR {} is not a directory", dir.display()));
    }
    let quota_bytes = match std::env::var("TT_ASSET_QUOTA_BYTES") {
        Ok(v) if v.is_empty() => DEFAULT_ASSET_QUOTA_BYTES,
        Ok(v) => v.trim().parse::<u64>().map_err(|_| {
            format!("TT_ASSET_QUOTA_BYTES must be a whole number of bytes, got {v:?}")
        })?,
        Err(std::env::VarError::NotPresent) => DEFAULT_ASSET_QUOTA_BYTES,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err("TT_ASSET_QUOTA_BYTES is not valid text".to_string())
        }
    };
    Ok(Some(AssetConfig {
        dir,
        public_url,
        quota_bytes,
    }))
}

#[tokio::main]
async fn main() -> ExitCode {
    let seed = match load_seed() {
        Ok(seed) => seed,
        Err(message) => {
            eprintln!("tt-server: {message}");
            return ExitCode::FAILURE;
        }
    };
    let auth = match load_auth(&seed) {
        Ok(a) => a,
        Err(message) => {
            eprintln!("tt-server: {message}");
            return ExitCode::FAILURE;
        }
    };
    match &auth {
        AuthMode::Dev => eprintln!(
            "tt-server: WARNING dev auth is ON: anyone who can reach the socket can sign in \
             as any member with a `dev:<user_id>` token. This is NOT security."
        ),
        AuthMode::Invite(_) => eprintln!("tt-server: invite sign-in ON (TT_MEMBERS_FILE loaded)"),
        AuthMode::Disabled => eprintln!(
            "tt-server: sign-in is OFF (set TT_MEMBERS_FILE for invite links, or TT_DEV_AUTH=1 \
             for dev auth); every connection will be refused"
        ),
    }
    let media = match load_media() {
        Ok(m) => m,
        Err(message) => {
            eprintln!("tt-server: {message}");
            return ExitCode::FAILURE;
        }
    };
    match &media {
        Some(m) => eprintln!("tt-server: video and voice ON (LiveKit at {})", m.sfu_url()),
        None => eprintln!("tt-server: video and voice OFF (TT_LIVEKIT_* not set)"),
    }
    let assets = match load_assets() {
        Ok(a) => a,
        Err(message) => {
            eprintln!("tt-server: {message}");
            return ExitCode::FAILURE;
        }
    };
    match &assets {
        Some(a) => eprintln!("tt-server: asset upload ON (dir {})", a.dir.display()),
        None => eprintln!("tt-server: asset upload OFF (TT_ASSET_DIR not set)"),
    }
    let bind = std::env::var("TT_BIND")
        .ok()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let settings = StartupSettings {
        dev_auth: matches!(auth, AuthMode::Dev),
        dev_auth_allow_remote: std::env::var("TT_DEV_AUTH_ALLOW_REMOTE").is_ok_and(|v| v == "1"),
        public_url: std::env::var("TT_PUBLIC_URL")
            .ok()
            .map(|u| u.trim().to_string()),
        bind: bind.clone(),
    };
    match check_startup(&settings) {
        Ok(warnings) => {
            for w in warnings {
                eprintln!("tt-server: {w}");
            }
        }
        Err(message) => {
            eprintln!("tt-server: {message}");
            return ExitCode::FAILURE;
        }
    }
    let port = match std::env::var("TT_PORT") {
        Ok(p) => match p.parse::<u16>() {
            Ok(p) => p,
            Err(_) => {
                eprintln!("tt-server: TT_PORT {p:?} is not a port number");
                return ExitCode::FAILURE;
            }
        },
        Err(_) => 8788,
    };
    let listener = match tokio::net::TcpListener::bind((bind.as_str(), port)).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("tt-server: cannot listen on {bind}:{port}: {e}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("tt-server: listening on {bind}:{port}");
    match serve(
        listener,
        Config {
            seed,
            auth,
            media,
            assets,
            rolls: None,
        },
    )
    .await
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tt-server: {e}");
            ExitCode::FAILURE
        }
    }
}
