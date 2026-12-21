// The state the panels read, and the pure function that builds it from the
// server's messages. Nothing here opens a socket or changes game state: it only
// records what the server said. Full tokens, creatures and ability resolutions are
// kept by id, because the initiative bar, the chat log and the character sheet read
// them. Scenes are not kept here, apart from the map target for the map image
// control and the active scene's doors for the doors control (ADR 0021); the map
// renderer takes scenes, walls and token positions from the raw frames.
import { GridKind, Role, WallKind } from '@tomeandtile/contracts';
import type {
	Creature,
	Encounter,
	Event,
	Member,
	Resolution,
	RollResult,
	Scene,
	ServerMessage,
	Snapshot,
	Token,
	Warning
} from '@tomeandtile/contracts';

/** Most log entries kept in memory. Older ones are dropped. */
export const MAX_LOG_ENTRIES = 1000;

export type LogEntry =
	| { kind: 'chat'; seq: bigint; atMs: number; userId: string; text: string; undone: boolean }
	| { kind: 'roll'; seq: bigint; atMs: number; roll: RollResult; undone: boolean }
	| ResultEntry;

/**
 * One ability use, shown once in the log. The resolution itself is in `PanelState.resolutions`
 * under `resolutionId`, so it always shows the latest state the server sent.
 */
export interface ResultEntry {
	kind: 'result';
	/** Sequence number of the first event for this resolution; the entry's place in the log. */
	seq: bigint;
	/** Sequence numbers of every event that updated it, so an undo of any of them marks it. */
	seqs: bigint[];
	atMs: number;
	resolutionId: string;
	/** The intent that caused it. Empty if the server did not say. */
	clientIntentId: string;
	/** Warnings from the events and the resolution, each once. They never block anything. */
	warnings: Warning[];
	undone: boolean;
}

/** The level of the active scene that a map image is set on. */
export interface MapTarget {
	campaignId: string;
	sceneId: string;
	levelId: string;
	/** The asset id of that level's background now, or '' if it has none. */
	backgroundAssetId: string;
	/** Size of one grid cell in scene units, or 0 if the server did not say. */
	cellSize: number;
	/** Where the grid starts, in scene units. */
	gridOffset: { x: number; y: number };
	/** Square, hex or none. Unspecified is read as square. */
	gridKind: GridKind;
}

/**
 * One door of the active scene (a wall of kind DOOR, ADR 0021), as the server last sent it. An
 * end the server left out is null: unknown, never a guess.
 */
export interface DoorState {
	wallId: string;
	a: { x: number; y: number } | null;
	b: { x: number; y: number } | null;
	/** True when the door is open. The server's default, false, is closed. */
	open: boolean;
}

/** The doors of a scene, in the order the server sent them. Other walls are left out. */
export function doorsOf(scene: Scene | undefined): DoorState[] {
	if (!scene) return [];
	return scene.walls
		.filter((w) => w.kind === WallKind.DOOR)
		.map((w) => ({
			wallId: w.wallId,
			a: w.a ? { x: w.a.x, y: w.a.y } : null,
			b: w.b ? { x: w.b.x, y: w.b.y } : null,
			open: w.open
		}));
}

/** The first level of a scene. Single-level maps, the only kind in M1, have exactly one. */
export function mapTargetOf(scene: Scene | undefined): MapTarget | null {
	const level = scene?.levels[0];
	if (!scene || !level) return null;
	return {
		campaignId: scene.campaignId,
		sceneId: scene.sceneId,
		levelId: level.levelId,
		backgroundAssetId: level.background?.assetId ?? '',
		cellSize: scene.grid?.cellSize ?? 0,
		gridOffset: { x: scene.grid?.offset?.x ?? 0, y: scene.grid?.offset?.y ?? 0 },
		gridKind: scene.grid?.kind ?? GridKind.UNSPECIFIED
	};
}

export interface PanelState {
	/** True once a Snapshot has arrived on the current connection. */
	joined: boolean;
	/** Sequence number of the last Snapshot or Event applied. */
	seq: bigint;
	/**
	 * The `server_instance` the last Snapshot named: which run of the server `seq` belongs to. It
	 * goes back to the server in Hello, so a reconnect can resume instead of starting over.
	 */
	serverInstance: string;
	userId: string;
	role: Role;
	members: Member[];
	activeSceneId: string;
	/** Where a map image goes, or null if the active scene is not known or has no level. */
	mapTarget: MapTarget | null;
	/** The active scene's doors, on every level. Empty when it has none or is not known. */
	doors: DoorState[];
	/** Chat lines and dice rolls in the order the server sent them. */
	log: LogEntry[];
	encounters: Encounter[];
	/** Every token the server sent, whole, by token id. An empty name means unknown. */
	tokens: Record<string, Token>;
	/** Every creature sheet the server sent to this viewer, by creature id. */
	creatures: Record<string, Creature>;
	/** The latest state of each ability resolution, by resolution id. */
	resolutions: Record<string, Resolution>;
	/**
	 * Warnings the server put on the last token update, with the intent that caused it (for
	 * example `condition_immune` on a SetConditionsIntent). Null if there were none. They never
	 * block anything.
	 */
	tokenWarnings: { clientIntentId: string; warnings: Warning[] } | null;
	/**
	 * Ids of the intents the server has answered with a TokenUpserted, newest last (the last 50).
	 * An editor that sent an intent waits for its own id here before it says "Saved". An update
	 * that nobody asked for (another user, a timer) has no id and is not listed.
	 */
	tokenUpdateIds: string[];
}

