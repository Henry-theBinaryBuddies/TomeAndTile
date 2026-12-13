// Starts the real tt-server and the web app (vite dev) on loopback for the recording, and stops
// them again by process id. Nothing here reads a .env file: the server gets a clean environment
// with only the TT_* values set below (dev sign-in, the demo seed, a temporary asset folder), and
// it runs from a fresh temporary folder.
import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync } from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

export const SERVER_PORT = Number(process.env.DEMO_SERVER_PORT || 8798);
export const WEB_PORT = Number(process.env.DEMO_WEB_PORT || 5199);
const HOST = '127.0.0.1';

function log(text) {
	console.log(`[stack] ${text}`);
}

function portOpen(port) {
	return new Promise((resolve) => {
		const socket = net.connect({ host: HOST, port });
		socket.once('connect', () => {
			socket.destroy();
			resolve(true);
		});
		socket.once('error', () => resolve(false));
		socket.setTimeout(500, () => {
			socket.destroy();
			resolve(false);
		});
	});
}

const IS_WINDOWS = process.platform === 'win32';

/**
 * Keep the last lines a child writes to stderr, to show if it fails to start. Only the server
 * (RUST_LOG=warn, no secrets in its environment) and vite write here.
 */
function keepTail(child, lines = 40) {
	const tail = [];
	let partial = '';
	child.stderr.setEncoding('utf8');
	child.stderr.on('data', (chunk) => {
		const parts = (partial + chunk).split(/\r?\n/);
		partial = parts.pop() ?? '';
		tail.push(...parts.filter((l) => l.trim() !== ''));
		if (tail.length > lines) tail.splice(0, tail.length - lines);
	});
	return () => [...tail, partial].filter((l) => l.trim() !== '').join('\n');
}

async function waitForPort(port, child, what, timeoutMs, tail) {
	const why = () => {
		const text = tail();
		return text ? `; its last output:\n${text}` : '';
	};
	const deadline = Date.now() + timeoutMs;
	while (Date.now() < deadline) {
		if (child.exitCode !== null) throw new Error(`${what} exited early (code ${child.exitCode})${why()}`);
		if (await portOpen(port)) return;
		await new Promise((r) => setTimeout(r, 300));
	}
	throw new Error(`${what} did not start listening on ${HOST}:${port} in time${why()}`);
}

/**
 * Kill one process and its children, by exact process id. On macOS and Linux the children are
 * started in their own process group (`detached`), so the whole group gets the signal.
 */
export function killTree(pid) {
	if (!pid) return;
	if (IS_WINDOWS) {
		spawnSync('taskkill', ['/PID', String(pid), '/T', '/F'], { stdio: 'ignore' });
		return;
	}
	try {
		process.kill(-pid, 'SIGTERM');
	} catch {
		try {
			process.kill(pid, 'SIGTERM');
		} catch {
			// Already gone.
		}
	}
}

/** `cargo build -p tt-server` and return the built binary's path (honours CARGO_TARGET_DIR). */
function buildServer(root) {
	log('building tt-server (cargo build -p tt-server)...');
	const out = spawnSync('cargo', ['build', '-p', 'tt-server', '--message-format=json-render-diagnostics'], {
		cwd: root,
		encoding: 'utf8',
		stdio: ['ignore', 'pipe', 'inherit'],
		maxBuffer: 256 * 1024 * 1024,
		shell: false
	});
	if (out.error) throw new Error(`could not run cargo: ${out.error.message}. Install Rust (rustup).`);
	if (out.status !== 0) throw new Error('cargo build -p tt-server failed');
	let exe = null;
	for (const line of out.stdout.split(/\r?\n/)) {
		if (!line.startsWith('{')) continue;
		const msg = JSON.parse(line);
		if (msg.reason === 'compiler-artifact' && msg.target?.name === 'tt-server' && msg.executable) {
			exe = msg.executable;
		}
	}
	if (!exe) throw new Error('cargo did not report the tt-server binary');
	return exe;
}

// Everything startStack starts, kept at module level so stopStack() can stop it from a signal
// handler that make-video.mjs installs before anything is started (a Ctrl+C while the server or
// vite is still starting up must stop them too).
const children = [];
const tempDirs = [];

