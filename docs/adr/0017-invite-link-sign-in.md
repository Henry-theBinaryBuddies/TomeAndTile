# 0017: Invite-link sign-in for the class demo

Status: Accepted (2026-11-28). Amends [0008](0008-data-assets-accounts.md) for the class demo only.

## Context

The table goes on the internet for the class final (2026-12-13, [0013](0013-scope-and-schedule.md): "Deployed on the home server"). The only sign-in today is `TT_DEV_AUTH`: anyone who can reach the socket can claim to be any member by sending `dev:<user_id>`. [0014](0014-asset-upload.md) says it is not security and must not be reachable from the internet.

[0008](0008-data-assets-accounts.md) plans email-and-password accounts in PostgreSQL, and says the class demo uses them. The server has no database: a campaign is loaded from a seed into memory (`TT_SEED`). Accounts would need a database, password hashing, sessions, sign-up, sign-in and reset screens, and an invite flow. That is more than the one week Milestone 4 has next to deployment, 3D dice and the demo rehearsal.

What the demo needs is narrower: a known handful of people (the GM, the players, maybe a spectator), each recognised as themselves with the right role, and nobody else let in.

## Decision

Decided by the project owner on 2026-11-28 (#155).

### 1. Each member gets a secret invite link

- **The secret:** a random value of 256 bits from the operating system's secure generator, written as base64url (43 characters). 128 bits would be enough; 256 costs nothing.
- **The link:** the secret travels in the URL fragment, `https://<site>/#invite=<secret>`. Browsers never send a fragment to a server, so it doesn't reach Cloudflare, the server's logs or a `Referer` header.
- **In the browser:** on load, the web app moves the secret into `sessionStorage` and removes the fragment from the address bar (`history.replaceState`), so it isn't kept in history or copied along with the page address. A reload in the same tab keeps working. A new tab or device needs the link again.
- **On the wire:** the secret is sent as `Hello.session_token`, where the dev token goes today, and as the `Authorization: Bearer` value for `/assets` uploads and `/imports`. It's always over TLS (the tunnel's `wss://` and `https://`).

### 2. The server keeps only hashes

- **Members file:** `TT_MEMBERS_FILE` points to a JSON file on the server, outside the repository, readable only by the server's user: `{ "members": [ { "user_id": "...", "secret_sha256": "<hex>" } ] }`.
- **Roles and names stay in the campaign:** the seed's membership remains the one source of who is the GM, a player or a spectator, and of their display names. The members file only links a secret to a `user_id`, which must be a member of the campaign; the server refuses to start otherwise.
- **The check:** hash the presented secret with SHA-256 and compare it with every stored hash in constant time. One match is that member, with that member's role from the campaign. No match closes the socket (or answers 401) exactly as a bad dev token does today, with no detail.
- **Why SHA-256 and not a slow password hash:** a 256-bit random secret can't be guessed, so a fast hash is safe. The hash only protects the secrets if the file leaks.
- **Never logged:** secrets and hashes never appear in logs, error messages, the repository, issues, pull requests or chat.

### 3. Minting and revoking

- **Minting:** a script, `tools/mint-invites`, creates a secret for each member, writes only the hashes to the members file, and prints each member's link once, for the GM to send privately.
- **Revoking or rotating:** change the member's line in the file and restart the server.
- **Restarts:** while the server has no persistence, a restart also returns the campaign to its seed (uploaded assets are kept on disk). The deployment docs say so.

### 4. Dev auth stays for development only

- **Never both:** `TT_DEV_AUTH=1` and `TT_MEMBERS_FILE` can't both be set; the server refuses to start with both.
- **Deployed:** the deployment never sets `TT_DEV_AUTH`, and the startup guards in #136 refuse it behind a public URL or a non-loopback bind.
- **Local:** local development and the tests keep using `dev:<user_id>` as today.

### 5. After the class

[0008](0008-data-assets-accounts.md)'s accounts (PostgreSQL, Argon2, and the invite flow there) remain the plan. When they land, invite links can become the way a GM invites someone to a campaign, signing in with an account instead of carrying the secret.

## Why

- **Small enough:** about a day of server work and a few lines of web code, with no database, no password storage and no reset flow.
- **Real identity:** each person is recognised individually with their own role, which a shared password couldn't do.
- **Safe for the scope:** a 256-bit secret over TLS, kept out of URLs sent to servers and stored only as a hash, is strong for a demo with a handful of known people.
- **No new dependency:** the server already has `getrandom` (secure random), `sha2` and `base64`.

## Rejected

- **Accounts now (0008 as written):** the right long-term design, but too much for the week; it would push 3D dice or the rehearsal past the deadline.
- **One shared campaign password:** everyone would be the same person, with no roles and no ownership of characters.
- **OAuth (Discord, Google):** out of scope for the class ([0013](0013-scope-and-schedule.md)), and it still needs accounts behind it.
- **Cloudflare Access in front of the site:** it gates who can reach the site but doesn't tell the app who is the GM. It would also make every player sign in to Cloudflare, and tie the app to one provider.
- **The secret in a query string (`?token=`):** query strings reach the server, its logs, the tunnel and `Referer` headers. The fragment doesn't.
- **`localStorage`:** it would survive closing the browser, which matters on a shared or borrowed computer. `sessionStorage` is the safer default for a demo.

## Consequences

- **Server:** #156 implements this in `crates/server/` (`auth.rs`, startup config) with `tools/mint-invites`. One small change in `web/`, for @Danny-Defeato: read the fragment and keep it in `sessionStorage`.
- **Deployment:** #157 uses `TT_MEMBERS_FILE` and never `TT_DEV_AUTH`, and keeps the members file with the other server secrets (root-only, backed up, never in git).
- **Code comments:** the "dev auth is not security" warnings stay, now pointing to this ADR as the deployed alternative.

Note (2026-12-01, #188): a refused sign-in closes the socket with WebSocket close code 4401 and the reason `unauthorized`, so the web app can stop retrying and say the link is not valid.
