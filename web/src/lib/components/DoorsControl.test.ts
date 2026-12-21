import { create } from '@bufbuild/protobuf';
import { writable } from 'svelte/store';
import { render } from 'svelte/server';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { GridKind, IntentRejectedSchema, Role, type IntentRejected } from '@tomeandtile/contracts';
import { emptyState, type PanelState } from '../net/state';

// The doors control rendered to HTML with a stand-in game client. The tests run without a DOM,
// so a press is not simulated here; the refusal shown is the one for the intent id this control
// sent last (`doorRefusal`, tested in gmtools/doors.test.ts).
const state = writable<PanelState>(emptyState());
const lastRejection = writable<IntentRejected | null>(null);

vi.mock('../net', () => ({
	getGameClient: () => ({
		state,
		lastRejection,
		clearRejection: () => lastRejection.set(null),
		send: () => 'door-intent-1'
	})
}));

const { default: DoorsControl } = await import('./DoorsControl.svelte');

const fsName = 'node:fs';
const urlName = 'node:url';
const { readFileSync } = await import(/* @vite-ignore */ fsName);
const { fileURLToPath } = await import(/* @vite-ignore */ urlName);
const read = (rel: string): string => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), 'utf8');

function joined(role: Role, over: Partial<PanelState> = {}): PanelState {
	return {
		...emptyState(),
		joined: true,
		role,
		activeSceneId: 'scene-1',
		mapTarget: {
			campaignId: 'camp',
			sceneId: 'scene-1',
			levelId: 'level-ground',
			backgroundAssetId: '',
			cellSize: 70,
			gridOffset: { x: 0, y: 0 },
			gridKind: GridKind.SQUARE
		},
		doors: [
			{ wallId: 'wall-crypt-door', a: { x: 910, y: 840 }, b: { x: 1050, y: 840 }, open: false },
			{ wallId: 'wall-side-door', a: { x: 0, y: 70 }, b: { x: 0, y: 140 }, open: true }
		],
		...over
	};
}

const html = () => render(DoorsControl).body;

describe('the doors control', () => {
	beforeEach(() => {
		state.set(emptyState());
		lastRejection.set(null);
	});

	it('lists the active map doors by cell for the GM, each with a button that says what it does', () => {
		state.set(joined(Role.GM));
		const out = html();
		expect(out).toContain('Doors on this map');
		expect(out).toContain('Door at column 14, row 12');
		expect(out).toContain('aria-label="Open door at column 14, row 12"');
		expect(out).toContain('Door at column 0, row 1');
		expect(out).toContain('aria-label="Close door at column 0, row 1"');
		expect(out).toMatch(/<button[^>]*type="button"/);
	});

	it('shows nothing to a player or a spectator, as the server would refuse them', () => {
		for (const role of [Role.PLAYER, Role.SPECTATOR, Role.UNSPECIFIED]) {
			state.set(joined(role));
			expect(html(), String(role)).not.toContain('Door at');
			expect(html(), String(role)).not.toContain('Doors on this map');
		}
	});

	it('says so when the map has no doors or there is no active map', () => {
		state.set(joined(Role.GM, { doors: [] }));
		expect(html()).toContain('There are no doors on this map.');
		state.set(joined(Role.GM, { activeSceneId: '' }));
		expect(html()).toContain('There is no active map');
	});

	it('shows no refusal before it has sent anything, not even one meant for another control', () => {
		state.set(joined(Role.GM));
		lastRejection.set(create(IntentRejectedSchema, { clientIntentId: 'chat-1', code: 'not_a_door' }));
		expect(html()).not.toContain('role="alert"');
	});

	it('sits in the GM tools block of the tools panel, behind canUseGmTools', () => {
		const panel = read('./Panel.svelte');
		const block = panel.slice(panel.indexOf('{#if gmTools}'));
		expect(block.slice(0, block.indexOf('{/if}'))).toContain('<DoorsControl />');
		expect(panel.match(/<DoorsControl \/>/g)).toHaveLength(1);
	});

	it('shows its own refusal with the sentId pattern, as plain text, and sends SetDoorIntent', () => {
		const source = read('./DoorsControl.svelte');
		expect(source).toContain('sentId = client.send(buildSetDoorKind(');
		expect(source).toContain('doorRefusal($lastRejection, sentId)');
		expect(source).toContain('rejectionText(refusal)');
		expect(source).not.toContain('{@html');
	});
});
