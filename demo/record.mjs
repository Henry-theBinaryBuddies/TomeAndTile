// Records the demo: one headless Chromium page with the GM's and a player's view of the real web
// app side by side, driven with real mouse and keyboard input while every painted frame is saved.
// Writes <work>/frames/*.jpg, <work>/timeline.json (frame times and scene marks) and the title and
// closing cards. See README.md; make-video.mjs runs this and then assemble.mjs.
import { createRequire } from 'node:module';
import { writeFileSync, mkdirSync, rmSync } from 'node:fs';
import path from 'node:path';
import { startCapture } from './lib/capture.mjs';
import { harnessHtml, SHOWN, LABEL_H, CAPTION_TOP } from './lib/harness.mjs';
import { titleCard, closingCard } from './lib/cards.mjs';
import { Pointer, View, sleep } from './lib/table.mjs';
import { play, PAN, KITE_2, KITE_2_FROM } from './scenes.mjs';

const require = createRequire(import.meta.url);

/** How much taller (CSS px) the GM's Initiative bar is made than the player's. */
const GM_EXTRA = 100;

/** Scene marks on the capture clock: captions, parts to cut and parts to speed up. */
export class Timeline {
	constructor(clock) {
		this.clock = clock;
		this.marks = [];
	}
	scene(caption) {
		this.marks.push({ t: this.clock(), type: 'scene', caption });
		console.log(`[scene] ${caption.replace(/\n/g, ' ')}`);
	}
	async cut(fn) {
		this.marks.push({ t: this.clock(), type: 'cut' });
		await fn();
		this.marks.push({ t: this.clock(), type: 'keep' });
	}
	async fast(rate, fn) {
		this.marks.push({ t: this.clock(), type: 'speed', rate });
		await fn();
		this.marks.push({ t: this.clock(), type: 'speed', rate: 1 });
	}
	end() {
		this.marks.push({ t: this.clock(), type: 'end' });
	}
}

async function shot(page, html, file) {
	await page.setContent(html, { waitUntil: 'load' });
	await page.screenshot({ path: file, type: 'jpeg', quality: 92 });
}

/**
 * Graphics for the map (WebGPU, or WebGL2 where WebGPU is missing) and the 3D dice (WebGL): the
 * GPU by default. On Windows the headless browser ships without the DXC shader compiler, so WebGPU
 * is told to use the older FXC one. `softwareGl` instead draws everything with Chrome's software
 * renderer (SwiftShader): slower, fewer frames a second, but it works on any machine.
 */
function browserArgs(softwareGl) {
	if (softwareGl) return ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'];
	const args = ['--ignore-gpu-blocklist', '--enable-unsafe-swiftshader'];
	if (process.platform === 'win32') args.push('--use-angle=d3d11', '--disable-dawn-features=use_dxc');
	return args;
}

