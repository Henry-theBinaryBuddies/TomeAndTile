// Driving the two views of the table with real mouse and keyboard input. The map is a canvas drawn
// by the WASM renderer, so a spot on the map is found from the scene's own coordinates (the seed's
// token positions, 70 px cells) and the renderer's camera: it frames the whole map once, with a
// 24 px margin, when it first has a size (crates/renderer/src/camera.rs, `fit`), and after that
// only the pans this script makes move it.
import { FRAME, LABEL_H, SCALE } from './harness.mjs';

export const CELL = 70;
const MAP = { width: 1680, height: 1260 }; // the demo map, from the seed's level background
const FIT_MARGIN = 24;

/** The centre of grid cell (cx, cy) in scene units. */
export const cell = (cx, cy) => ({ x: cx * CELL + CELL / 2, y: cy * CELL + CELL / 2 });

export function sleep(ms) {
	return new Promise((r) => setTimeout(r, ms));
}

/** The real mouse, plus the drawn pointer that shows it in the recording. */
export class Pointer {
	constructor(page) {
		this.page = page;
		this.pos = { x: 1440, y: 600 };
	}
	async show(down) {
		const { x, y } = this.pos;
		await this.page.evaluate(([px, py, d]) => window.__cursor?.(px, py, d ?? undefined), [x, y, down ?? null]);
	}
	async move(x, y) {
		this.pos = { x, y };
		await this.page.mouse.move(x, y);
		await this.show();
	}
	async down() {
		await this.show(true);
		await this.page.mouse.down();
	}
	async up() {
		await this.page.mouse.up();
		await this.show(false);
	}
	/** Move along a straight line in `ms`, eased, like a hand would. */
	async glide(to, ms = 600) {
		const from = this.pos;
		const steps = Math.max(6, Math.round(ms / 30));
		for (let i = 1; i <= steps; i++) {
			const k = i / steps;
			const e = k < 0.5 ? 2 * k * k : 1 - Math.pow(-2 * k + 2, 2) / 2;
			await this.move(from.x + (to.x - from.x) * e, from.y + (to.y - from.y) * e);
			await sleep(ms / steps);
		}
	}
	async click(to, glideMs = 450) {
		await this.glide(to, glideMs);
		await this.down();
		await sleep(90);
		await this.up();
	}
}

export class View {
	constructor(page, pointer, id, left) {
		this.page = page;
		this.pointer = pointer;
		this.id = id; // the iframe's element id
		this.left = left; // where the view starts on the recording page
		this.top = LABEL_H;
		this.scale = SCALE;
		this.ui = page.frameLocator(`#${id}`);
		this.cam = null;
	}

	/** The renderer's first fit, for a map slot of the given CSS size. */
	fitCamera(width, height) {
		const z = Math.min((width - 2 * FIT_MARGIN) / MAP.width, (height - 2 * FIT_MARGIN) / MAP.height);
		this.cam = { z, ox: MAP.width / 2 - width / 2 / z, oy: MAP.height / 2 - height / 2 / z };
	}

	/** Recording-page position of a point given in the view's own CSS pixels. */
	pagePoint(fx, fy) {
		return { x: this.left + this.scale * fx, y: this.top + this.scale * fy };
	}

	/** Recording-page position of a scene point. */
	at({ x, y }) {
		const { z, ox, oy } = this.cam;
		return this.pagePoint((x - ox) * z, (y - oy) * z);
	}

	/** Wait until the map has started and loaded its picture, then work out the camera. */
	async waitForMap() {
		const slot = this.ui.locator('[data-map-canvas-slot]');
		await slot.waitFor();
		const hint = this.ui.locator('.map-hint');
		const deadline = Date.now() + 90_000;
		while ((await hint.count()) > 0) {
			if ((await this.ui.locator('.map-unavailable').count()) > 0) {
				throw new Error(`the map did not start: ${await hint.first().innerText()} Try --software-gl.`);
			}
			if (Date.now() > deadline) throw new Error('the map did not load in 90 s');
			await sleep(250);
		}
		const box = await slot.evaluate((el) => {
			const r = el.getBoundingClientRect();
			return { width: r.width, height: r.height };
		});
		this.fitCamera(box.width, box.height);
	}

	/** Press on one page point, move to another and let go. */
	async dragPage(from, to, ms = 800) {
		await this.pointer.glide(from, 350);
		await this.pointer.down();
		await sleep(80);
		await this.pointer.glide(to, ms);
		await sleep(80);
		await this.pointer.up();
	}

	/** Drag the token centred on scene point `from` to scene point `to`. */
	async dragToken(from, to, ms = 900) {
		await this.dragPage(this.at(from), this.at(to), ms);
	}

	/** The refusal notice the map shows over itself (not the "click a target" hint), or ''. */
	async refusalText() {
		const notice = this.ui.locator('.map-refusal:not(.map-picking)');
		if ((await notice.count()) === 0) return '';
		return (await notice.first().innerText()).trim();
	}

