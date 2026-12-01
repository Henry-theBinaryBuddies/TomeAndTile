//! The HTTP side of creature import (ADR 0015):
//! `POST /campaigns/{campaign_id}/imports`. Same shape as asset upload
//! (`upload.rs`): auth before the body is read, GM only, CORS on every
//! response, JSON `{"code","message"}` errors, 120 s body read timeout. The
//! decisions (validation, re-import, ids, the event) are in
//! [`Campaign::import_creature`]; nothing is written to disk.
//!
//! Two formats are accepted, told apart by a top-level `"app"` key:
//!
//! - no `"app"`: one `Creature` in Protobuf JSON (the native format, what
//!   Adventurer's Anvil exports), at most 1 MiB;
//! - `"app"` present: a Creature Cauldron export, run through
//!   `tt_cauldron_import::import_monster` (a pure library, ADR 0015), at most
//!   the importer's `MAX_FILE_BYTES` (256 KiB). Its report becomes `notes`
//!   (and `import_note` event warnings). Abilities arrive with #106.
//!
//! Both then take the same path through [`Campaign::import_creature`].
//!
//! Cauldron errors: 413 `file_too_large` (over 256 KiB); 400 `wrong_app`
//! (`app` is not Creature Cauldron); 415 `format_not_supported_yet` (a `kind`
//! or `format_version` the importer does not support); 400 `bad_cauldron_file`
//! (anything else the importer refuses: bad UTF-8 or JSON, a missing or
//! wrongly typed field, over a nesting, list or string limit, a value out of
//! range); 500 `importer_error` (the importer returned a creature whose
//! `provenance.source` is not `creature-cauldron`, a bug). Messages are the
//! importer's own text, cut to 300 characters.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, State as AxumState};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use prost::Message as _;
use tt_cauldron_import::{import_monster, ImportError, ReportEntry, MAX_FILE_BYTES};
use tt_contracts::v1::{Creature, ImportResult, Warning};

use crate::net::{now_ms, Shared};
use crate::upload::{
    authorize_gm, bearer_token, cors, http_error, is_length_limit, method_not_allowed, preflight,
    read_timeout, BODY_READ_TIMEOUT,
};

/// Largest accepted body for the native format: 1 MiB.
pub const MAX_IMPORT_BYTES: u64 = 1024 * 1024;
/// Most imports being received or processed at once.
pub(crate) const MAX_CONCURRENT_IMPORTS: usize = 4;
/// Longest parser message echoed back, in characters.
const MAX_ECHOED_CHARS: usize = 300;

pub(crate) fn routes() -> Router<Arc<Shared>> {
    Router::new().route(
        "/campaigns/{campaign_id}/imports",
        post(import_creature)
            .options(preflight)
            .fallback(method_not_allowed)
            .layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES as usize)),
    )
}

fn too_large(limit: u64) -> Response {
    let mut response = http_error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
        &format!("file is larger than {limit} bytes"),
    );
    // The rest of the body is not read; do not wait for it.
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
}

fn capped(message: &str) -> String {
    message.chars().take(MAX_ECHOED_CHARS).collect()
}

fn bad_creature(message: &str) -> Response {
    http_error(StatusCode::BAD_REQUEST, "bad_creature", &capped(message))
}

/// The status and stable code for an importer refusal.
fn cauldron_error(e: &ImportError) -> Response {
    let (status, code) = match e {
        ImportError::TooLarge { .. } => (StatusCode::PAYLOAD_TOO_LARGE, "file_too_large"),
        ImportError::WrongApp(_) => (StatusCode::BAD_REQUEST, "wrong_app"),
        ImportError::UnsupportedKind(_) | ImportError::WrongFormatVersion(_) => (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "format_not_supported_yet",
        ),
        _ => (StatusCode::BAD_REQUEST, "bad_cauldron_file"),
    };
    http_error(status, code, &capped(&e.to_string()))
}

/// Most notes returned (the last may be "... and N more").
const MAX_NOTES: usize = 50;
const NOTE_CODE: &str = "import_note";

/// The importer's report as warnings: `"<field>: <reason>"`, each cut to 300
/// characters, at most 50 in all.
fn notes_from(report: &[ReportEntry]) -> Vec<Warning> {
    let note = |message: String| Warning {
        code: NOTE_CODE.to_string(),
        message,
    };
    let mut notes: Vec<Warning> = report
        .iter()
        .take(if report.len() > MAX_NOTES {
            MAX_NOTES - 1
        } else {
            MAX_NOTES
        })
        .map(|r| note(capped(&format!("{}: {}", r.field, r.reason))))
        .collect();
    if report.len() > MAX_NOTES {
        notes.push(note(format!("... and {} more", report.len() - notes.len())));
    }
    notes
}

/// The importer must stamp its own source; anything else is its bug.
fn check_source(creature: &Creature) -> Result<(), Box<Response>> {
    let ok = creature
        .provenance
        .as_ref()
        .is_some_and(|p| p.source == "creature-cauldron");
    if ok {
        return Ok(());
    }
    Err(Box::new(http_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "importer_error",
        "importer returned an unexpected source",
    )))
}

