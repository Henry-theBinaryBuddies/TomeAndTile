// Wires the map renderer (crates/renderer, a WASM module) to the game socket. The
// renderer owns the canvas and everything drawn on it (ADR 0011); this file only passes
// bytes in and out and draws nothing. While the renderer is starting it also looks at the
// kind of each waiting frame (is it a Snapshot?), so it can drop what a Snapshot replaces;
// it never reads a frame's contents beyond that.
//
// The controller is plain TypeScript with the renderer, the frame scheduler and the
// socket passed in, so tests run it without a browser or a GPU.

import { decodeClientMessage, decodeServerMessage, encodeNotSent } from '../net/codec';

/** The part of the renderer's published WASM interface that web/ uses (crates/renderer/README.md). */
export interface MapRenderer {
	applyServerMessage(bytes: Uint8Array): void;
	setIntentHandler(handler: (bytes: Uint8Array) => void): void;
	setRejectionHandler(handler: (code: string, message: string, clientIntentId: string) => void): void;
	/** Picking mode (crates/renderer/README.md, "Picking targets"). Off by default. */
	setPicking(enabled: boolean): void;
	/** Called with a token's id when it is clicked while picking is on. */
	onPick(callback: (tokenId: string) => void): void;
	/** Rings exactly these tokens; replaces the earlier set. */
	setHighlights(tokenIds: string[]): void;
	/**
	 * Moves the selected token by whole grid cells (right and down are positive) and sends
	 * the move through the intent handler. True if a move was sent (crates/renderer/README.md,
	 * "Keyboard steps").
	 */
	nudgeSelected(dx: number, dy: number): boolean;
	/** Spell and attack effects on or off (crates/renderer/README.md). Off also stops any playing. */
	setEffectsEnabled(enabled: boolean): void;
	/** Hold new effects back while something covers the map, release them after (README). Playing ones carry on. */
	setEffectsHeld(held: boolean): void;
	resize(cssWidth: number, cssHeight: number, devicePixelRatio: number): void;
	render(): void;
	destroy(): void;
}

/** The part of the socket client the map needs. */
export interface MapSocket {
	onFrame(handler: (frame: Uint8Array) => void): () => void;
	sendFrame(frame: Uint8Array): boolean;
}

export interface FrameScheduler {
	request(callback: () => void): number;
	cancel(handle: number): void;
}

export interface MapControllerOptions {
	socket: MapSocket;
	/** Starts the renderer on the canvas. Rejects if no graphics backend works. */
	createRenderer: () => Promise<MapRenderer>;
	scheduler: FrameScheduler;
	/** The map's size in CSS pixels, read when it is resized and when the renderer starts. */
	size: () => { width: number; height: number; devicePixelRatio: number };
	/** The renderer is running and drawing. */
	onReady?: () => void;
	/** The renderer could not start, or stopped. The rest of the page keeps working. */
	onUnavailable: (message: string) => void;
	/** The server refused a token move. `code` is the server's stable code. */
	onRejection: (code: string) => void;
	/**
	 * Asked about each move a keyboard step makes, before it is sent: the code the server
	 * would refuse it with, or null to send it (#208). A step given a code is not sent, the
	 * renderer drops its preview at once, and `onRejection` is not called for it.
	 */
	refuseStep?: (tokenId: string) => string | null;
	/** One frame could not be used. The map carries on with the next one. */
	onFrameProblem?: (message: string) => void;
	/** A token was clicked on the map while picking is on. Only the id is reported. */
	onPick?: (tokenId: string) => void;
}

export interface MapController {
	/** Call when the map's size or the device pixel ratio changes. */
	resize(): void;
	/**
	 * Picking on or off. Remembered if the renderer is still starting, and ignored if it is
	 * not available (picking from the Sheet's list does not need the map).
	 */
	setPicking(enabled: boolean): void;
	/** Rings exactly these tokens. Remembered and ignored the same way. */
	setHighlights(tokenIds: string[]): void;
	/**
	 * Steps the selected token by grid cells through the renderer, which works out the
	 * destination and sends the move. Does nothing, and returns false, if the renderer is
	 * not running or no move was sent, including a move `refuseStep` held back.
	 */
	nudgeSelected(dx: number, dy: number): boolean;
	/**
	 * The viewer's reduced-motion preference. The renderer's effects are off while it is true.
	 * Remembered if the renderer is still starting; call again whenever the preference changes.
	 */
	setReducedMotion(reduced: boolean): void;
	/**
	 * Hold new map effects back (the 3D dice are over the map) or release them. Unlike
	 * reduced motion this does not stop effects already playing. Remembered across start.
	 */
	setEffectsHeld(held: boolean): void;
	/** Stop drawing, stop listening and destroy the renderer. Safe to call twice. */
	destroy(): void;
}

