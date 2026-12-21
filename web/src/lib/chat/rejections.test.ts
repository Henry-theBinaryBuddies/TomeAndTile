import { describe, expect, it } from 'vitest';
import { rejectionText } from './rejections';
import { displayName } from './names';
import { create } from '@bufbuild/protobuf';
import { MemberSchema } from '@tomeandtile/contracts';

describe('rejectionText', () => {
	it('has plain-language text for every chat and dice code the servers send', () => {
		const codes = [
			'empty_chat',
			'chat_too_long',
			'not_permitted',
			'bad_notation',
			'dice_empty',
			'dice_syntax',
			'dice_bad_sides',
			'dice_bad_count',
			'dice_too_many_dice',
			'dice_too_many_terms',
			'dice_bad_keep',
			'dice_number_too_large',
			'dice_too_long',
			'bad_condition_id',
			'conflicting_conditions',
			'too_many_conditions',
			'unknown_token',
			'unknown_scene',
			'no_combatants',
			'encounter_running',
			'unknown_encounter',
			'unknown_combatant',
			'rng_unavailable',
			'unknown_creature',
			'bad_coordinate',
			'name_too_long',
			'unknown_user',
			'invalid_controller',
			'too_many_tokens',
			'in_encounter',
			'unknown_event',
			'not_first_event',
			'not_undoable',
			'already_undone',
			'undo_blocked',
			'no_hit_points',
			'bad_hit_points',
			'not_your_turn',
			'bad_slot_level',
			'over_target_limit',
			'ping_throttled',
			'label_too_long',
			'empty_path',
			'path_too_long',
			'too_many_targets',
			'duplicate_target',
			'rate_limited'
		];
		for (const code of codes) {
			const text = rejectionText(code);
			expect(text, code).not.toMatch(/could not do that/);
			expect(text, code).not.toContain('_');
		}
	});

	it('names an unknown code instead of hiding it', () => {
		expect(rejectionText('something_new')).toBe('The server could not do that (something_new).');
		expect(rejectionText('')).toContain('no reason given');
	});
});

describe('displayName', () => {
	const members = [
		create(MemberSchema, { userId: 'u1', displayName: 'Gale' }),
		create(MemberSchema, { userId: 'u2', displayName: '  ' })
	];
	it('finds the name by user id', () => {
		expect(displayName(members, 'u1')).toBe('Gale');
	});
	it('says Unknown, never a guess, when the name is missing', () => {
		expect(displayName(members, 'u2')).toBe('Unknown');
		expect(displayName(members, 'nobody')).toBe('Unknown');
		expect(displayName(members, '')).toBe('Unknown');
	});
});

describe('not_your_turn', () => {
	it('says Not your turn in plain words', () => {
		const text = rejectionText('not_your_turn');
		expect(text).toMatch(/^Not your turn/);
		expect(text).not.toContain('not_your_turn');
	});
});

describe('map image rejection codes', () => {
	it('has plain text for the codes set_level_background can be refused with', () => {
		for (const code of ['not_permitted', 'unknown_scene', 'unknown_level', 'unknown_asset']) {
			const text = rejectionText(code);
			expect(text).not.toContain(code);
			expect(text).not.toContain('could not do that');
		}
	});
});

describe('wall and door rejection codes (ADR 0021)', () => {
	it('has plain text for every code a move, SetWallsIntent or SetDoorIntent can be refused with', () => {
		for (const code of ['blocked_by_wall', 'too_many_walls', 'unknown_wall', 'bad_wall', 'not_a_door']) {
			const text = rejectionText(code);
			expect(text, code).not.toContain(code);
			expect(text, code).not.toContain('_');
			expect(text, code).not.toContain('could not do that');
		}
	});

	it('tells a player who walked into a wall what to do instead', () => {
		expect(rejectionText('blocked_by_wall')).toBe(
			'A wall or closed door is in the way. Go around it or ask the GM.'
		);
	});
});

describe('ability rejection codes', () => {
	it('has plain text for the codes UseAbilityIntent can be refused with', () => {
		for (const code of ['unknown_token', 'no_creature', 'unknown_ability', 'no_targets', 'unknown_target', 'rng_unavailable']) {
			const text = rejectionText(code);
			expect(text).not.toContain(code);
			expect(text).not.toContain('could not do that');
		}
	});
});
