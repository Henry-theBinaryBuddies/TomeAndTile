#!/usr/bin/env node
// Smoke test for a running Tome & Tile server. Run it after every deploy.
// Needs Node 22.15 or newer (global WebSocket and fetch, module.registerHooks) and `npm ci` done once in web/
// (it uses web/'s @bufbuild/protobuf and TypeScript). Nothing is added to any
// package.json.
//
//   node tools/smoke-test.mjs --socket wss://tt-api.example.com/ws --invite <link-or-secret>
//   node tools/smoke-test.mjs --socket ws://127.0.0.1:8788/ws --token dev:mock-gm   # local, TT_DEV_AUTH=1
//
// The invite can also come from the TT_SMOKE_INVITE environment variable, which keeps
// it out of shell history. The secret is never printed.
//
// Steps: health, bad sign-in refused, sign in (Hello -> Snapshot), roll dice
// (-> DiceRolled), move a token you control and move it back, upload a small PNG and
// fetch it back. Prints PASS, FAIL or SKIP per step; exits 1 if any step failed.
import { existsSync, readFileSync } from 'node:fs';
import { createRequire, registerHooks } from 'node:module';
import { crc32, deflateSync } from 'node:zlib';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const webDir = join(root, 'web');

// The generated contract code is TypeScript with extensionless imports, enums and no
// node_modules of its own (web/'s Vite config handles all three). Do the same here
// with module hooks, so the test imports exactly the types the web client uses.
const webRequire = createRequire(join(webDir, 'package.json'));
let ts;
try {
	ts = webRequire('typescript');
} catch {
	console.error('smoke-test: run "npm ci" in web/ first (this test uses its TypeScript and @bufbuild/protobuf).');
	process.exit(2);
}
if (typeof registerHooks !== 'function') {
	console.error('smoke-test: needs Node 22.15 or newer.');
	process.exit(2);
}
registerHooks({
	resolve(specifier, context, next) {
		if (specifier.startsWith('@bufbuild/')) {
			// Resolve it as if web/ had imported it.
			return next(specifier, { ...context, parentURL: pathToFileURL(join(webDir, 'package.json')).href });
		}
		if (specifier.startsWith('.') && !/\.[cm]?[jt]s$/.test(specifier) && context.parentURL) {
			const file = fileURLToPath(new URL(`${specifier}.ts`, context.parentURL));
			if (existsSync(file)) return next(pathToFileURL(file).href, context);
		}
		return next(specifier, context);
	},
	load(url, context, next) {
		if (url.startsWith('file:') && url.endsWith('.ts')) {
			const text = readFileSync(fileURLToPath(url), 'utf8');
			const out = ts.transpileModule(text, {
				compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 }
			});
			return { format: 'module', source: out.outputText, shortCircuit: true };
		}
		return next(url, context);
	}
});

let proto, contracts;
try {
	proto = await import(pathToFileURL(webRequire.resolve('@bufbuild/protobuf')).href);
	contracts = await import(pathToFileURL(join(root, 'contracts', 'ts', 'src', 'index.ts')).href);
} catch (error) {
	console.error('smoke-test: could not load the contract types. Run "npm ci" in web/ first, and use Node 22.15+.');
	console.error(String(error?.message ?? error));
	process.exit(2);
}
const { create, toBinary, fromBinary } = proto;
const { ClientMessageSchema, ServerMessageSchema, HelloSchema, IntentSchema, AssetRefSchema, Role } = contracts;

// ---------------------------------------------------------------- arguments

function usage(message) {
	if (message) console.error(`smoke-test: ${message}`);
	console.error('usage: node tools/smoke-test.mjs --socket <ws(s)://host/ws> (--invite <link-or-secret> | --token <dev:user>)');
	process.exit(2);
}