/** How many answered intent ids `tokenUpdateIds` keeps. */
export const MAX_TOKEN_UPDATE_IDS = 50;

export function emptyState(): PanelState {
	return {
		joined: false,
		seq: 0n,
		serverInstance: '',
		userId: '',
		role: Role.UNSPECIFIED,
		members: [],
		activeSceneId: '',
		mapTarget: null,
		doors: [],
		log: [],
		encounters: [],
		tokens: {},
		creatures: {},
		resolutions: {},
		tokenWarnings: null,
		tokenUpdateIds: []
	};
}

/** The event kinds that make the chat log. A Snapshot's history holds only these. */
const HISTORY_KINDS = new Set(['chatPosted', 'diceRolled', 'resolutionUpdated', 'eventUndone']);

/**
 * A Snapshot replaces everything. Its `history` is the newest chat, dice, result and undo events
 * this viewer may see, oldest first, and they become the chat log. Their sequence numbers may be at
 * or below the Snapshot's, so they are folded in on their own and `seq` is then set to the
 * Snapshot's. Anything in `history` that is not a chat-log event is ignored: it could be older than
 * the Snapshot's own tokens and encounters.
 */
export function applySnapshot(snapshot: Snapshot): PanelState {
	const active = snapshot.scenes.find((x) => x.sceneId === snapshot.activeSceneId);
	const start: PanelState = {
		joined: true,
		seq: 0n,
		serverInstance: snapshot.serverInstance,
		userId: snapshot.userId,
		role: snapshot.role,
		members: [...snapshot.members],
		activeSceneId: snapshot.activeSceneId,
		mapTarget: mapTargetOf(active),
		doors: doorsOf(active),
		log: [],
		encounters: [...snapshot.encounters],
		tokens: Object.fromEntries(snapshot.tokens.map((t) => [t.tokenId, t])),
		creatures: Object.fromEntries(snapshot.creatures.map((c) => [c.creatureId, c])),
		resolutions: {},
		tokenWarnings: null,
		tokenUpdateIds: []
	};
	let state = start;
	for (const event of snapshot.history) {
		if (!HISTORY_KINDS.has(event.kind.case ?? '')) continue;
		state = applyEvent(state, event);
	}
	return { ...state, seq: snapshot.seq };
}

/**
 * What to send in Hello. A client that has a Snapshot sends the last event it applied and the
 * server instance, so the server can send only what was missed. A client with none, or from a
 * server that named no instance, asks for a fresh join.
 */
export function resumePoint(state: PanelState): { lastSeq: bigint; serverInstance: string } {
	if (!state.joined || state.serverInstance === '' || state.seq <= 0n) {
		return { lastSeq: 0n, serverInstance: '' };
	}
	return { lastSeq: state.seq, serverInstance: state.serverInstance };
}

/** Append to the log, dropping the oldest entries (and their resolutions) past the limit. */
function appendLog(
	state: PanelState,
	entry: LogEntry
): Pick<PanelState, 'log' | 'resolutions'> {
	const next = [...state.log, entry];
	if (next.length <= MAX_LOG_ENTRIES) return { log: next, resolutions: state.resolutions };
	const dropped = next.slice(0, next.length - MAX_LOG_ENTRIES);
	let resolutions = state.resolutions;
	for (const old of dropped) {
		if (old.kind === 'result' && old.resolutionId in resolutions) {
			const { [old.resolutionId]: _gone, ...rest } = resolutions;
			resolutions = rest;
		}
	}
	return { log: next.slice(dropped.length), resolutions };
}

/** Does this entry stand for the event with this sequence number? */
function entryHasSeq(entry: LogEntry, seq: bigint): boolean {
	return entry.kind === 'result' ? entry.seqs.includes(seq) : entry.seq === seq;
}

function sameWarning(a: Warning, b: Warning): boolean {
	return a.code === b.code && a.message === b.message;
}

function mergeWarnings(existing: Warning[], incoming: readonly Warning[]): Warning[] {
	const merged = [...existing];
	for (const w of incoming) if (!merged.some((m) => sameWarning(m, w))) merged.push(w);
	return merged;
}