/**
 * Frames received while the renderer is still starting are kept, because the server does not
 * replay the first Snapshot. A Snapshot replaces the whole state, so everything before the
 * newest Snapshot is not needed and is dropped. If this many frames come after the newest
 * Snapshot, the controller stops keeping them and waits for the next Snapshot (the client
 * asks for a full one on every reconnect); it never drops a frame in the middle.
 */
const MAX_WAITING_FRAMES = 1000;

/** Shown if the map had to give up waiting frames and is waiting for a fresh Snapshot. */
export const MISSED_UPDATES_MESSAGE =
	'The map missed some updates while it was starting. It will catch up at the next full update from the server.';

export const NO_GRAPHICS_MESSAGE =
	'The map cannot start: this browser has no working graphics support (WebGPU or WebGL2). Chat, dice and the other panels still work.';

export function createMapController(options: MapControllerOptions): MapController {
	let renderer: MapRenderer | null = null;
	let destroyed = false;
	let failed = false;
	let frameHandle: number | null = null;
	// Frames that arrive while the GPU is starting. A Snapshot sent right after Hello
	// would otherwise be lost, because the server does not replay it.
	let waiting: Uint8Array[] = [];
	// Set when too many frames came after the newest Snapshot: later frames are dropped (there is
	// nothing to apply them to) until the next Snapshot arrives.
	let waitingForSnapshot = false;
	// The latest picking settings, applied when the renderer is ready and kept across a restart.
	let picking = false;
	let highlights: string[] = [];
	let reducedMotion = false;
	let effectsHeld = false;
	// True while a keyboard step is inside the renderer, so its move can be checked before it
	// goes out. Steps held back by `refuseStep`, by client_intent_id and code.
	let stepping = false;
	let heldBack: Array<{ id: string; code: string }> = [];
	// Ids of the held-back steps whose preview is being dropped: their rejection is not reported.
	const notSent = new Set<string>();

	// The code `refuseStep` gives a keyboard step's move, or null to send the frame.
	function stepRefusal(frame: Uint8Array): { id: string; code: string } | null {
		if (!stepping || !options.refuseStep) return null;
		const msg = decodeClientMessage(frame);
		if (msg?.kind.case !== 'intent' || msg.kind.value.kind.case !== 'moveToken') return null;
		const code = options.refuseStep(msg.kind.value.kind.value.tokenId);
		return code ? { id: msg.kind.value.clientIntentId, code } : null;
	}

	// Hand each held-back step to the renderer as refused, so it drops the preview and the next
	// step starts from where the token really is.
	function dropHeldBack(target: MapRenderer): boolean {
		const held = heldBack;
		heldBack = [];
		for (const { id, code } of held) {
			notSent.add(id);
			try {
				target.applyServerMessage(encodeNotSent(id, code));
			} catch {
				// The preview then expires on its own after a few seconds.
			}
			notSent.delete(id);
		}
		return held.length > 0;
	}

	function sendPicking(target: MapRenderer): void {
		try {
			target.setPicking(picking);
			target.setHighlights(highlights);
		} catch {
			options.onFrameProblem?.('The map could not update the picked targets.');
		}
	}

	function sendEffects(target: MapRenderer): void {
		try {
			target.setEffectsEnabled(!reducedMotion);
		} catch {
			options.onFrameProblem?.('The map could not update the motion setting.');
		}
	}

	function sendHold(target: MapRenderer): void {
		try {
			target.setEffectsHeld(effectsHeld);
		} catch {
			options.onFrameProblem?.('The map could not update the motion setting.');
		}
	}

	function deliver(frame: Uint8Array): void {
		if (!renderer) return;
		try {
			renderer.applyServerMessage(frame);
		} catch {
			// The renderer rejects frames it cannot read and changes nothing. Report it
			// in plain words; the renderer's own message is not shown.
			options.onFrameProblem?.('The map could not read one update from the server.');
		}
	}

	function keepWhileStarting(frame: Uint8Array): void {
		if (decodeServerMessage(frame)?.kind.case === 'snapshot') {
			// Everything earlier is replaced by this Snapshot.
			waiting = [frame];
			waitingForSnapshot = false;
			return;
		}
		if (waitingForSnapshot) return;
		waiting.push(frame);
		if (waiting.length > MAX_WAITING_FRAMES) {
			waiting = [];
			waitingForSnapshot = true;
			options.onFrameProblem?.(MISSED_UPDATES_MESSAGE);
		}
	}

	const unsubscribe = options.socket.onFrame((frame) => {
		if (destroyed || failed) return;
		if (renderer) {
			deliver(frame);
		} else {
			keepWhileStarting(frame);
		}
	});

	function stopLoop(): void {
		if (frameHandle !== null) {
			options.scheduler.cancel(frameHandle);
			frameHandle = null;
		}
	}

	function tick(): void {
		frameHandle = null;
		if (destroyed || !renderer) return;
		try {
			renderer.render();
		} catch {
			// A hard GPU error. Stop drawing instead of failing again every frame.
			failed = true;
			stopLoop();
			options.onUnavailable('The map stopped drawing because of a graphics error. Reload the page to try again.');
			return;
		}
		frameHandle = options.scheduler.request(tick);
	}

	function applySize(target: MapRenderer): void {
		const { width, height, devicePixelRatio } = options.size();
		if (width > 0 && height > 0) target.resize(width, height, devicePixelRatio);
	}

	function start(created: MapRenderer): void {
		if (destroyed) {
			created.destroy();
			return;
		}
		renderer = created;
		try {
			created.setIntentHandler((bytes) => {
				const refused = stepRefusal(bytes);
				if (refused) {
					heldBack.push(refused);
					return;
				}
				options.socket.sendFrame(bytes);
			});
			created.setRejectionHandler((code, _message, clientIntentId) => {
				if (notSent.has(clientIntentId)) return;
				options.onRejection(code);
			});
			created.onPick((tokenId) => {
				options.onPick?.(tokenId);
			});
			sendPicking(created);
			sendEffects(created);
			sendHold(created);
			applySize(created);
		} catch {
			failed = true;
			waiting = [];
			renderer = null;
			created.destroy();
			options.onUnavailable(NO_GRAPHICS_MESSAGE);
			return;
		}
		const early = waiting;
		waiting = [];
		for (const frame of early) deliver(frame);
		options.onReady?.();
		frameHandle = options.scheduler.request(tick);
	}

	options.createRenderer().then(start, () => {
		waiting = [];
		if (destroyed) return;
		failed = true;
		options.onUnavailable(NO_GRAPHICS_MESSAGE);
	});

	return {
		setPicking(enabled) {
			picking = enabled;
			if (!destroyed && renderer && !failed) sendPicking(renderer);
		},
		setHighlights(tokenIds) {
			highlights = [...tokenIds];
			if (!destroyed && renderer && !failed) sendPicking(renderer);
		},
		nudgeSelected(dx, dy) {
			if (destroyed || !renderer || failed) return false;
			const target = renderer;
			let sent: boolean;
			stepping = true;
			try {
				sent = target.nudgeSelected(dx, dy);
			} catch {
				// The renderer was busy for this one key press; the next press tries again.
				sent = false;
			} finally {
				stepping = false;
			}
			const refused = dropHeldBack(target);
			return sent && !refused;
		},
		setReducedMotion(reduced) {
			reducedMotion = reduced;
			if (!destroyed && renderer && !failed) sendEffects(renderer);
		},
		setEffectsHeld(held) {
			effectsHeld = held;
			if (!destroyed && renderer && !failed) sendHold(renderer);
		},
		resize() {
			if (!destroyed && renderer && !failed) applySize(renderer);
		},
		destroy() {
			if (destroyed) return;
			destroyed = true;
			unsubscribe();
			stopLoop();
			waiting = [];
			if (renderer) {
				const r = renderer;
				renderer = null;
				try {
					r.destroy();
				} catch {
					// Nothing useful to do while leaving the page.
				}
			}
		}
	};
}