const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) {
	const key = process.argv[i];
	if (!key.startsWith('--') || process.argv[i + 1] === undefined) usage(`bad argument ${key}`);
	args.set(key.slice(2), process.argv[i + 1]);
}
const socketUrl = args.get('socket');
if (!socketUrl) usage('--socket is required');
let socketParsed;
try {
	socketParsed = new URL(socketUrl);
} catch {
	usage('--socket is not a URL');
}
if (!['ws:', 'wss:'].includes(socketParsed.protocol)) usage('--socket must start with ws:// or wss://');

let credential = args.get('token') ?? '';
const inviteArg = args.get('invite') ?? process.env.TT_SMOKE_INVITE ?? '';
if (!credential && inviteArg) {
	// A pasted link is `https://site/#invite=<secret>`; a bare secret works too.
	// Some terminals (Git Bash's mintty, for one) wrap pasted text in bracketed-paste
	// markers (ESC[200~ ... ESC[201~) that `read` keeps, so drop those, then keep only
	// the secret's own characters (base64url) so nothing trailing is sent with it.
	const cleaned = inviteArg.replace(/\x1b\[20[01]~/g, '').trim();
	const at = cleaned.indexOf('#invite=');
	const tail = at >= 0 ? cleaned.slice(at + '#invite='.length) : cleaned;
	credential = tail.match(/^[A-Za-z0-9_-]*/)[0];
	if (credential.length !== 43) {
		console.error(
			`smoke-test: warning: the invite secret is ${credential.length} characters; a minted secret is 43. ` +
				'Check the pasted link (the secret itself is not printed).'
		);
	}
}
if (!credential) usage('give --invite (or --token for dev sign-in)');
credential = credential.trim();

const httpBase = `${socketParsed.protocol === 'wss:' ? 'https:' : 'http:'}//${socketParsed.host}`;

// ------------------------------------------------------------------ helpers

let failed = 0;
function report(status, step, detail = '') {
	if (status === 'FAIL') failed += 1;
	console.log(`${status}  ${step}${detail ? ` - ${detail}` : ''}`);
}

const TIMEOUT_MS = 10_000;

/** One socket with a queue of decoded ServerMessages and `next(predicate)` to wait for one. */
function openSocket(sendHelloWith) {
	return new Promise((resolveOpen, rejectOpen) => {
		const ws = new WebSocket(socketUrl);
		ws.binaryType = 'arraybuffer';
		const queue = [];
		const waiters = [];
		let closed = null;
		const conn = {
			get closed() {
				return closed;
			},
			send(message) {
				ws.send(toBinary(ClientMessageSchema, create(ClientMessageSchema, message)));
			},
			next(predicate, ms = TIMEOUT_MS) {
				const found = queue.findIndex(predicate);
				if (found >= 0) return Promise.resolve(queue.splice(found, 1)[0]);
				if (closed) return Promise.reject(new Error(`socket closed (${closed})`));
				return new Promise((res, rej) => {
					const waiter = { predicate, res, rej, timer: setTimeout(() => rej(new Error('timed out')), ms) };
					waiters.push(waiter);
				});
			},
			close() {
				ws.close();
			}
		};
		const opener = setTimeout(() => rejectOpen(new Error('could not connect')), TIMEOUT_MS);
		ws.onopen = () => {
			clearTimeout(opener);
			conn.send({ kind: { case: 'hello', value: create(HelloSchema, { campaignId: '', sessionToken: sendHelloWith, lastSeq: 0n }) } });
			resolveOpen(conn);
		};
		ws.onerror = () => {};
		ws.onclose = (event) => {
			clearTimeout(opener);
			closed = `code ${event.code}`;
			for (const w of waiters.splice(0)) {
				clearTimeout(w.timer);
				w.rej(new Error(`socket closed (${closed})`));
			}
			rejectOpen(new Error(`socket closed before open (${closed})`));
		};
		ws.onmessage = (event) => {
			let message;
			try {
				message = fromBinary(ServerMessageSchema, new Uint8Array(event.data));
			} catch {
				return;
			}
			const at = waiters.findIndex((w) => w.predicate(message));
			if (at >= 0) {
				const [w] = waiters.splice(at, 1);
				clearTimeout(w.timer);
				w.res(message);
			} else {
				queue.push(message);
			}
		};
	});
}

const isSnapshot = (m) => m.kind.case === 'snapshot';
const rejectionFor = (id) => (m) => m.kind.case === 'intentRejected' && m.kind.value.clientIntentId === id;

function sendIntent(conn, id, kind) {
	conn.send({ kind: { case: 'intent', value: create(IntentSchema, { clientIntentId: id, kind }) } });
}

/** Wait for an event of `kindCase` caused by intent `id`, or a rejection of it. */
async function expectEvent(conn, id, kindCase) {
	const m = await conn.next(
		(x) => rejectionFor(id)(x) || (x.kind.case === 'event' && x.kind.value.clientIntentId === id && x.kind.value.kind.case === kindCase)
	);
	if (m.kind.case === 'intentRejected') throw new Error(`refused: ${m.kind.value.code}`);
	return m.kind.value;
}

/** A small valid RGB PNG, built with built-ins only. */
function tinyPng(size = 32) {
	const chunk = (type, data) => {
		const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
		const out = Buffer.alloc(8 + data.length + 4);
		out.writeUInt32BE(data.length, 0);
		body.copy(out, 4);
		out.writeUInt32BE(crc32(body), 8 + data.length);
		return out;
	};
	const ihdr = Buffer.alloc(13);
	ihdr.writeUInt32BE(size, 0);
	ihdr.writeUInt32BE(size, 4);
	ihdr[8] = 8; // bit depth
	ihdr[9] = 2; // RGB
	const row = Buffer.alloc(1 + size * 3, 0x7f); // grey pixels
	row[0] = 0; // filter: none
	const raw = Buffer.concat(Array.from({ length: size }, () => row));
	return Buffer.concat([
		Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
		chunk('IHDR', ihdr),
		chunk('IDAT', deflateSync(raw)),
		chunk('IEND', Buffer.alloc(0))
	]);
}

// -------------------------------------------------------------------- steps

console.log(`smoke-test: ${socketParsed.protocol}//${socketParsed.host}${socketParsed.pathname}`);

// 1. The HTTP side answers.
try {
	const response = await fetch(`${httpBase}/healthz`, { signal: AbortSignal.timeout(TIMEOUT_MS) });
	const body = (await response.text()).trim();
	if (response.ok && body === 'ok') report('PASS', 'health', '/healthz answers ok');
	else report('FAIL', 'health', `/healthz gave HTTP ${response.status}`);
} catch (error) {
	report('FAIL', 'health', String(error?.message ?? error));
}

// 2. A made-up credential is refused (the server closes the socket without a Snapshot).
try {
	const bad = await openSocket('smoke-test-not-a-real-credential');
	try {
		await bad.next(isSnapshot, 3000);
		report('FAIL', 'bad sign-in refused', 'a made-up credential got a Snapshot');
	} catch (error) {
		if (String(error.message).startsWith('socket closed')) report('PASS', 'bad sign-in refused', 'socket closed with no Snapshot');
		else report('FAIL', 'bad sign-in refused', 'the socket stayed open without answering');
	}
	bad.close();
} catch (error) {
	// Closing before the open event counts as refusal too.
	if (String(error.message).startsWith('socket closed')) report('PASS', 'bad sign-in refused', 'socket closed');
	else report('FAIL', 'bad sign-in refused', String(error.message));
}

// 3. Sign in.
let conn = null;
let snapshot = null;
try {
	conn = await openSocket(credential);
	snapshot = (await conn.next(isSnapshot)).kind.value;
	const member = snapshot.members.find((m) => m.userId === snapshot.userId);
	report('PASS', 'sign in', `Snapshot at seq ${snapshot.seq}, role ${Role[snapshot.role] ?? snapshot.role}${member ? `, member "${member.displayName}"` : ''}`);
} catch (error) {
	report('FAIL', 'sign in', String(error.message));
}

if (conn && snapshot) {
	let counter = 0;
	const id = (label) => `smoke-${label}-${Date.now()}-${(counter += 1)}`;

	// 4. Dice.
	try {
		const intentId = id('dice');
		sendIntent(conn, intentId, { case: 'rollDice', value: { notation: '1d20', label: 'smoke test' } });
		const event = await expectEvent(conn, intentId, 'diceRolled');
		const roll = event.kind.value.roll;
		if (roll && roll.total >= 1 && roll.total <= 20) report('PASS', 'roll dice', `1d20 -> ${roll.total}`);
		else report('FAIL', 'roll dice', 'DiceRolled had no usable total');
	} catch (error) {
		report('FAIL', 'roll dice', String(error.message));
	}

	// 5. Move a token this member controls, then put it back so the table is unchanged.
	try {
		const isGm = snapshot.role === Role.GM;
		const mine = snapshot.tokens.find((t) => t.position && (isGm || t.controllerUserIds.includes(snapshot.userId)));
		if (!mine) {
			report('SKIP', 'move token', 'this member controls no token');
		} else {
			const from = { x: mine.position.x, y: mine.position.y };
			const move = (to) => {
				const intentId = id('move');
				sendIntent(conn, intentId, { case: 'moveToken', value: { tokenId: mine.tokenId, levelId: mine.levelId, path: [to] } });
				return expectEvent(conn, intentId, 'tokenMoved');
			};
			await move({ x: from.x + 1, y: from.y });
			await move(from);
			report('PASS', 'move token', `"${mine.name || mine.tokenId}" moved and moved back`);
		}
	} catch (error) {
		report('FAIL', 'move token', String(error.message));
	}

	// 6. Upload the way the web client does, then fetch the file back.
	try {
		if (snapshot.role !== Role.GM) {
			report('SKIP', 'upload and fetch', 'only a GM may upload (sign in with the GM invite to test this)');
		} else {
			const campaignId = snapshot.scenes[0]?.campaignId;
			if (!campaignId) throw new Error('the Snapshot has no campaign id');
			const png = tinyPng();
			const response = await fetch(`${httpBase}/campaigns/${encodeURIComponent(campaignId)}/assets`, {
				method: 'POST',
				headers: { Authorization: `Bearer ${credential}`, 'Content-Type': 'image/png' },
				body: png,
				signal: AbortSignal.timeout(30_000)
			});
			if (!response.ok) {
				let code = `http_${response.status}`;
				try {
					const body = await response.json();
					if (typeof body?.code === 'string' && /^[a-z_]{1,40}$/.test(body.code)) code = body.code;
				} catch {
					// not JSON: keep the status
				}
				throw new Error(`upload refused: ${code}`);
			}
			const asset = fromBinary(AssetRefSchema, new Uint8Array(await response.arrayBuffer()));
			if (!asset.assetId || !asset.url) throw new Error('the answer was not an AssetRef');
			const assetOrigin = new URL(asset.url).origin;
			const fetched = await fetch(asset.url, { signal: AbortSignal.timeout(TIMEOUT_MS) });
			if (!fetched.ok) throw new Error(`GET ${assetOrigin}/assets/... gave HTTP ${fetched.status}`);
			const bytes = Buffer.from(await fetched.arrayBuffer());
			if (!bytes.equals(png)) throw new Error('the file served back differs from the one uploaded');
			const note = assetOrigin === httpBase ? '' : ` (asset links use ${assetOrigin}, not the socket host: check TT_PUBLIC_URL)`;
			report('PASS', 'upload and fetch', `${png.length}-byte PNG stored and served back${note}`);
		}
	} catch (error) {
		report('FAIL', 'upload and fetch', String(error.message));
	}
}

conn?.close();
console.log(failed === 0 ? 'smoke-test: all steps passed' : `smoke-test: ${failed} step(s) FAILED`);
process.exit(failed === 0 ? 0 : 1);