/**
 * Stop every program startStack started, by exact process id, and remove its temporary asset
 * folder. Synchronous (so it also works in an 'exit' handler) and safe to call more than once.
 */
export function stopStack() {
	while (children.length) {
		const child = children.pop();
		if (child.exitCode === null && child.signalCode === null) {
			log(`stopping pid ${child.pid}`);
			killTree(child.pid);
		}
	}
	while (tempDirs.length) {
		try {
			rmSync(tempDirs.pop(), { recursive: true, force: true });
		} catch {
			// A file still locked by the stopping server; the temp folder is cleaned by the OS.
		}
	}
}

/**
 * Start the server and the web app. Returns { webUrl, stop }. Fails if either port is taken, so a
 * server that is already running (with other settings) is never recorded by mistake.
 */
export async function startStack(root) {
	const web = path.join(root, 'web');
	const vite = path.join(web, 'node_modules', 'vite', 'bin', 'vite.js');
	const pkg = path.join(web, 'src', 'lib', 'renderer', 'pkg', 'tt_renderer_bg.wasm');
	if (!existsSync(vite)) throw new Error('web/node_modules is missing: run `npm ci` in web/ first');
	if (!existsSync(pkg)) throw new Error('the renderer is not built: run `bash tools/build-renderer.sh` first');
	for (const port of [SERVER_PORT, WEB_PORT]) {
		if (await portOpen(port)) throw new Error(`port ${port} is already in use; stop that program first`);
	}

	const exe = buildServer(root);
	const work = mkdtempSync(path.join(os.tmpdir(), 'tt-demo-'));
	tempDirs.push(work);
	const assets = path.join(work, 'assets');
	mkdirSync(assets);
	const demoAssets = path.join(root, 'contracts', 'fixtures', 'seeds', 'demo-assets');
	let copied = 0;
	for (const name of readdirSync(demoAssets)) {
		if (!name.endsWith('.png')) continue;
		copyFileSync(path.join(demoAssets, name), path.join(assets, name));
		copied++;
	}
	log(`copied ${copied} demo pictures into a temporary asset folder`);

	// A clean environment: drop every TT_* value the shell may hold (video keys and so on).
	const serverEnv = {};
	for (const [k, v] of Object.entries(process.env)) if (!k.startsWith('TT_')) serverEnv[k] = v;
	Object.assign(serverEnv, {
		TT_BIND: HOST,
		TT_PORT: String(SERVER_PORT),
		TT_DEV_AUTH: '1',
		TT_SEED: path.join(root, 'contracts', 'fixtures', 'seeds', 'demo-campaign.json'),
		TT_ASSET_DIR: assets,
		RUST_LOG: 'warn'
	});
	try {
		const detached = !IS_WINDOWS; // its own process group, killed as a whole
		const server = spawn(exe, [], { cwd: work, env: serverEnv, stdio: ['ignore', 'ignore', 'pipe'], detached });
		children.push(server);
		const serverTail = keepTail(server); // also keeps the pipe drained
		log(`tt-server pid ${server.pid}, ws://${HOST}:${SERVER_PORT}/ws`);
		await waitForPort(SERVER_PORT, server, 'tt-server', 60_000, serverTail);

		const webEnv = { ...process.env, VITE_TT_SOCKET_URL: `ws://${HOST}:${SERVER_PORT}/ws` };
		const app = spawn(
			process.execPath,
			[vite, 'dev', '--port', String(WEB_PORT), '--strictPort', '--host', HOST],
			{ cwd: web, env: webEnv, stdio: ['ignore', 'ignore', 'pipe'], detached }
		);
		children.push(app);
		const appTail = keepTail(app);
		log(`vite pid ${app.pid}, http://${HOST}:${WEB_PORT}/`);
		await waitForPort(WEB_PORT, app, 'vite', 60_000, appTail);
	} catch (e) {
		stopStack();
		throw e;
	}
	return { webUrl: `http://${HOST}:${WEB_PORT}`, stop: stopStack, pids: () => children.map((c) => c.pid) };
}