	/** Wait until no refusal notice shows on the map (each one stays up for six seconds). */
	async waitForNoRefusal(timeout = 8000) {
		await this.ui.locator('.map-refusal:not(.map-picking)').first().waitFor({ state: 'detached', timeout });
	}

	/**
	 * Drag a token and fail the run if the move is refused. A refusal shows as a notice on the map
	 * for six seconds, so first wait for any earlier notice to go; then any notice that shows in the
	 * next 1.5 s is this move's, and fails the run.
	 */
	async moveToken(from, to, ms = 900) {
		await this.waitForNoRefusal();
		await this.dragToken(from, to, ms);
		const deadline = Date.now() + 1500;
		while (Date.now() < deadline) {
			const now = await this.refusalText();
			if (now) throw new Error(`the ${this.id} view's move was refused: ${now}`);
			await sleep(100);
		}
	}

	/**
	 * Wait for a new entry matching `selector` (e.g. a result card in the chat log) beyond the
	 * `before` ones counted earlier, and return it. Throws after `timeout` ms.
	 */
	async newEntry(selector, before, timeout = 15_000) {
		const all = this.ui.locator(selector);
		const deadline = Date.now() + timeout;
		let count;
		while ((count = await all.count()) <= before) {
			if (Date.now() > deadline) throw new Error(`no new ${selector} in the ${this.id} view after ${timeout / 1000} s`);
			await sleep(100);
		}
		return all.nth(count - 1); // a fixed index: later entries do not change which one this is
	}

	/**
	 * Turn the mouse wheel over `area` (a locator) until `done()` is true, a notch at a time, as a
	 * person scrolling would. Throws if it never gets there.
	 */
	async wheelUntil(area, deltaY, done, notches = 40) {
		if (await done()) return;
		const box = await area.boundingBox();
		if (!box) throw new Error('nothing to scroll');
		await this.pointer.glide({ x: box.x + box.width / 2, y: box.y + box.height / 2 }, 400);
		for (let i = 0; i < notches; i++) {
			if (await done()) return;
			await this.page.mouse.wheel(0, deltaY);
			await sleep(60);
		}
		if (!(await done())) throw new Error('scrolling did not reach the wanted place');
	}

	/** Wait until the Sheet is picking targets for an ability (the targeting box is open). */
	async waitForTargeting() {
		await this.ui.locator('.targeting').waitFor({ state: 'visible', timeout: 5000 });
	}

	/** Wait until the chosen-targets list holds exactly the one pick named `name`. */
	async waitForOnlyPick(name) {
		const picks = this.ui.locator('.targeting ol.picks li');
		await picks.filter({ hasText: name }).first().waitFor({ timeout: 5000 });
		const deadline = Date.now() + 5000;
		while ((await picks.count()) !== 1) {
			if (Date.now() > deadline) throw new Error(`expected one pick (${name}), found ${await picks.count()}`);
			await sleep(100);
		}
	}

	/**
	 * Pan the map by dragging empty ground from `from` (view CSS pixels; by default low in the
	 * middle of the view, below the map art and clear of the panels).
	 */
	async pan(dx, dy, from = { x: FRAME.width / 2, y: FRAME.height - 20 - Math.max(0, dy) }) {
		const start = this.pagePoint(from.x, from.y);
		await this.dragPage(start, { x: start.x + this.scale * dx, y: start.y + this.scale * dy }, 400);
		this.cam.ox -= dx / this.cam.z;
		this.cam.oy -= dy / this.cam.z;
	}

	/** Hold the primary button still on a scene point: a ping after half a second. */
	async hold(point, ms = 800) {
		await this.pointer.glide(this.at(point), 400);
		await this.pointer.down();
		await sleep(ms);
		await this.pointer.up();
	}

	/** Click a scene point on the map (picking a target). */
	async clickMap(point) {
		await this.pointer.click(this.at(point));
	}

	/** Point at a control, then click it with the real mouse. */
	async press(locator, glideMs = 450) {
		await locator.waitFor({ state: 'visible' });
		await locator.scrollIntoViewIfNeeded();
		const box = await locator.boundingBox();
		if (!box) throw new Error('control has no box');
		await this.pointer.click({ x: box.x + box.width / 2, y: box.y + box.height / 2 }, glideMs);
	}

	/** Click a text field and type into it with the keyboard. */
	async type(locator, text) {
		await this.press(locator);
		await locator.fill('');
		await this.page.keyboard.type(text, { delay: 45 });
	}

	/** The name in the Initiative bar marked as the current turn, or null. */
	async currentTurn() {
		const row = this.ui.locator('ol.order li[aria-current="true"] .name');
		if ((await row.count()) === 0) return null;
		return (await row.first().innerText()).trim();
	}
}
