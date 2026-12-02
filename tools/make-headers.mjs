#!/usr/bin/env node
// Write the Cloudflare Pages `_headers` file into the built web app (web/build).
// Run after `npm run build` in web/. Node built-ins only.
//
//   TT_API_ORIGIN=https://api.tt.example.com node tools/make-headers.mjs [build-dir]
//
// Why a script and not a static file: the policy names the API origin, which differs
// per deployment, and SvelteKit's built index.html has one inline bootstrap script
// whose text changes every build (it holds the build version). The script hashes
// every inline <script> it finds and lists the hashes in `script-src`, so no
// 'unsafe-inline' is needed for scripts.
//
// Optional: TT_LIVEKIT_ORIGINS, a space-separated list that replaces the default
// LiveKit Cloud origins (use it for a self-hosted LiveKit server).
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const buildDir = resolve(process.argv[2] ?? join(root, 'web', 'build'));

function fail(message) {
	console.error(`make-headers: ${message}`);
	process.exit(1);
}

const apiRaw = (process.env.TT_API_ORIGIN ?? '').trim();
if (!apiRaw) fail('set TT_API_ORIGIN to the API origin, e.g. https://api.tt.example.com');
let api;
try {
	api = new URL(apiRaw);
} catch {
	fail('TT_API_ORIGIN is not a valid URL');
}
if (api.protocol !== 'https:') fail('TT_API_ORIGIN must be an https:// origin');
const apiHttps = api.origin;
const apiWss = `wss://${api.host}`;

const livekit = (process.env.TT_LIVEKIT_ORIGINS ?? 'wss://*.livekit.cloud https://*.livekit.cloud')
	.split(/\s+/)
	.filter(Boolean);

let html;
try {
	html = readFileSync(join(buildDir, 'index.html'), 'utf8');
} catch {
	fail(`no index.html in ${buildDir}; run "npm run build" in web/ first`);
}

// Hash the exact text between the tags, as the browser does.
const hashes = [];
for (const match of html.matchAll(/<script(?![^>]*\ssrc=)[^>]*>([\s\S]*?)<\/script>/gi)) {
	const digest = createHash('sha256').update(match[1]).digest('base64');
	hashes.push(`'sha256-${digest}'`);
}
if (hashes.length === 0) fail('found no inline script in index.html; the build output changed shape');

const csp = [
	"default-src 'self'",
	`script-src 'self' 'wasm-unsafe-eval' ${hashes.join(' ')}`,
	// Svelte and SvelteKit write inline style attributes; styles cannot run code.
	"style-src 'self' 'unsafe-inline'",
	`connect-src 'self' ${apiHttps} ${apiWss} ${livekit.join(' ')}`,
	`img-src 'self' data: blob: ${apiHttps}`,
	`media-src 'self' blob: ${apiHttps}`,
	"font-src 'self'",
	"worker-src 'self' blob:",
	"object-src 'none'",
	"base-uri 'self'",
	"form-action 'self'",
	"frame-ancestors 'none'"
].join('; ');

const headers = `/*
  Content-Security-Policy: ${csp}
  X-Content-Type-Options: nosniff
  Referrer-Policy: no-referrer
  Permissions-Policy: camera=(self), microphone=(self), geolocation=()

/_app/immutable/*
  Cache-Control: public, max-age=31536000, immutable
`;

writeFileSync(join(buildDir, '_headers'), headers);
console.log(`make-headers: wrote ${join(buildDir, '_headers')} (api ${apiHttps}, ${hashes.length} inline script hash)`);
