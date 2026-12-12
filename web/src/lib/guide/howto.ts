// The short "how to play" card shown on a first visit. It only explains what the page already
// does; it holds no game rules. The text is per role, because a GM, a player and a spectator
// have different first steps. Names here match the panel names on screen: Sheet, Chat,
// Initiative, Tools, Video.
import { Role } from '@tomeandtile/contracts';

/**
 * Saved once the card has been closed, so it is not shown again. The key ends with the role, so
 * someone who first visited as a player still sees "How to run the table" when they join as GM.
 * Bump the number to show the cards again.
 */
export const HOWTO_STORAGE_PREFIX = 'tt:howto:v1:';

export function howToStorageKey(role: Role): string {
	return `${HOWTO_STORAGE_PREFIX}${Role[role] ?? role}`;
}

type Storage = Pick<globalThis.Storage, 'getItem' | 'setItem'>;

export interface HowToStep {
	/** A few words, bold on the card. */
	lead: string;
	text: string;
}

export interface HowTo {
	title: string;
	steps: HowToStep[];
}

const MAP: HowToStep = {
	lead: 'The map',
	text: 'It is the big area in the middle. Scroll, or pinch on a touchpad, to zoom. Drag the background to look around.'
};

/** The map step for a player or the GM. The server refuses a spectator's ping (`not_permitted`). */
const MAP_PING: HowToStep = {
	lead: MAP.lead,
	text: `${MAP.text} Hold a spot for half a second to ping it for everyone.`
};

const PHONE: HowToStep = {
	lead: 'On a phone',
	text: 'Use the tabs at the bottom to open Sheet, Chat, Initiative and the rest. Tap a tab again to close it.'
};

/** The steps for this role, or null if the role is not known yet (the table has not loaded). */
export function howToPlay(role: Role): HowTo | null {
	if (role === Role.PLAYER) {
		return {
			title: 'How to play',
			steps: [
				MAP_PING,
				{
					lead: 'Move',
					text: 'Drag your token on the map, or click it and use the arrow keys or W A S D. In a fight it moves only on its own turn.'
				},
				{
					lead: 'Act',
					text: 'Open Sheet, press an ability, then click a token on the map or pick one in the list. Press Confirm.'
				},
				{ lead: 'Roll', text: 'In Chat, open Roll dice, type a roll such as d20+5 and press Roll.' },
				{
					lead: 'Your turn',
					text: 'A strip at the top of the map says when it is your turn. When you are done, press End turn in Initiative.'
				},
				PHONE
			]
		};
	}
	if (role === Role.GM) {
		return {
			title: 'How to run the table',
			steps: [
				MAP_PING,
				{
					lead: 'Set the scene',
					text: 'Open Tools to set the map picture, import a creature file and put a creature on the map.'
				},
				{
					lead: 'Move tokens',
					text: 'Drag any token, or click it and use the arrow keys or W A S D. You can move any token at any time.'
				},
				{
					lead: 'Start a fight',
					text: 'In Initiative, open Start an encounter and choose who is in it.'
				},
				{
					lead: 'Run turns',
					text: 'A strip at the top of the map says whose turn it is. In a fight, players move only on their own turn. Press End turn in Initiative when it is done.'
				},
				{
					lead: 'Fix a mistake',
					text: 'Result cards in Chat have Undo and Re-roll buttons that only the GM sees.'
				},
				PHONE
			]
		};
	}
	if (role === Role.SPECTATOR) {
		return {
			title: 'You are watching',
			steps: [
				MAP,
				{ lead: 'Follow along', text: 'Chat shows rolls and results. Initiative shows whose turn it is.' },
				PHONE
			]
		};
	}
	return null;
}

/** True until this role's card has been closed once. Private mode or a blocked store shows it each visit. */
export function shouldShowHowTo(storage: Storage | undefined, role: Role): boolean {
	try {
		return storage?.getItem(howToStorageKey(role)) !== 'seen';
	} catch {
		return true;
	}
}

export function markHowToSeen(storage: Storage | undefined, role: Role): void {
	try {
		storage?.setItem(howToStorageKey(role), 'seen');
	} catch {
		// Not remembered: the card shows again next visit, which is harmless.
	}
}
