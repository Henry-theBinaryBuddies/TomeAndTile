//! Identity for version 0.
//!
//! Three modes ([`AuthMode`]):
//!
//! * `Invite` (ADR 0017): each member has a random 256-bit secret; the server
//!   keeps only its SHA-256, and the `Hello.session_token` (or HTTP Bearer
//!   value) is hashed and compared in constant time. This is the mode for a
//!   server reachable from the internet.
//! * `Dev`: DEV AUTH IS NOT SECURITY. With `TT_DEV_AUTH=1` anyone who can
//!   reach the socket can claim to be any member of the seeded campaign by
//!   sending `dev:<user_id>`. Never enable it on a server reachable from the
//!   internet; use invite sign-in instead
//!   (docs/adr/0017-invite-link-sign-in.md).
//! * `Disabled`: every Hello is refused.
//!
//! Secrets and digests are never logged, printed or put in errors.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use tt_contracts::v1::{Hello, Member};

use crate::campaign::Campaign;
use crate::view::Viewer;

/// Why a Hello was refused. The socket is closed; no detail is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    /// No login method is enabled.
    Disabled,
    /// Token missing or malformed, not a `dev:` token (dev mode), or not any
    /// member's secret (invite mode).
    BadToken,
    /// The named user is not a member of the campaign.
    UnknownMember,
    /// The Hello names a different campaign.
    WrongCampaign,
}

/// Pull `<user_id>` out of `dev:<user_id>`. Empty ids are refused.
pub fn parse_dev_token(token: &str) -> Option<&str> {
    token.strip_prefix("dev:").filter(|id| !id.is_empty())
}

/// How a server decides who a Hello is.
#[derive(Debug, Clone, Default)]
pub enum AuthMode {
    /// Every Hello is refused.
    #[default]
    Disabled,
    /// DEV ONLY, not security: `dev:<user_id>` tokens.
    Dev,
    /// Invite secrets checked against stored SHA-256 digests (ADR 0017).
    Invite(Members),
}

/// A SHA-256 digest.
pub type Digest32 = [u8; 32];

/// The members file, loaded and validated: which `user_id` each stored
/// secret digest belongs to. Never prints a digest.
#[derive(Clone)]
pub struct Members {
    entries: Vec<(String, Digest32)>,
}

impl std::fmt::Debug for Members {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Members({} entries, digests hidden)", self.entries.len())
    }
}

/// SHA-256 of a secret.
pub fn hash_secret(secret: &str) -> Digest32 {
    Sha256::digest(secret.as_bytes()).into()
}

/// Lowercase hex of a digest.
pub fn digest_to_hex(d: &Digest32) -> String {
    use std::fmt::Write as _;
    d.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Parse exactly 64 lowercase hex characters.
fn digest_from_hex(text: &str) -> Option<Digest32> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in bytes.chunks(2).enumerate() {
        out[i] = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(out)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// A fresh invite secret: 256 random bits from the operating system, as
/// base64url without padding (43 characters).
pub fn new_secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no secure randomness available: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

impl Members {
    /// Build from (user_id, digest) pairs. Refuses an unknown member, a
    /// duplicate `user_id` and a duplicate digest. Messages never contain
    /// digests.
    pub fn from_entries(
        entries: Vec<(String, Digest32)>,
        campaign_members: &[Member],
    ) -> Result<Self, String> {
        for (i, (user_id, digest)) in entries.iter().enumerate() {
            if !campaign_members.iter().any(|m| &m.user_id == user_id) {
                return Err(format!(
                    "members file entry {}: user_id {user_id:?} is not a member of the campaign",
                    i + 1
                ));
            }
            for (j, (other_id, other_digest)) in entries.iter().enumerate().take(i) {
                if other_id == user_id {
                    return Err(format!(
                        "members file entries {} and {}: user_id {user_id:?} appears twice",
                        j + 1,
                        i + 1
                    ));
                }
                if other_digest == digest {
                    return Err(format!(
                        "members file entries {} and {}: the same secret_sha256 appears twice",
                        j + 1,
                        i + 1
                    ));
                }
            }
        }
        Ok(Self { entries })
    }

    /// Parse the members file: `{ "members": [ { "user_id", "secret_sha256" } ] }`
    /// with each digest 64 lowercase hex characters.
    pub fn parse(json: &str, campaign_members: &[Member]) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_str(json)
            .map_err(|e| format!("members file is not valid JSON: {e}"))?;
        let list = value
            .get("members")
            .and_then(|m| m.as_array())
            .ok_or("members file must be an object with a \"members\" array")?;
        if list.is_empty() {
            return Err("members file has no members".to_string());
        }
        let mut entries = Vec::with_capacity(list.len());
        for (i, item) in list.iter().enumerate() {
            let n = i + 1;
            let user_id = item
                .get("user_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    format!("members file entry {n}: user_id must be a non-empty string")
                })?;
            let digest = item
                .get("secret_sha256")
                .and_then(|v| v.as_str())
                .and_then(digest_from_hex)
                .ok_or_else(|| {
                    format!(
                        "members file entry {n}: secret_sha256 must be 64 lowercase hex characters"
                    )
                })?;
            entries.push((user_id.to_string(), digest));
        }
        Self::from_entries(entries, campaign_members)
    }

    /// The `user_id` whose secret `token` is, if any. Hashes the token and
    /// compares against every stored digest with no early exit, so timing
    /// does not reveal which entry (or how many bytes) matched.
    pub fn lookup(&self, token: &str) -> Option<&str> {
        let presented = hash_secret(token);
        let mut found: Option<&str> = None;
        for (user_id, stored) in &self.entries {
            let diff = presented
                .iter()
                .zip(stored.iter())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b));
            if diff == 0 {
                found = Some(user_id.as_str());
            }
        }
        found
    }
}

