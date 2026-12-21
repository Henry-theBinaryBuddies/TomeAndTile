// Plain-language text for the server's `IntentRejected` codes. The text is
// chosen by the stable code; the server's own message is never shown.

const TEXT: Record<string, string> = {
	empty_chat: 'Type a message first.',
	chat_too_long: 'That message is too long. Shorten it and try again.',
	not_permitted: 'You are not allowed to do that.',
	not_implemented: 'The server does not support that yet.',
	// Setting a map image (ADR 0014).
	unknown_scene: 'That map no longer exists on the server. Reload the page and try again.',
	unknown_level: 'That map level no longer exists on the server. Reload the page and try again.',
	unknown_asset: 'The server no longer has that image. Choose the file again.',
	not_supported_by_mock: 'The test server does not support that.',
	malformed_intent: 'The server could not understand that request.',
	// Dice notation: the mock uses bad_notation, the real server the dice_* codes.
	bad_notation: 'That dice notation is not valid. Try something like d20+5 or 2d6.',
	dice_empty: 'Enter dice to roll, for example d20+5.',
	dice_syntax: 'That dice notation is not valid. Try something like d20+5 or 2d6.',
	dice_bad_sides: 'That die does not exist. Try d4, d6, d8, d10, d12, d20 or d100.',
	dice_bad_count: 'That is not a valid number of dice.',
	dice_too_many_dice: 'That is too many dice in one roll.',
	dice_too_many_terms: 'That roll has too many parts.',
	dice_bad_keep: 'The keep or drop part of that roll is not valid.',
	dice_number_too_large: 'One of the numbers in that roll is too large.',
	dice_too_long: 'That dice notation is too long.',
	label_too_long: 'That roll label is too long. Keep it to 120 characters.',
	// Using an ability (UseAbilityIntent).
	unknown_token: 'That token is not on the map any more.',
	no_creature: 'That token has no character sheet, so it cannot use abilities.',
	unknown_ability: 'That character does not have that ability. Reload the page and try again.',
	no_targets: 'Pick at least one target first.',
	unknown_target: 'One of those targets is gone or cannot be targeted. Pick again.',
	too_many_targets: 'That is too many targets in one go. Pick fewer.',
	duplicate_target: 'The same target is picked more times than that ability allows. Pick again.',
	// Casting a levelled spell (ADR 0020).
	bad_slot_level:
		'No spell slot of that level is left, or the spell cannot be cast at that level. Pick another slot level.',
	over_target_limit: 'That spell cannot take that many targets at this slot level. Pick fewer targets.',
	// Putting a creature on the map and removing a token.
	unknown_creature: 'That creature is not in the campaign any more. Reload the page and try again.',
	bad_coordinate: 'That position is not on the map. Choose a different cell.',
	name_too_long: 'That name is too long.',
	unknown_user: 'The server does not know that player.',
	invalid_controller: 'That player cannot control a token.',
	too_many_tokens: 'This campaign has as many tokens as it can hold. Remove some first.',
	in_encounter: 'That token is in a fight. End the encounter first.',
	// Undo and setting hit points.
	unknown_event: 'The server cannot find that result any more. Reload the page and try again.',
	not_first_event: 'That result cannot be undone from this card.',
	not_undoable: 'That cannot be undone.',
	already_undone: 'That was already undone.',
	undo_blocked: 'A later change touched the same tokens. Undo that one first.',
	no_hit_points: 'That token has no hit points to set.',
	bad_hit_points: 'Those hit points are not allowed. Current must be between 0 and the maximum.',
	// Encounters.
	no_combatants: 'Tick at least one token to start the fight.',
	encounter_running: 'This map already has a fight running.',
	unknown_encounter: 'That fight is not running any more. Reload the page and try again.',
	unknown_combatant: 'That token is not in the fight.',
	not_your_turn: 'Not your turn: that character can move only on its own turn in the fight.',
	// Moving a token.
	empty_path: 'That move has no destination. Try again.',
	path_too_long: 'That move has too many steps. Move a shorter way.',
	blocked_by_wall: 'A wall or closed door is in the way. Go around it or ask the GM.',
	// Editing walls and opening doors (ADR 0021; GM only).
	too_many_walls: 'That is too many walls for one map. A map can have at most 500.',
	unknown_wall: 'That wall or door is not on the map any more. Reload the page and try again.',
	bad_wall: 'One of those walls is not valid: check its two ends and its kind.',
	not_a_door: 'That is a wall, not a door, so it cannot be opened or closed.',
	// Pings (#218) and any message sent too fast (#136).
	ping_throttled: 'Too many pings at once. Wait a moment and try again.',
	rate_limited: 'You are sending too fast. Wait a moment and try again.',
	// Setting conditions (SetConditionsIntent).
	bad_condition_id: 'That condition name is not valid.',
	conflicting_conditions: 'The same condition cannot be added and removed at once.',
	too_many_conditions: 'A token cannot have that many conditions.',
	rng_unavailable: 'The server could not roll the dice just now. Try again.'
};

export function rejectionText(code: string): string {
	return TEXT[code] ?? `The server could not do that (${code || 'no reason given'}).`;
}