/// Parse the body: with a top-level `"app"` key it is a Creature Cauldron
/// export, otherwise exactly one `Creature` in Protobuf JSON (unknown fields
/// are errors). Returns the creature and its notes.
fn parse_body(bytes: &[u8]) -> Result<(Creature, Vec<Warning>), Box<Response>> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|e| Box::new(bad_creature(&format!("not JSON: {e}"))))?;
    if value.as_object().is_some_and(|o| o.contains_key("app")) {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(Box::new(too_large(MAX_FILE_BYTES as u64)));
        }
        let import = import_monster(bytes).map_err(|e| Box::new(cauldron_error(&e)))?;
        check_source(&import.creature)?;
        return Ok((import.creature, notes_from(&import.report)));
    }
    serde_json::from_value::<Creature>(value)
        .map(|c| (c, Vec::new()))
        .map_err(|e| Box::new(bad_creature(&format!("not a valid Creature: {e}"))))
}

async fn import_creature(
    AxumState(shared): AxumState<Arc<Shared>>,
    campaign_id: Result<Path<String>, PathRejection>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let Ok(Path(campaign_id)) = campaign_id else {
        return http_error(
            StatusCode::NOT_FOUND,
            "unknown_campaign",
            "no such campaign",
        );
    };
    let Some(token) = bearer_token(&headers) else {
        return http_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "send Authorization: Bearer <token>",
        );
    };
    let viewer = match authorize_gm(&shared, campaign_id, token, "only the GM may import") {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };

    // Held until this function returns.
    let Some(_permit) = shared.import_gate.try_enter() else {
        return http_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "busy",
            "too many imports in progress; try again shortly",
        );
    };

    let declared_too_big = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|n| n > MAX_IMPORT_BYTES);
    if declared_too_big {
        return too_large(MAX_IMPORT_BYTES);
    }
    let read = tokio::time::timeout(
        BODY_READ_TIMEOUT,
        axum::body::to_bytes(body, MAX_IMPORT_BYTES as usize),
    )
    .await;
    let bytes = match read {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(e)) if is_length_limit(&e) => return too_large(MAX_IMPORT_BYTES),
        Err(_) => return read_timeout(),
        Ok(Err(_)) => {
            return http_error(
                StatusCode::BAD_REQUEST,
                "bad_body",
                "could not read the request body",
            )
        }
    };

    let (creature, notes) = match parse_body(&bytes) {
        Ok(parsed) => parsed,
        Err(response) => return *response,
    };

    let result = {
        let mut guard = shared.lock();
        let state = &mut *guard;
        let outcome = state.campaign.import_creature(
            &viewer.user_id,
            creature,
            notes.clone(),
            now_ms(),
            &mut state.ids,
        );
        outcome.map(|o| {
            // Sent while the lock is held so every client sees seq order.
            // No receivers is not an error.
            let _ = state.tx.send(Arc::new(o.event));
            for ev in o.token_events {
                let _ = state.tx.send(Arc::new(ev));
            }
            ImportResult {
                creature: Some(o.creature),
                replaced: o.replaced,
                notes,
            }
        })
    };
    match result {
        Ok(result) => {
            let mut response = Response::new(Body::from(result.encode_to_vec()));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-protobuf"),
            );
            cors(response)
        }
        Err(r) => {
            let status = match r.code {
                "bad_creature" => StatusCode::BAD_REQUEST,
                "too_many_creatures" | "campaign_full" => StatusCode::CONFLICT,
                "not_permitted" => StatusCode::FORBIDDEN,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            http_error(status, r.code, &r.message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tt_contracts::v1::Provenance;

    fn entry(n: usize) -> ReportEntry {
        ReportEntry {
            field: format!("f{n}"),
            reason: "r".repeat(400),
        }
    }

    #[test]
    fn notes_are_capped_in_count_and_length() {
        let few: Vec<_> = (0..3).map(entry).collect();
        let notes = notes_from(&few);
        assert_eq!(notes.len(), 3);
        assert!(notes.iter().all(|n| n.code == "import_note"));
        assert!(notes.iter().all(|n| n.message.chars().count() == 300));
        assert!(notes[0].message.starts_with("f0: rrr"));

        let exactly: Vec<_> = (0..MAX_NOTES).map(entry).collect();
        assert_eq!(notes_from(&exactly).len(), MAX_NOTES);

        let many: Vec<_> = (0..120).map(entry).collect();
        let notes = notes_from(&many);
        assert_eq!(notes.len(), MAX_NOTES);
        assert_eq!(notes[MAX_NOTES - 1].message, "... and 71 more");
    }

    #[test]
    fn a_foreign_source_is_an_importer_error() {
        let mut c = Creature::default();
        assert_eq!(
            check_source(&c).expect_err("no provenance").status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        c.provenance = Some(Provenance {
            source: "adventurers-anvil".into(),
            ..Default::default()
        });
        assert!(check_source(&c).is_err());
        c.provenance = Some(Provenance {
            source: "creature-cauldron".into(),
            ..Default::default()
        });
        assert!(check_source(&c).is_ok());
    }
}