/// Decide who a Hello is. Never treats a missing or unknown token as a
/// player.
pub fn authenticate(
    campaign: &Campaign,
    mode: &AuthMode,
    hello: &Hello,
) -> Result<Viewer, AuthError> {
    if matches!(mode, AuthMode::Disabled) {
        return Err(AuthError::Disabled);
    }
    if !hello.campaign_id.is_empty()
        && !campaign.campaign_id.is_empty()
        && hello.campaign_id != campaign.campaign_id
    {
        return Err(AuthError::WrongCampaign);
    }
    let user_id = match mode {
        AuthMode::Dev => parse_dev_token(&hello.session_token).ok_or(AuthError::BadToken)?,
        AuthMode::Invite(members) => members
            .lookup(&hello.session_token)
            .ok_or(AuthError::BadToken)?,
        AuthMode::Disabled => return Err(AuthError::Disabled),
    };
    let role = campaign.role_of(user_id).ok_or(AuthError::UnknownMember)?;
    Ok(Viewer {
        user_id: user_id.to_string(),
        role,
    })
}

/// Choose the auth mode from the two settings (`TT_DEV_AUTH=1` and the
/// contents of `TT_MEMBERS_FILE`). Both at once is refused so a deployed
/// server can never keep `dev:` tokens alongside invite secrets (ADR 0017).
/// `members_json` is the file's text; `campaign_members` is the seed's
/// membership.
pub fn choose_mode(
    dev_auth: bool,
    members_json: Option<&str>,
    campaign_members: &[Member],
) -> Result<AuthMode, String> {
    match (dev_auth, members_json) {
        (true, Some(_)) => Err(
            "TT_DEV_AUTH=1 and TT_MEMBERS_FILE are mutually exclusive; unset TT_DEV_AUTH to \
             use invite sign-in (docs/adr/0017-invite-link-sign-in.md)"
                .to_string(),
        ),
        (true, None) => Ok(AuthMode::Dev),
        (false, Some(json)) => Members::parse(json, campaign_members).map(AuthMode::Invite),
        (false, None) => Ok(AuthMode::Disabled),
    }
}

/// One freshly minted invitation. The secret exists only here and in the
/// printed link; the members file gets its hash.
pub struct Invite {
    pub user_id: String,
    pub display_name: String,
    pub role: &'static str,
    pub secret: String,
}

/// Mint a secret for every campaign member. Returns the members file text
/// (hashes only) and the invitations. Refuses a campaign with no members or
/// members the server would not sign in (an unset or unknown role).
pub fn mint_invites(campaign_members: &[Member]) -> Result<(String, Vec<Invite>), String> {
    if campaign_members.is_empty() {
        return Err("the seed has no members to invite".to_string());
    }
    let mut invites = Vec::new();
    let mut listed = Vec::new();
    for m in campaign_members {
        let role = match tt_contracts::v1::Role::try_from(m.role) {
            Ok(tt_contracts::v1::Role::Gm) => "GM",
            Ok(tt_contracts::v1::Role::Player) => "player",
            Ok(tt_contracts::v1::Role::Spectator) => "spectator",
            _ => return Err(format!("member {:?} has no usable role", m.user_id)),
        };
        let secret = new_secret()?;
        listed.push(serde_json::json!({
            "user_id": m.user_id,
            "secret_sha256": digest_to_hex(&hash_secret(&secret)),
        }));
        invites.push(Invite {
            user_id: m.user_id.clone(),
            display_name: m.display_name.clone(),
            role,
            secret,
        });
    }
    let json = serde_json::to_string_pretty(&serde_json::json!({ "members": listed }))
        .map_err(|e| e.to_string())?;
    Ok((json + "\n", invites))
}
