import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { GridKind, IntentRejectedSchema, SetDoorIntentSchema } from '@tomeandtile/contracts';
import type { DoorState, MapTarget } from '../net';
import {
	DOOR_PLACE_UNKNOWN,
	buildSetDoorKind,
	doorActionLabel,
	doorEntries,
	doorPlace,
	doorRefusal
} from './doors';

// The demo crypt's door runs along a grid line, from (910, 840) to (1050, 840), at 70 px a cell.
const grid: Pick<MapTarget, 'cellSize' | 'gridOffset' | 'gridKind'> = {
	cellSize: 70,
	gridOffset: { x: 0, y: 0 },
	gridKind: GridKind.SQUARE
};
const door = (wallId: string, ax: number, ay: number, bx: number, by: number, open = false): DoorState => ({
	wallId,
	a: { x: ax, y: ay },
	b: { x: bx, y: by },
	open
});
const crypt = door('wall-crypt-door', 910, 840, 1050, 840);

describe('where a door is', () => {
	it('is the cell its middle is in on a square grid, numbered like the Place tool', () => {
		expect(doorPlace(crypt, grid)).toBe('column 14, row 12');
		expect(doorPlace(door('d', 35, 35, 35, 105), grid)).toBe('column 0, row 1');
		expect(doorPlace(crypt, { ...grid, gridOffset: { x: 10, y: 20 } })).toBe('column 13, row 11');
	});

	it('reads an unspecified grid kind as square', () => {
		expect(doorPlace(crypt, { ...grid, gridKind: GridKind.UNSPECIFIED })).toBe('column 14, row 12');
	});

	it('is the middle in scene units on a hex or gridless map, or before the grid size is known', () => {
		for (const gridKind of [GridKind.HEX_ROWS, GridKind.HEX_COLUMNS, GridKind.NONE]) {
			expect(doorPlace(crypt, { ...grid, gridKind })).toBe('x 980, y 840');
		}
		expect(doorPlace(crypt, { ...grid, cellSize: 0 })).toBe('x 980, y 840');
		expect(doorPlace(crypt, null)).toBe('x 980, y 840');
	});

	it('is unknown, not a guess, when an end is missing or not a number', () => {
		expect(doorPlace({ a: null, b: { x: 1, y: 2 } }, grid)).toBe(DOOR_PLACE_UNKNOWN);
		expect(doorPlace(door('d', Number.NaN, 0, 70, 0), grid)).toBe(DOOR_PLACE_UNKNOWN);
		expect(doorPlace(door('d', Number.POSITIVE_INFINITY, 0, 70, 0), null)).toBe(DOOR_PLACE_UNKNOWN);
	});
});

describe('the list of doors', () => {
	it('labels each door by its place and keeps its open state', () => {
		expect(doorEntries([crypt, door('open-one', 0, 70, 0, 140, true)], grid)).toEqual([
			{ wallId: 'open-one', where: 'column 0, row 1', label: 'Door at column 0, row 1', open: true },
			{ wallId: 'wall-crypt-door', where: 'column 14, row 12', label: 'Door at column 14, row 12', open: false }
		]);
	});

	it('goes top to bottom, then left to right, with unknown places last', () => {
		const list = doorEntries(
			[
				{ wallId: 'lost', a: null, b: null, open: false },
				door('low-right', 700, 700, 770, 700),
				door('low-left', 0, 700, 70, 700),
				door('high', 300, 0, 370, 0)
			],
			grid
		);
		expect(list.map((d) => d.wallId)).toEqual(['high', 'low-left', 'low-right', 'lost']);
		expect(list[3].label).toBe('Door at an unknown place');
	});

	it('numbers doors that share a label, so each button names one door', () => {
		const list = doorEntries([door('b', 0, 0, 0, 60), door('a', 10, 10, 10, 50), door('c', 140, 0, 140, 70)], grid);
		expect(list.map((d) => [d.wallId, d.label])).toEqual([
			['b', 'Door at column 0, row 0 (1)'],
			['a', 'Door at column 0, row 0 (2)'],
			['c', 'Door at column 2, row 0']
		]);
	});

	it('is empty when the map has no doors', () => {
		expect(doorEntries([], grid)).toEqual([]);
	});

	it('names the door and what pressing will do, for a screen reader', () => {
		const [entry] = doorEntries([crypt], grid);
		expect(doorActionLabel(entry)).toBe('Open door at column 14, row 12');
		expect(doorActionLabel({ ...entry, open: true })).toBe('Close door at column 14, row 12');
	});
});

describe('opening and closing a door', () => {
	it('sends SetDoorIntent with the scene, the wall and the state asked for', () => {
		const opening = buildSetDoorKind('scene-1', 'wall-crypt-door', true);
		expect(opening.case).toBe('setDoor');
		expect(opening.value).toEqual(
			create(SetDoorIntentSchema, { sceneId: 'scene-1', wallId: 'wall-crypt-door', open: true })
		);
		const closing = buildSetDoorKind('scene-1', 'wall-crypt-door', false);
		expect(closing.case === 'setDoor' && closing.value.open).toBe(false);
	});

	it('shows only the refusal of the intent the doors control sent last', () => {
		const refused = (clientIntentId: string, code: string) =>
			create(IntentRejectedSchema, { clientIntentId, code, message: 'server words' });
		expect(doorRefusal(refused('door-1', 'not_a_door'), 'door-1')).toBe('not_a_door');
		expect(doorRefusal(refused('chat-1', 'empty_chat'), 'door-1')).toBeNull();
		expect(doorRefusal(refused('door-1', 'not_a_door'), null)).toBeNull();
		expect(doorRefusal(null, 'door-1')).toBeNull();
		// A refusal with no intent id (a malformed frame) is not this control's.
		expect(doorRefusal(refused('', 'malformed_intent'), null)).toBeNull();
	});
});
