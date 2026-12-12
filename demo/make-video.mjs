// One command for the whole demo video: `npm run video` in demo/.
//
//   1. builds and starts tt-server on 127.0.0.1 with dev sign-in, the demo campaign and its pictures,
//      and the web app (vite dev) pointed at it,
//   2. records the scenes in scenes.mjs (record.mjs),
//   3. stops both programs, and
//   4. assembles demo/tome-and-tile-demo.mp4 with captions (assemble.mjs).
//
// Flags: --record-only, --assemble-only (reuse the last recording in demo/.work; needs a run with
// --keep-frames or --record-only before it), --headed (show the browser), --software-gl (draw
// WebGL with SwiftShader instead of the GPU), --keep-frames (keep demo/.work/frames afterwards).
import { rmSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { startStack } from './lib/stack.mjs';
import { findFfmpeg } from './lib/ffmpeg.mjs';
import { record } from './record.mjs';
import { assemble } from './assemble.mjs';

const demo = path.dirname(fileURLToPath(import.meta.url));
const root = path.dirname(demo);
const work = path.join(demo, '.work');
const out = path.join(demo, 'tome-and-tile-demo.mp4');
const args = new Set(process.argv.slice(2));

async function main() {
	const started = Date.now();
	if (!args.has('--record-only')) findFfmpeg(); // fail early, before recording
	if (!args.has('--assemble-only')) {
		const stack = await startStack(root);
		const stopStack = () => stack.stop(); // safe to call more than once
		// Stop both programs however this process ends: Ctrl+C, a kill, or a crash (killTree is
		// synchronous, so it also works in the 'exit' handler).
		process.once('exit', stopStack);
		process.once('SIGINT', () => {
			stopStack();
			process.exit(130);
		});
		process.once('SIGTERM', () => {
			stopStack();
			process.exit(143);
		});
		try {
			await record({
				webUrl: stack.webUrl,
				work,
				headed: args.has('--headed'),
				softwareGl: args.has('--software-gl')
			});
		} finally {
			stopStack();
		}
	}
	if (!args.has('--record-only')) {
		const seconds = assemble({ work, out });
		rmSync(path.join(work, 'seq'), { recursive: true, force: true });
		if (!args.has('--keep-frames')) rmSync(path.join(work, 'frames'), { recursive: true, force: true });
		console.log(`Done: ${path.relative(root, out)} (${seconds.toFixed(1)} s of video)`);
	}
	console.log(`Took ${Math.round((Date.now() - started) / 1000)} s.`);
}

main().catch((e) => {
	console.error(`make-video: ${e.message}`);
	process.exit(1);
});
