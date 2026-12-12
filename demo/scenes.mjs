// The demo, scene by scene. Each scene starts with `t.scene(caption)`: the caption is burned into
// the video from that moment until the next scene starts, so the words always match what is on
// screen. Everything shown is the real app against the real server; nothing is mocked.
//
// Positions and spells follow docs/demo/SCRIPT.md and contracts/fixtures/seeds/demo-campaign.json:
// cells are 70 px, Aldric starts at (1,2), Cinderkite 1 sits on the rubble at (10,1), Bronna is at
// (1,3), and the Voidbloom Seer is hidden in the crypt.
import { cell, sleep } from './lib/table.mjs';

const ALDRIC = cell(1, 2);
const ALDRIC_ROOM = cell(4, 4); // first move, inside the west room
const NEXT_TO_KITE = cell(9, 2); // next to Cinderkite 1, in Longsword reach (SCRIPT.md)
const KITE_1 = cell(10, 1);
/** Where the GM puts Cinderkite 2 before recording: in view, and 50 ft from Bronna (Sacred Flame: 60 ft). */
export const KITE_2_FROM = cell(16, 7);
export const KITE_2 = cell(11, 5);
const PING_SPOT = cell(6, 5); // the entry passage
const PARTY = { 'Aldric Thorne': cell(1, 2), 'Kael Wren': cell(3, 2), 'Mordecai Ash': cell(1, 4) };

/**
 * Camera set-up, done before the first caption (not in the video): the views first frame the
 * whole map, partly under the docked panels, so both are panned to put the west room and the
 * nave in the open middle.
 */
export const PAN = { dx: 266, dy: 160 };