export async function record({ webUrl, work, headed = false, softwareGl = false }) {
	let chromium;
	try {
		({ chromium } = require('playwright'));
	} catch {
		throw new Error('Playwright is not installed: run `npm ci` in demo/ (then `npx playwright install chromium`)');
	}
	rmSync(path.join(work, 'frames'), { recursive: true, force: true });
	mkdirSync(work, { recursive: true });
	const browser = await chromium.launch({ headless: !headed, args: browserArgs(softwareGl) });
	try {
		const context = await browser.newContext({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: 1 });

		const cards = await context.newPage();
		await shot(cards, titleCard, path.join(work, 'title.jpg'));
		await shot(cards, closingCard, path.join(work, 'closing.jpg'));
		await cards.close();

		const page = await context.newPage();
		let rightLabel = 'Player view (Mock Player: Aldric, Kael, Mordecai)';
		await page.route(`${webUrl}/__demo`, (route) =>
			route.fulfill({
				contentType: 'text/html',
				body: harnessHtml(
					{ label: 'GM view (Mock GM)', src: '/?token=dev:mock-gm' },
					{ label: rightLabel, src: '/?token=dev:mock-player' }
				)
			})
		);
		await page.goto(`${webUrl}/__demo`);
		const pointer = new Pointer(page);
		const gm = new View(page, pointer, 'left', 0);
		const pl = new View(page, pointer, 'right', SHOWN.width);
		await Promise.all([gm.waitForMap(), pl.waitForMap()]);

		const capture = await startCapture(page, path.join(work, 'frames'));
		const t = new Timeline(capture.now);

		// Set-up, before the first caption (not in the video):
		// - the GM closes their How to play card (the player's stays open for scene 2);
		// - while the whole map is still in view, the GM moves Cinderkite 2 from the far end of the
		//   nave to a cell that stays in view and in Sacred Flame range of Bronna (scene 11);
		// - both views open the Initiative bar a little taller, so the turn order fits; and
		// - both views pan the map into the open middle, between the docked panels.
		await sleep(1500); // token portraits finish loading
		await gm.press(gm.ui.getByRole('button', { name: 'Got it' }));
		await gm.dragToken(KITE_2_FROM, KITE_2, 500);
		for (const view of [gm, pl]) {
			// The GM's rows carry more controls and wrap onto more lines, and the round, every row
			// and End turn have to fit without scrolling (pressing End turn would scroll the panel and
			// hide the top rows), so the GM's bar grows more. The map canvas sits under the panels and
			// does not move, so the GM's map is panned down by the same extra amount.
			const grow = view === gm ? 100 + GM_EXTRA : 100;
			const splitter = view.ui.locator('.dock-splitter.top [role="separator"]');
			const sb = await splitter.boundingBox();
			if (!sb) throw new Error('the Initiative bar has no splitter');
			// Near its left end: the player's How to play card covers the middle.
			const from = { x: sb.x + 100, y: sb.y + sb.height / 2 };
			await view.dragPage(from, { x: from.x, y: from.y + grow * view.scale }, 300);
			await view.pan(PAN.dx, PAN.dy);
			if (view === gm) await view.pan(0, GM_EXTRA);
		}
		await pointer.glide({ x: 1500, y: 700 }, 200);
		await sleep(1500);

		const setLabel = (index, text) =>
			page.evaluate(([i, s]) => (document.querySelectorAll('.label')[i].textContent = s), [index, text]);

		/** The page y of a view's Initiative bar splitter (its bottom edge). */
		const splitterBox = async (view) => {
			const sb = await view.ui.locator('.dock-splitter.top [role="separator"]').boundingBox();
			if (!sb) throw new Error('the Initiative bar has no splitter');
			return sb;
		};

		// Scene 11: the right view signs in again as the second player (cut from the video). Both
		// frames are same-origin, so they share localStorage and its saved layout (tt:layout:v2):
		// the reloaded view starts with whichever view saved its layout last, which could be the
		// GM's taller bar. So the player's bar height is noted first and set again afterwards.
		const switchPlayer = async () => {
			const before = await splitterBox(pl);
			rightLabel = 'Player 2 view (Mock Player 2: Borin, Bronna)';
			await setLabel(1, rightLabel);
			// Wait for the new document itself (it lists Bronna, the old one does not) before
			// looking for its map, so nothing below acts on the old page while it unloads.
			const loaded = page.waitForEvent('framenavigated', {
				predicate: (f) => f.parentFrame() === page.mainFrame() && f.url().includes('mock-player-2'),
				timeout: 30_000
			});
			await page.evaluate(() => (document.getElementById('right').src = '/?token=dev:mock-player-2'));
			await loaded;
			await pl.ui.locator('.who select option', { hasText: 'Bronna Ironhearth' }).waitFor({ state: 'attached', timeout: 30_000 });
			await pl.waitForMap();
			await sleep(1500);
			const after = await splitterBox(pl);
			if (Math.abs(after.y - before.y) > 2) {
				const from = { x: after.x + 100, y: after.y + after.height / 2 };
				await pl.dragPage(from, { x: from.x, y: from.y + (before.y - after.y) }, 300);
				const fixed = await splitterBox(pl);
				if (Math.abs(fixed.y - before.y) > 2) throw new Error("could not restore the player's Initiative bar height");
			}
			await pl.pan(PAN.dx, PAN.dy);
			await pl.ui.locator('.who select').selectOption({ label: 'Bronna Ironhearth' });
			await pointer.glide({ x: 1500, y: 700 }, 200);
			await sleep(1200);
		};

		// Scene 12: the right view becomes a phone-sized screen (cut from the video while it changes).
		const phone = async () => {
			const w = 390;
			const h = 844;
			const left = SHOWN.width + (SHOWN.width - w) / 2;
			const top = LABEL_H + (CAPTION_TOP - LABEL_H - h) / 2;
			await setLabel(1, `Player 2 on a phone-sized screen (${w} x ${h})`);
			await page.evaluate(
				([l, tp, ww, hh]) => {
					const f = document.getElementById('right');
					Object.assign(f.style, {
						left: `${l}px`,
						top: `${tp}px`,
						width: `${ww}px`,
						height: `${hh}px`,
						transform: 'none',
						borderRadius: '18px',
						outline: '6px solid #3a4654'
					});
				},
				[left, top, w, h]
			);
			pl.left = left;
			pl.top = top;
			pl.scale = 1;
			await sleep(1200);
			// The map keeps its camera when the window shrinks, so the west room is now off screen to
			// the left: drag it back into view (left edge at x = -10, top edge 150 px down), pressing
			// on empty ground in the west room.
			const { z, ox, oy } = pl.cam;
			await pl.pan(Math.round((ox + 10) * z), Math.round(oy * z + 150), { x: w - 20, y: 600 });
			await pointer.glide({ x: 1860, y: 600 }, 200); // beside the phone, above the caption band
			await sleep(800);
		};

		try {
			await play({ t, gm, pl, page, switchPlayer, phone });
		} finally {
			const frames = await capture.stop();
			writeFileSync(path.join(work, 'timeline.json'), JSON.stringify({ frames, marks: t.marks }, null, 1));
			console.log(`[record] ${frames.length} frames, ${t.marks.length} marks`);
		}
	} finally {
		await browser.close();
	}
}
