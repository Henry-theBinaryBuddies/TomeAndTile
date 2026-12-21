// Opening and closing doors (ADR 0021). Only the GM may, in Part A; the server refuses anyone
// else (not_permitted). The server answers with SceneUpserted, and a door shows open or closed
// only then: nothing here changes a door by itself.
import { create } from '@bufbuild/protobuf';
import { GridKind, SetDoorIntentSchema, type IntentRejected } from '@tomeandtile/contracts';
import type { DoorState, IntentKind, MapTarget } from '../net';

export interface DoorEntry {
	wallId: string;
	/** Where the door is, for people: "column 14, row 12", or scene units off a square grid. */
	where: string;
	/** "Door at column 14, row 12", with "(2)" and so on when two doors share a place. */
	label: string;
	open: boolean;
}

export const NO_DOORS = 'There are no doors on this map.';
export const DOOR_PLACE_UNKNOWN = 'an unknown place';

type Point = { x: number; y: number };

/** The middle of a door, or null when an end is unknown or not a finite number. */
function middle(door: Pick<DoorState, 'a' | 'b'>): Point | null {
	const { a, b } = door;
	if (!a || !b) return null;
	const m = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
	return Number.isFinite(m.x) && Number.isFinite(m.y) ? m : null;
}

/**
 * Where a door is. On a square grid it is the cell its middle is in, numbered from 0 like the
 * Place tool's column and row (a door on a grid line is in the cell below or right of it). On a
 * hex or gridless map, or before the grid size is known, it is the middle in scene units.
 */
export function doorPlace(
	door: Pick<DoorState, 'a' | 'b'>,
	map: Pick<MapTarget, 'cellSize' | 'gridOffset' | 'gridKind'> | null
): string {
	const m = middle(door);
	if (!m) return DOOR_PLACE_UNKNOWN;
	const square =
		map !== null &&
		map.cellSize > 0 &&
		map.gridKind !== GridKind.HEX_ROWS &&
		map.gridKind !== GridKind.HEX_COLUMNS &&
		map.gridKind !== GridKind.NONE;
	if (square) {
		const column = Math.floor((m.x - map.gridOffset.x) / map.cellSize);
		const row = Math.floor((m.y - map.gridOffset.y) / map.cellSize);
		return `column ${column}, row ${row}`;
	}
	return `x ${Math.round(m.x)}, y ${Math.round(m.y)}`;
}

/**
 * The active map's doors, top to bottom and then left to right, each with a label. Doors whose
 * place is unknown come last. Two doors with the same label are told apart by a number.
 */
export function doorEntries(
	doors: readonly DoorState[],
	map: Pick<MapTarget, 'cellSize' | 'gridOffset' | 'gridKind'> | null
): DoorEntry[] {
	const sorted = doors
		.map((door) => ({ door, m: middle(door) }))
		.sort((p, q) => {
			if (p.m && q.m) {
				if (p.m.y !== q.m.y) return p.m.y - q.m.y;
				if (p.m.x !== q.m.x) return p.m.x - q.m.x;
			} else if (p.m || q.m) {
				return p.m ? -1 : 1;
			}
			return p.door.wallId.localeCompare(q.door.wallId);
		});
	const seen = new Map<string, number>();
	const totals = new Map<string, number>();
	const places = sorted.map(({ door }) => doorPlace(door, map));
	for (const where of places) totals.set(where, (totals.get(where) ?? 0) + 1);
	return sorted.map(({ door }, i) => {
		const where = places[i];
		const n = (seen.get(where) ?? 0) + 1;
		seen.set(where, n);
		const label = `Door at ${where}` + ((totals.get(where) ?? 0) > 1 ? ` (${n})` : '');
		return { wallId: door.wallId, where, label, open: door.open };
	});
}

/** What the button says it will do, for a screen reader: names the door, not just "Open". */
export function doorActionLabel(entry: Pick<DoorEntry, 'label' | 'open'>): string {
	return `${entry.open ? 'Close' : 'Open'} ${entry.label.charAt(0).toLowerCase()}${entry.label.slice(1)}`;
}

export function buildSetDoorKind(sceneId: string, wallId: string, open: boolean): IntentKind {
	return { case: 'setDoor', value: create(SetDoorIntentSchema, { sceneId, wallId, open }) };
}

/**
 * The refusal to show beside the doors: only one of the intent this control sent last. Another
 * control's refusal, or an old one, is not shown here.
 */
export function doorRefusal(
	rejection: Pick<IntentRejected, 'clientIntentId' | 'code'> | null,
	sentId: string | null
): string | null {
	return rejection && sentId !== null && rejection.clientIntentId === sentId ? rejection.code : null;
}
