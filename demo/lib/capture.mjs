// Screen capture of one Playwright page through the Chrome DevTools screencast: every frame Chrome
// paints is saved as a JPEG with its paint time, and scene marks are taken on the same clock, so
// the captions can be placed exactly where each scene starts.
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';

export async function startCapture(page, dir) {
	mkdirSync(dir, { recursive: true });
	const cdp = await page.context().newCDPSession(page);
	const frames = [];
	let n = 0;
	let stopped = false;
	cdp.on('Page.screencastFrame', async ({ data, metadata, sessionId }) => {
		if (!stopped) {
			const file = `f${String(n++).padStart(6, '0')}.jpg`;
			writeFileSync(path.join(dir, file), Buffer.from(data, 'base64'));
			frames.push({ file, t: metadata.timestamp });
		}
		try {
			await cdp.send('Page.screencastFrameAck', { sessionId });
		} catch {
			// The session closed while a frame was in flight.
		}
	});
	await cdp.send('Page.startScreencast', {
		format: 'jpeg',
		quality: 88,
		maxWidth: 1920,
		maxHeight: 1080,
		everyNthFrame: 1
	});
	return {
		frames,
		/** Seconds on the screencast's clock (wall time, like `metadata.timestamp`). */
		now: () => Date.now() / 1000,
		async stop() {
			stopped = true;
			await cdp.send('Page.stopScreencast').catch(() => {});
			await cdp.detach().catch(() => {});
			return frames;
		}
	};
}
