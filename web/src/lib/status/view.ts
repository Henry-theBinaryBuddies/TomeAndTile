// Words for the places that can be empty or cut off: no map, no character, a lost connection,
// a return after one. Each says what to do next. Nothing here decides anything about the game;
// it only reads what the server has sent and what the socket is doing.
import { Role } from '@tomeandtile/contracts';
import type { ConnectionState } from '../net';

export interface Notice {
	text: string;
	/** `lost` is the one that matters most: what the person does now is not reaching the table. */
	kind: 'lost' | 'info';
}

export interface ConnectionInput {
	connection: ConnectionState;
	/** True once a Snapshot has arrived on the current connection. */
	joined: boolean;
	/** True if this page has been joined at least once before. */
	everJoined: boolean;
	/** True for a few seconds after a lost connection came back and the table loaded again. */
	welcomeBack: boolean;
	/** True once the server refused the sign-in. Retrying is pointless, so none is promised. */
	refused?: boolean;
	/** False if the page had no invite to send (the link was not opened). */
	hadToken?: boolean;
}

/**
 * The line shown across the page while the connection is not working, or null when it is fine.
 * The first connection is not a problem to report: the panels already say "Connecting…".
 */
export function connectionNotice(input: ConnectionInput): Notice | null {
	const { connection, joined, everJoined, welcomeBack, refused = false, hadToken = true } = input;
	if (refused) {
		return {
			kind: 'lost',
			text: hadToken
				? "This invite link isn't valid. Ask your GM for a new one."
				: 'Open the invite link your GM sent you.'
		};
	}
	if (connection === 'closed') {
		return {
			kind: 'lost',
			text: everJoined
				? 'Connection lost. Trying again. What you do now is not sent. If it does not come back, check your internet and reload the page.'
				: 'Could not reach the server. Trying again. If it does not come back, check your internet and reload the page.'
		};
	}
	if (!everJoined) return null;
	if (!joined) {
		return {
			kind: 'info',
			text:
				connection === 'connecting'
					? 'Reconnecting to the table…'
					: 'Connected again. Loading the table…'
		};
	}
	if (welcomeBack) {
		return {
			kind: 'info',
			text: 'Back online. The table was loaded again from the server, so check that what you see is current.'
		};
	}
	return null;
}

/**
 * What the map area says when no map image is on the table, or null when there is one (or the
 * table has not loaded yet, which has its own words).
 */
export function noMapText(state: { joined: boolean; hasMap: boolean; role: Role }): string | null {
	if (!state.joined || state.hasMap) return null;
	return state.role === Role.GM
		? 'There is no map on the table yet. Open the Tools panel and choose a map image.'
		: 'There is no map on the table yet. The GM will put one here.';
}

/** What the Sheet says when it has no character to show. */
export function noSheetText(state: { role: Role }): string {
	switch (state.role) {
		case Role.GM:
			return 'There are no characters or creatures yet. Open the Tools panel and import a creature file.';
		case Role.SPECTATOR:
			return 'Spectators do not have a character sheet.';
		default:
			return 'You do not have a character at this table yet. Ask the GM to give you one.';
	}
}
