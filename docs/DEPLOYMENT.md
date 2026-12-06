# Deploying Tome & Tile to the home server

This is the runbook for the class demo deployment ([ADR 0013](adr/0013-scope-and-schedule.md), issue #157). It follows the same pattern as Creature Cauldron on the same machine: a systemd service running as its own user, secrets in a root-only file under `/etc`, reachable only through a Cloudflare Tunnel, with the front end on Cloudflare Pages.

Every command block says where it runs: **Laptop** (the machine you develop on) or **Server** (the home Ubuntu server, over SSH). One command per block. Names like `tt.example.com` and `tt-api.example.com` are placeholders: use your own hostnames everywhere (the places are listed in "Your hostnames" below).

## What runs where

```
 players' browsers
   |  https://tt.example.com                 wss://tt-api.example.com/ws
   |  (static files)                         https://tt-api.example.com/assets/...
   v                                                  |
 Cloudflare Pages                              Cloudflare edge (TLS)
   web/build (built on the laptop)                    |  Cloudflare Tunnel (outbound only)
                                                      v
                                          home Ubuntu server
                                            cloudflared  ->  http://127.0.0.1:8788
                                            tt-server (systemd, user tometile)
                                              /etc/tome-and-tile/server.env   secrets, root-only
                                              /var/lib/tome-and-tile/assets   uploads (persist)
                                              /var/lib/tome-and-tile/members.json   invite hashes
                                              /var/backups/tome-and-tile      nightly archives
 players' browsers also talk to LiveKit Cloud directly for video and voice
   (the server only mints the join token, using the LiveKit key in server.env)
```

- **Front end:** static files on Cloudflare Pages. The address of the API is baked in at build time (`VITE_TT_SOCKET_URL`).
- **Server:** `tt-server`, bound to `127.0.0.1` only. Nothing but the tunnel can reach it.
- **Sign-in:** invite links ([ADR 0017](adr/0017-invite-link-sign-in.md)). Dev auth (`TT_DEV_AUTH`) is never enabled on this server.
- **State:** the campaign lives in memory and **resets to the seed whenever the server restarts**. This is expected until persistence exists. Uploaded assets are on disk and **survive restarts**.

Before you start: the front end must handle the invite link (it moves `#invite=` into `sessionStorage` and sends it as the sign-in token, ADR 0017 section 1). If the web app on `main` does not do that yet, nobody can sign in to the deployment. Check this before the demo (the smoke test below signs in without the web app, so it does not catch it).

## Your hostnames

| Placeholder | Meaning | Where you substitute it |
|---|---|---|
| `tt.example.com` | the web app | Pages custom domain, `--base-url` when minting invites |
| `tt-api.example.com` | the API and socket | `TT_PUBLIC_URL` in `server.env`, the tunnel ingress, `VITE_TT_SOCKET_URL` and `TT_API_ORIGIN` at web build time, the smoke test |

Keep both names **one level** below your domain (`tt-api.example.com`, not `api.tt.example.com`). Cloudflare's free Universal SSL certificate covers `example.com` and `*.example.com` only; a deeper name fails HTTPS unless you pay for Advanced Certificate Manager. The class deployment uses `tt.creaturecauldron.com` and `tt-api.creaturecauldron.com`.

## 1. First-time server setup

Install what the build needs.

**Server**
```
sudo apt update && sudo apt install -y build-essential pkg-config git curl
```

Install the Rust toolchain for your login user (the repository pins `stable` in `rust-toolchain.toml`). Use rustup as below, not the `cargo` package Ubuntu offers through `apt`, which is too old for this workspace.

**Server**
```
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
```

**Server**
```
. "$HOME/.cargo/env"
```

Get the code.

**Server**
```
git clone https://github.com/Henry-theBinaryBuddies/TomeAndTile.git ~/TomeAndTile
```

## 2. Build the release binaries

The server is an x86_64 Ubuntu machine, so build on it. This builds `tt-server` and the `mint-invites` tool.

**Server**
```
cd ~/TomeAndTile && cargo build --release --locked -p tt-server --bins
```

Run the install script. It creates the `tometile` user, the directories, the settings file (from the example, mode 0600, root-only) and the systemd units, and starts only the backup timer. It does **not** start the game server while you have not yet edited `server.env`. It is safe to run again.

**Server**
```
cd ~/TomeAndTile && sudo bash deploy/install.sh target/release/tt-server
```

What it creates:

| Path | Owner and mode | Holds |
|---|---|---|
| `/opt/tome-and-tile/bin/` | root, 0755 | `tt-server`, `mint-invites`, `backup.sh` |
| `/etc/tome-and-tile/server.env` | root, 0600 | settings and the LiveKit secret |
| `/var/lib/tome-and-tile/` | `tometile`, 0750 | `assets/`, `members.json` |
| `/var/backups/tome-and-tile/` | root, 0700 | nightly archives (made by the timer) |

## 3. Configure `server.env`

Open the file as root and set your values. This is the only place the LiveKit secret goes: never paste it into a chat, an issue or a terminal history.

**Server**
```
sudo nano /etc/tome-and-tile/server.env
```

Set at least:

- `TT_PUBLIC_URL=https://tt-api.example.com` (your API hostname, `https`, no trailing slash).
- `TT_LIVEKIT_URL`, `TT_LIVEKIT_API_KEY`, `TT_LIVEKIT_API_SECRET` from your LiveKit Cloud project settings (all three, or leave all three empty for no video).
- Leave `TT_BIND=127.0.0.1`, `TT_PORT=8788`, `TT_MEMBERS_FILE` and `TT_ASSET_DIR` as they are. Do not add `TT_DEV_AUTH`.

Every variable is in [`deploy/server.env.example`](../deploy/server.env.example) with a comment. Since the #136 hardening (PR #185) the server also reads `TT_ASSET_QUOTA_BYTES` (default 2 GiB), refuses dev auth when `TT_PUBLIC_URL` is `https`, and requires `TT_PUBLIC_URL` when `TT_BIND` is not a loopback address. This deployment satisfies all of that: it binds `127.0.0.1` and never sets dev auth.

Check the permissions.

**Server**
```
sudo ls -l /etc/tome-and-tile/server.env
```

The line must start with `-rw-------` and show `root root`.

### Use the demo campaign (for the class demo)

The demo campaign (`contracts/fixtures/seeds/demo-campaign.json`) has the chapel map, the party and their portraits. The seed names its pictures by id only, so the pictures go in the asset folder, and the server links them up when it starts. Run these from the repository folder on the server.

**Server**
```
sudo install -m 0640 -o tometile -g tometile contracts/fixtures/seeds/demo-campaign.json /var/lib/tome-and-tile/seed.json
```

**Server**
```
sudo install -m 0640 -o tometile -g tometile contracts/fixtures/seeds/demo-assets/*.png /var/lib/tome-and-tile/assets/
```

Then turn on the seed line in the settings file: remove the `#` in front of `TT_SEED=/var/lib/tome-and-tile/seed.json`.

**Server**
```
sudo nano /etc/tome-and-tile/server.env
```

Mint the invites in the next step with `--seed /var/lib/tome-and-tile/seed.json`. If the server prints `the seed names asset ... but it is not in the asset dir` at start-up, a picture was not copied. To rehearse the same campaign on the laptop, run `play.bat -Demo`.

## 4. Mint the invite links

Run `mint-invites` as the service user so the members file belongs to it. It writes only hashes to the file and prints each member's link once. If you set `TT_SEED`, add `--seed <that file>`: the members must come from the same seed the server uses.

**Server**
```
sudo -u tometile /opt/tome-and-tile/bin/mint-invites --out /var/lib/tome-and-tile/members.json --base-url https://tt.example.com
```

With the demo campaign:

**Server**
```
sudo -u tometile /opt/tome-and-tile/bin/mint-invites --out /var/lib/tome-and-tile/members.json --base-url https://tt.example.com --seed /var/lib/tome-and-tile/seed.json
```

Send each link to its person privately (not in a public channel). The secrets cannot be recovered; to rotate one, re-run with `--force` (this changes everyone's link) and restart the server.

Start the server.

**Server**
```
sudo systemctl start tome-and-tile
```

Check it.

**Server**
```
systemctl status tome-and-tile --no-pager
```

**Server**
```
curl -s http://127.0.0.1:8788/healthz
```

It prints `ok`. If it does not, see Troubleshooting.

## 5. Cloudflare Tunnel hostname

The server already runs `cloudflared` for the other app. First see how that tunnel is configured.

**Server**
```
ls -l /etc/cloudflared/
```

**If it lists only a `token` file**, the tunnel is managed in the Cloudflare dashboard (the class server is set up this way). Do not open or share the token: it is the tunnel's credential. Nothing changes on the server, and `cloudflared` needs no restart:

1. In the Cloudflare dashboard, open Zero Trust, then **Networks**, then **Tunnels**, and open the tunnel the other app uses.
2. Open **Routes** (older dashboards: **Public Hostname**), then **Add a route**, then **Published application**.
3. Subdomain `tt-api`, your domain, Path empty, Service URL `http://127.0.0.1:8788`. Type the `http://`: `tt-server` speaks plain HTTP on the server, and Cloudflare adds HTTPS outside. Leave the other app's route as it is.
4. Save. Cloudflare creates the DNS record itself.

Then skip to the check at the end of this section.

**If it lists `config.yml`**, the tunnel is configured on the server. Add one ingress rule for the API hostname to it; [`deploy/cloudflared-config.example.yml`](../deploy/cloudflared-config.example.yml) shows the rule. The rule must come before the final `http_status:404` rule.

**Server**
```
sudo nano /etc/cloudflared/config.yml
```

Point the hostname at the tunnel in DNS (use your tunnel's name or id).

**Server**
```
cloudflared tunnel route dns <your-tunnel-name> tt-api.example.com
```

Restart `cloudflared` to load the rule.

**Server**
```
sudo systemctl restart cloudflared
```

WebSockets work through a Cloudflare Tunnel by default; there is nothing to switch on for `/ws`. Check from the laptop that the API answers over https (in PowerShell, type `curl.exe`, since `curl` there is a different command). It prints `ok`.

**Laptop**
```
curl https://tt-api.example.com/healthz
```

If this fails with `Connection was reset` while other https sites work, see "The laptop cannot reach the site" in Troubleshooting.

## 6. Cloudflare Pages (the web app)

**How the build works.** Cloudflare's build image has no Rust toolchain or `wasm-bindgen-cli`, and the web app imports the WASM renderer package, which is git-ignored (`web/src/lib/renderer/pkg`). So the build is done on the laptop and the finished files are uploaded with `wrangler` through `npx` (nothing is added to `package.json`). Do not connect the Pages project to Git; use "Direct Upload".

**Prerequisites on the laptop (once).** Rust with the wasm target and the `wasm-bindgen-cli` version that `Cargo.lock` wants (the build script prints the exact command if it is wrong), and Node 22 or newer. Use Git Bash on Windows, not WSL.

**Laptop**
```
rustup target add wasm32-unknown-unknown
```

**Build.** Run these from the repository root, in Git Bash. First build the renderer package.

**Laptop**
```
bash tools/build-renderer.sh
```

Install the web dependencies (once, and after a lockfile change).

**Laptop**
```
npm ci --prefix web
```

Build the site. `VITE_TT_SOCKET_URL` is baked into the files; it must be the `wss://` address of your API, ending in `/ws`.

**Laptop (Git Bash)**
```
VITE_TT_SOCKET_URL=wss://tt-api.example.com/ws npm run build --prefix web
```

In PowerShell, the `NAME=value command` form does not work; set the variable first (it lasts for that window only), then build:

**Laptop (PowerShell)**
```
$env:VITE_TT_SOCKET_URL = 'wss://tt-api.example.com/ws'
```

**Laptop (PowerShell)**
```
npm run build --prefix web
```

If `npm ci` or the build fails with `EPERM ... unlink ... .node`, a dev server from this checkout is still running and holds the file open. Stop it (close its window, or end that `node` process) and run the command again.

Write the Content-Security-Policy file into the build. This is a script (`tools/make-headers.mjs`) rather than a fixed file because the policy names your API origin and lists a hash of SvelteKit's inline start-up script, whose text changes every build. Always run it after `npm run build`.

**Laptop (Git Bash)**
```
TT_API_ORIGIN=https://tt-api.example.com node tools/make-headers.mjs
```

**Laptop (PowerShell)**
```
$env:TT_API_ORIGIN = 'https://tt-api.example.com'
```

**Laptop (PowerShell)**
```
node tools/make-headers.mjs
```

It writes `web/build/_headers`:

| Directive | Allows |
|---|---|
| `default-src 'self'` | only the app's own files unless listed below |
| `script-src 'self' 'wasm-unsafe-eval'` + one `sha256-` hash | the app's scripts, WASM, and the one inline start-up script |
| `connect-src` | the API over `https` and `wss`, and LiveKit Cloud (`wss://*.livekit.cloud`, `https://*.livekit.cloud`) |
| `img-src`, `media-src` | the app, `data:`, `blob:` and the API origin (uploaded maps and tokens) |
| `style-src 'self' 'unsafe-inline'` | inline style attributes (styles cannot run code) |
| `frame-ancestors 'none'`, `object-src 'none'` | no framing, no plugins |

It also sets `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, and a `Permissions-Policy` that allows camera and microphone for the app itself. For a self-hosted LiveKit server instead of LiveKit Cloud, set `TT_LIVEKIT_ORIGINS="wss://livekit.your-host https://livekit.your-host"` when running the script.

**Deploy.** Log in to Cloudflare in the browser (once; nothing is pasted anywhere).

**Laptop**
```
npx wrangler login
```

Create the Pages project (once). The production branch name here is only a label for direct uploads.

**Laptop**
```
npx wrangler pages project create tome-and-tile --production-branch main
```

Upload the build.

**Laptop**
```
npx wrangler pages deploy web/build --project-name tome-and-tile --branch main
```

In the Cloudflare dashboard, open the project, then Custom domains, and add `tt.example.com`. Open `https://tt.example.com/#invite=<an invite link's secret>` (or just the full link you minted) to check sign-in.

## 7. Run the smoke test

After every deploy, run the smoke test from the laptop with the GM invite. Run it from the repository root. It needs Node 22.15 or newer and `npm ci --prefix web` done once (it uses `web/`'s own packages; it adds none). The invite goes in an environment variable so it stays out of your shell history and is never printed.

On Windows, use PowerShell for this. It asks for the link and hides what you paste:

**Laptop (PowerShell)**
```
$s = Read-Host 'GM link' -AsSecureString; $env:TT_SMOKE_INVITE = [Net.NetworkCredential]::new('', $s).Password
```

In bash instead (Linux, macOS), paste the link at the silent prompt and press Enter:

**Laptop (bash)**
```
read -rs TT_SMOKE_INVITE && export TT_SMOKE_INVITE
```

Git Bash on Windows works too, but its terminal can wrap pasted text in invisible "bracketed paste" markers. The smoke test strips those, and it warns (without printing the secret) when the secret is not the 43 characters a minted one has. Then run:

**Laptop**
```
node tools/smoke-test.mjs --socket wss://tt-api.example.com/ws
```

A `FAIL sign in - socket closed (code 4401)` means the server refused the secret. Re-enter the link in the same window you run the test from, and copy only the one link line from what `mint-invites` printed.

It checks, in order: `/healthz`, that a made-up credential is refused, sign-in (a Snapshot comes back), a dice roll (`DiceRolled`), a token move and move back, and an upload of a small PNG that is then fetched back from `/assets`. It prints `PASS`, `FAIL` or `SKIP` for each and exits non-zero if any step failed. With a player's invite the upload step is skipped (only a GM may upload). The test rolls a die in the campaign's chat log and leaves the tokens where they were; a restart clears the roll.

To try the script against a local server instead (`TT_DEV_AUTH=1` is for your laptop only):

**Laptop**
```
node tools/smoke-test.mjs --socket ws://127.0.0.1:8788/ws --token dev:mock-gm
```

Then do a human check: two people on different networks open their links, see each other on the map, roll dice, and turn on video.

## 8. Updating

When there are new commits:

**Server**
```
cd ~/TomeAndTile && git pull --ff-only
```

**Server**
```
cargo build --release --locked -p tt-server --bins
```

**Server**
```
sudo bash deploy/install.sh target/release/tt-server
```

**Server**
```
sudo systemctl restart tome-and-tile
```

The restart resets the campaign to its seed (assets and the members file stay). Tell the players before you do it mid-session. Then re-run the smoke test. If the web app changed, repeat the build and deploy in section 6 on the laptop.

## 9. Backups and restore

`tome-and-tile-backup.timer` runs `backup.sh` nightly (about 03:30). It writes `/var/backups/tome-and-tile/tome-and-tile-<date>.tar.gz` holding the `assets/` folder and `members.json`, readable by root only, and keeps the newest 14.

Check the timer.

**Server**
```
systemctl list-timers tome-and-tile-backup.timer
```

Run a backup now.

**Server**
```
sudo systemctl start tome-and-tile-backup.service
```

**Server**
```
sudo ls -l /var/backups/tome-and-tile
```

To restore, stop the server, unpack the archive over the data directory, give the files back to the service user, and start again. The archive is readable by root only, so unpack it as root. Replace the file name with the archive you want.

**Server**
```
sudo systemctl stop tome-and-tile
```

**Server**
```
sudo tar -xzf /var/backups/tome-and-tile/tome-and-tile-YYYYMMDD-HHMMSS.tar.gz -C /var/lib/tome-and-tile
```

**Server**
```
sudo chown -R tometile:tometile /var/lib/tome-and-tile
```

**Server**
```
sudo systemctl start tome-and-tile
```

The archives hold the members file (secret hashes, not secrets). Keep them on the server; copy them elsewhere only if you protect them the same way.

## 10. Troubleshooting

The service will not start, or restarts in a loop:

**Server**
```
journalctl -u tome-and-tile -n 50 --no-pager
```

The server prints a clear reason at start-up (for example a members file that names a user the seed does not have, or `TT_DEV_AUTH` together with the members file). Secrets are never in the log. If `systemctl status` says the condition failed, `/etc/tome-and-tile/server.env` does not exist yet.

`/healthz` works on the server but not through `https://tt-api.example.com`:

**Server**
```
systemctl status cloudflared --no-pager
```

**Server**
```
journalctl -u cloudflared -n 50 --no-pager
```

Check that the ingress rule is above the `http_status:404` rule, that the port matches `TT_PORT`, and that the DNS route exists.

Sign-in fails for one person: the link was mistyped, or the members file was re-minted after the link was sent. A wrong credential just closes the socket, with no detail by design. Re-mint if needed (section 4).

Uploads fail, or maps show as broken images: check `TT_PUBLIC_URL` (asset links are built from it, so it must be the public `https` API address) and that `/var/lib/tome-and-tile/assets` belongs to `tometile`.

The page loads but is blank, or the socket never connects: open the browser developer console. A message that starts with "Refused to ..." and names `Content-Security-Policy` means the policy blocked something. The message names the blocked address and the directive. If it is your API origin, `TT_API_ORIGIN` was wrong when you ran `make-headers.mjs`; fix it and rebuild and redeploy. If the console shows a failed `wss://` connection with no CSP message, the API is unreachable (see the tunnel checks above) or `VITE_TT_SOCKET_URL` was wrong at build time.

Video does not connect: confirm the three `TT_LIVEKIT_*` values are set, then look at the console for a CSP message naming the LiveKit address (self-hosted LiveKit needs `TT_LIVEKIT_ORIGINS`).

The laptop cannot reach the site: `curl` says `Connection was reset` (or the browser cannot connect) for your domain, while other https sites work and `http://` to the same name answers. Something on that network is cutting https connections to your domain's Cloudflare addresses, so it is not the deployment. On deploy day (2026-12-02) one laptop's network reset every `creaturecauldron.com` name, including the long-running Creature Cauldron site, while the same URLs loaded from outside. To check, open the URL from a phone on mobile data, or put the laptop on a phone hotspot and run the smoke test from there. Players on other networks are not affected.

Changes to `server.env` take effect only after a restart.

**Server**
```
sudo systemctl restart tome-and-tile
```