/**
 * Apply one Event. Events before the first Snapshot, and events at or below the
 * last applied sequence number, are ignored, so a repeated event changes nothing.
 */
export function applyEvent(state: PanelState, event: Event): PanelState {
	if (!state.joined || event.seq <= state.seq) return state;
	const base = { ...state, seq: event.seq };
	const atMs = Number(event.atMs);
	const kind = event.kind;
	switch (kind.case) {
		case 'chatPosted':
			return {
				...base,
				...appendLog(state, {
					kind: 'chat',
					seq: event.seq,
					atMs,
					userId: kind.value.userId,
					text: kind.value.text,
					undone: false
				})
			};
		case 'diceRolled': {
			const roll = kind.value.roll;
			if (!roll) return base;
			return {
				...base,
				...appendLog(state, { kind: 'roll', seq: event.seq, atMs, roll, undone: false })
			};
		}
		case 'encounterUpdated': {
			const updated = kind.value.encounter;
			if (!updated) return base;
			const known = state.encounters.some((e) => e.encounterId === updated.encounterId);
			return {
				...base,
				encounters: known
					? state.encounters.map((e) => (e.encounterId === updated.encounterId ? updated : e))
					: [...state.encounters, updated]
			};
		}
		case 'encounterEnded':
			return {
				...base,
				encounters: state.encounters.filter((e) => e.encounterId !== kind.value.encounterId)
			};
		case 'tokenUpserted': {
			const token = kind.value.token;
			if (!token) return base;
			return {
				...base,
				tokens: { ...state.tokens, [token.tokenId]: token },
				tokenWarnings:
					event.warnings.length > 0
						? { clientIntentId: event.clientIntentId, warnings: [...event.warnings] }
						: state.tokenWarnings,
				tokenUpdateIds:
					event.clientIntentId !== ''
						? [...state.tokenUpdateIds, event.clientIntentId].slice(-MAX_TOKEN_UPDATE_IDS)
						: state.tokenUpdateIds
			};
		}
		case 'tokenMoved': {
			const { tokenId, path, levelId } = kind.value;
			const token = state.tokens[tokenId];
			if (!token) return base;
			const last = path[path.length - 1];
			const moved = {
				...token,
				position: last ?? token.position,
				levelId: levelId !== '' ? levelId : token.levelId
			};
			return { ...base, tokens: { ...state.tokens, [tokenId]: moved } };
		}
		case 'tokenRemoved': {
			const { [kind.value.tokenId]: _removed, ...rest } = state.tokens;
			return { ...base, tokens: rest };
		}
		case 'creatureUpserted': {
			const creature = kind.value.creature;
			if (!creature) return base;
			return { ...base, creatures: { ...state.creatures, [creature.creatureId]: creature } };
		}
		case 'resolutionUpdated': {
			const resolution = kind.value.resolution;
			if (!resolution) return base;
			const id = resolution.resolutionId;
			const warnings = [...event.warnings, ...resolution.warnings];
			const resolutions = { ...state.resolutions, [id]: resolution };
			const at = state.log.findIndex((e) => e.kind === 'result' && e.resolutionId === id);
			if (at === -1) {
				return {
					...base,
					...appendLog(
						{ ...state, resolutions },
						{
							kind: 'result',
							seq: event.seq,
							seqs: [event.seq],
							atMs,
							resolutionId: id,
							clientIntentId: event.clientIntentId,
							warnings: mergeWarnings([], warnings),
							undone: false
						}
					)
				};
			}
			// The same resolution again: the entry stays where it is, the newest state wins.
			const entry = state.log[at] as ResultEntry;
			const updated: ResultEntry = {
				...entry,
				seqs: [...entry.seqs, event.seq],
				clientIntentId: entry.clientIntentId || event.clientIntentId,
				warnings: mergeWarnings(entry.warnings, warnings)
			};
			return {
				...base,
				resolutions,
				log: state.log.map((e, i) => (i === at ? updated : e))
			};
		}
		case 'sceneUpserted': {
			const scene = kind.value.scene;
			if (!scene || scene.sceneId !== state.activeSceneId) return base;
			return { ...base, mapTarget: mapTargetOf(scene), doors: doorsOf(scene) };
		}
		case 'eventUndone':
			return {
				...base,
				log: state.log.map((entry) =>
					entryHasSeq(entry, kind.value.undoneSeq) ? { ...entry, undone: true } : entry
				)
			};
		default:
			// Scene events are not panel state.
			return base;
	}
}

/** Fold one message from the server into the state. */
export function foldMessage(state: PanelState, message: ServerMessage): PanelState {
	const kind = message.kind;
	switch (kind.case) {
		case 'snapshot':
			return applySnapshot(kind.value);
		case 'event':
			return applyEvent(state, kind.value);
		default:
			return state;
	}
}