/** @param {{t: import('./record.mjs').Timeline, gm: any, pl: any, switchPlayer: Function, phone: Function}} ctx */
export async function play({ t, gm, pl, switchPlayer, phone }) {
	// 1. Both views at the same table.
	t.scene('Tome & Tile running locally: the real Rust server and web app.\nGM on the left, a player on the right, at the same table.');
	await sleep(5200);

	// 2. A first visit shows the How to play card.
	t.scene("A player's first visit opens a short How to play card for their role.");
	await sleep(2600);
	await pl.press(pl.ui.getByRole('button', { name: 'Got it' }));
	await sleep(1200);

	// 3. Moving a token.
	t.scene('The player drags Aldric. The server checks the move,\nand both screens update live.');
	await pl.dragToken(ALDRIC, ALDRIC_ROOM, 1100);
	await sleep(2200);

	// 4. Pinging a spot.
	t.scene('Hold still for half a second to ping a spot: everyone sees the rings.');
	await pl.hold(PING_SPOT, 800);
	await sleep(1800);

	// 5. The GM starts an encounter with everyone, the hidden Seer included.
	t.scene('The GM starts an encounter with every creature on the map,\nincluding the Voidbloom Seer, which is hidden from players.');
	await gm.press(gm.ui.getByText('Start an encounter', { exact: true }));
	await sleep(700);
	await gm.press(gm.ui.getByRole('button', { name: 'Select all creatures' }));
	await sleep(2300);
	await gm.press(gm.ui.getByRole('button', { name: 'Start encounter' }));
	await gm.ui.locator('ol.order li').first().waitFor();
	await pl.ui.locator('ol.order li').first().waitFor();
	await sleep(900);

	t.scene("The server rolls initiative. The GM's turn order lists the Seer, tagged (hidden);\nthe player's does not. A strip on the map says whose turn it is.");
	// The GM's bar has a row per combatant: scroll it back to the top, where the Seer is.
	const bar = await gm.ui.locator('ol.order').boundingBox();
	if (bar) {
		await gm.pointer.glide({ x: bar.x + bar.width * 0.6, y: bar.y + 20 }, 400);
		await gm.page.mouse.wheel(0, -400);
	}
	await sleep(5400);

	// 6. The turn rule: only the combatant whose turn it is may move.
	const current = await pl.currentTurn();
	const blocked = Object.keys(PARTY).find((name) => name !== current && name !== 'Aldric Thorne') ?? 'Kael Wren';
	t.scene(`In a fight a player moves only the combatant whose turn it is.\nDragging ${blocked.split(' ')[0]} now is refused: "Not your turn".`);
	await pl.dragToken(PARTY[blocked], cell(5, 5), 900);
	await pl.ui.getByText('Not your turn', { exact: false }).first().waitFor({ timeout: 5000 });
	await sleep(2600);

	// 7. The GM ends turns until it is Aldric's.
	if ((await gm.currentTurn()) !== 'Aldric Thorne') {
		t.scene("The GM presses End turn until it is Aldric's turn (sped up).");
		await t.fast(3, async () => {
			for (let i = 0; i < 10 && (await gm.currentTurn()) !== 'Aldric Thorne'; i++) {
				const before = await gm.currentTurn();
				await gm.press(gm.ui.getByRole('button', { name: 'End turn' }), 300);
				for (let w = 0; w < 50 && (await gm.currentTurn()) === before; w++) await sleep(100);
				await sleep(500);
			}
		});
		await sleep(900);
	}
	if ((await pl.currentTurn()) !== 'Aldric Thorne') throw new Error('Aldric did not get the turn');

	// 8. Aldric moves up to the Cinderkite and attacks.
	t.scene("It is Aldric's turn, so his move goes through:\nthe player brings him next to Cinderkite 1.");
	await pl.dragToken(ALDRIC_ROOM, NEXT_TO_KITE, 1300);
	await sleep(1500);

	t.scene('Attack: Longsword on the Sheet, click the Cinderkite, Confirm. The server rolls,\n3D dice show its roll, and a result card and the map show the hit and the damage.');
	await pl.press(pl.ui.getByRole('button', { name: 'Longsword', exact: true }));
	await sleep(700);
	await pl.clickMap(KITE_1);
	await sleep(800);
	await pl.press(pl.ui.getByRole('button', { name: 'Confirm' }));
	await sleep(7500);
	const kiteDown = await kiteIsDown(gm);

	// 9. A spell's target limit.
	t.scene('Spells take only as many targets as their slot allows: Hold Person asks for one,\nso a second pick replaces the first. (Cancelled, to keep the slot.)');
	await pl.ui.locator('.who select').selectOption({ label: 'Mordecai Ash' });
	await sleep(600);
	await pl.press(pl.ui.getByRole('button', { name: 'Hold Person', exact: true }));
	await sleep(900);
	await pl.press(pl.ui.locator('.targeting ul.tokens button', { hasText: 'Hollowvale Hexer' }));
	await sleep(1100);
	await pl.press(pl.ui.locator('.targeting ul.tokens button', { hasText: 'Cinderkite 2' }));
	await sleep(1600);
	await pl.press(pl.ui.locator('.targeting').getByRole('button', { name: 'Cancel' }));
	await sleep(500);

	// 10. Chat and a free-form roll.
	t.scene('Chat, and free-form dice: the server rolls d20+5,\nand everyone sees the same result.');
	await pl.type(pl.ui.locator('#chat-text'), 'Aldric holds the nave. Watch the altar!');
	await pl.press(pl.ui.getByRole('button', { name: 'Send', exact: true }));
	await sleep(600);
	await pl.type(pl.ui.locator('.roll-form .dice input'), 'd20+5');
	await pl.press(pl.ui.getByRole('button', { name: 'Roll', exact: true }));
	await sleep(5200);

	// 11. A second player casts a spell with a saving throw.
	await t.cut(async () => {
		await switchPlayer();
	});
	const target = kiteDown ? KITE_2 : KITE_1;
	t.scene('A second player signs in and casts Sacred Flame with Bronna on a Cinderkite.\nIt makes a DEX saving throw; the card shows the save and any damage.');
	await sleep(1000);
	await pl.press(pl.ui.getByRole('button', { name: 'Sacred Flame', exact: true }));
	await sleep(600);
	await pl.clickMap(target);
	await sleep(700);
	await pl.press(pl.ui.getByRole('button', { name: 'Confirm' }));
	await sleep(6500);

	// 12. The phone layout.
	await t.cut(async () => {
		await phone();
	});
	t.scene('The same table on a phone-sized screen: the panels become tabs at the bottom.\nVideo and voice run over LiveKit in the live deployment.');
	await sleep(2200);
	await pl.press(pl.ui.locator('.phone-tabs').getByRole('button', { name: 'Initiative' }));
	await sleep(2800);
	t.end();
}

/** True when the GM's turn order shows Cinderkite 1 as down (the GM sees every combatant). */
async function kiteIsDown(gm) {
	const row = gm.ui.locator('ol.order li', { hasText: 'Cinderkite 1' }).first();
	const text = (await row.innerText().catch(() => '')).toLowerCase();
	return text.includes('down') || text.includes('dead') || text.includes('defeated');
}
