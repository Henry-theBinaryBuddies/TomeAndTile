// The demo, scene by scene. Each scene starts with `t.scene(caption)`: the caption is burned into
// the video from that moment until the next scene starts, so the words always match what is on
// screen. Everything shown is the real app against the real server; nothing is mocked.
//
// Every step waits for what it needs (the targeting box, a pick, a new result card) and checks
// what it claims (a move not refused, the hidden Seer only on the GM's side), so a run that goes
// wrong fails instead of recording a scene that does not match its caption. Dice are rolled by the
// server, so the attack's caption is written after the roll, from the result card itself.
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

const RESULT = '#panel-chat-body article.result'; // an ability's result card (ResultCard.svelte)
const ROLL = '#panel-chat-body article.roll'; // a free-form roll's card (RollCard.svelte)
const CHAT_LOG = '#panel-chat-body .log';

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
	await sleep(3200);

	// 2. A first visit shows the How to play card.
	t.scene("A player's first visit opens a short How to play card for their role.");
	await sleep(1500);
	await pl.press(pl.ui.getByRole('button', { name: 'Got it' }));
	await sleep(1000);

	// 3. Moving a token.
	t.scene('The player drags Aldric. The server checks the move,\nand both screens update live.');
	await pl.moveToken(ALDRIC, ALDRIC_ROOM, 1100); // includes 1.5 s watching for a refusal
	await sleep(700);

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
	await sleep(600);

	t.scene("The server rolls initiative. The GM's turn order lists the Seer, tagged (hidden);\nthe player's does not. A strip on the map says whose turn it is.");
	// Picking the creatures scrolled the GM's Initiative panel down: wheel it back to the top, so
	// the round, the current turn and every row show.
	const initiative = gm.ui.locator('#panel-initiative-body');
	await gm.wheelUntil(initiative, -120, async () => (await initiative.evaluate((el) => el.scrollTop)) === 0);
	await gm.ui.locator('ol.order li', { hasText: 'Voidbloom Seer (hidden)' }).waitFor({ timeout: 3000 });
	if ((await pl.ui.locator('ol.order li', { hasText: 'Voidbloom Seer' }).count()) !== 0) {
		throw new Error("the player's turn order lists the hidden Seer");
	}
	await sleep(4800);

	// 6. The turn rule: only the combatant whose turn it is may move.
	const current = await pl.currentTurn();
	const blocked = Object.keys(PARTY).find((name) => name !== current && name !== 'Aldric Thorne') ?? 'Kael Wren';
	t.scene(`In a fight a player moves only the combatant whose turn it is.\nDragging ${blocked.split(' ')[0]} now is refused: "Not your turn".`);
	await pl.dragToken(PARTY[blocked], cell(5, 5), 900);
	await pl.ui.getByText('Not your turn', { exact: false }).first().waitFor({ timeout: 5000 });
	// Keep this caption until the notice has gone, so it is never on screen during Aldric's move.
	await pl.waitForNoRefusal();
	await sleep(300);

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
	await pl.moveToken(ALDRIC_ROOM, NEXT_TO_KITE, 1300);
	await sleep(300);

	t.scene('Attack: Longsword on the Sheet, click the Cinderkite, Confirm.\nThe server rolls, and 3D dice on both screens show its roll.');
	const [gmResultsBefore, resultsBefore] = await Promise.all([gm, pl].map((v) => v.ui.locator(RESULT).count()));
	await pl.press(pl.ui.getByRole('button', { name: 'Longsword', exact: true }));
	await pl.waitForTargeting();
	await sleep(300);
	await pl.clickMap(KITE_1);
	await pl.waitForOnlyPick('Cinderkite 1');
	await sleep(500);
	await pl.press(pl.ui.getByRole('button', { name: 'Confirm' }));
	const [gmAttack, attack] = await Promise.all([gm.newEntry(RESULT, gmResultsBefore), pl.newEntry(RESULT, resultsBefore)]);
	await sleep(4000); // the dice land

	// The card's first lines (the target, and Hit or Miss) are above the chat's bottom edge: scroll
	// the chat up to them. The caption is written from the cards, so it says what really happened.
	// The server leaves the damage figure off a player's card for a monster whose sheet they cannot
	// see (crates/server/src/view.rs), so the damage is read from the GM's copy, which shows it.
	const outcome = (await attack.locator('.target .outcome').first().innerText()).trim();
	for (const card of [gmAttack, attack]) {
		if ((await card.locator('.title').first().innerText()).trim() !== 'Longsword') {
			throw new Error('the new result card is not the Longsword attack');
		}
	}
	const damageLine = gmAttack.locator('.applied span', { hasText: 'Damage:' }).first();
	const damage = (await damageLine.count()) ? (await damageLine.innerText()).replace(/^Damage:\s*/, '').trim() : '';
	const dropped = (await attack.locator('.applied .zero').count()) > 0;
	let said = `Result: ${outcome} on Cinderkite 1.`;
	if (damage) said += ` The GM's card also shows the damage: ${damage}.`;
	if (dropped) said += '\nIt drops to 0 hit points, and the turn order marks it Down.';
	t.scene(said);
	await showCardTop(pl, attack);
	if (damage) await showInLog(gm, damageLine);
	await sleep(3200);
	await logToBottom(pl);
	await logToBottom(gm);
	const kiteDown = await kiteIsDown(gm);
	if (dropped !== kiteDown) throw new Error(`the card and the GM's turn order disagree on Cinderkite 1 (dropped: ${dropped})`);

	// 9. A spell's target limit.
	t.scene('Spells take only as many targets as their slot allows: Hold Person asks for one,\nso a second pick replaces the first. (Cancelled, to keep the slot.)');
	await pl.ui.locator('.who select').selectOption({ label: 'Mordecai Ash' });
	await sleep(600);
	await pl.press(pl.ui.getByRole('button', { name: 'Hold Person', exact: true }));
	await pl.waitForTargeting();
	await pl.ui.locator('.targeting .hint', { hasText: 'Pick a target.' }).waitFor({ timeout: 3000 });
	await sleep(500);
	// Humanoids only, as the spell says (SCRIPT.md): the Hexer, then Borin, a dwarf.
	await pl.press(pl.ui.locator('.targeting ul.tokens button', { hasText: 'Hollowvale Hexer' }));
	await pl.waitForOnlyPick('Hollowvale Hexer');
	await sleep(900);
	await pl.press(pl.ui.locator('.targeting ul.tokens button', { hasText: 'Borin Stonehelm' }));
	await pl.waitForOnlyPick('Borin Stonehelm');
	await sleep(1500);
	await pl.press(pl.ui.locator('.targeting').getByRole('button', { name: 'Cancel' }));
	await sleep(500);

	// 10. Chat and a free-form roll.
	t.scene('Chat, and free-form dice: the server rolls d20+5,\nand everyone sees the same result.');
	await pl.type(pl.ui.locator('#chat-text'), 'Aldric holds the nave. Watch the altar!');
	await pl.press(pl.ui.getByRole('button', { name: 'Send', exact: true }));
	await sleep(600);
	const rollsBefore = await Promise.all([gm, pl].map((v) => v.ui.locator(ROLL).count()));
	await pl.type(pl.ui.locator('.roll-form .dice input'), 'd20+5');
	await pl.press(pl.ui.getByRole('button', { name: 'Roll', exact: true }));
	await Promise.all([gm, pl].map((v, i) => v.newEntry(ROLL, rollsBefore[i])));
	await sleep(5400); // the dice land on the player's new card, then clear it

	// 11. A second player casts a spell with a saving throw.
	await t.cut(async () => {
		await switchPlayer();
	});
	const target = kiteDown ? KITE_2 : KITE_1;
	const targetName = kiteDown ? 'Cinderkite 2' : 'Cinderkite 1';
	t.scene('A second player signs in. Bronna casts Sacred Flame on a Cinderkite: a DEX save.\nIn a fight only moves wait for a turn; spells and attacks do not.');
	await sleep(1000);
	const savesBefore = await pl.ui.locator(RESULT).count();
	await pl.press(pl.ui.getByRole('button', { name: 'Sacred Flame', exact: true }));
	await pl.waitForTargeting();
	await sleep(300);
	await pl.clickMap(target);
	await pl.waitForOnlyPick(targetName);
	await sleep(500);
	await pl.press(pl.ui.getByRole('button', { name: 'Confirm' }));
	const save = await pl.newEntry(RESULT, savesBefore);
	const title = (await save.locator('.title').first().innerText()).trim();
	if (title !== 'Sacred Flame') throw new Error(`the new card is ${title}, not Sacred Flame`);
	await sleep(3800); // the dice land

	// As with the attack: scroll up to the card's first lines, where the save's outcome is, and
	// caption what the card says.
	const saved = (await save.locator('.target .outcome').first().innerText()).trim();
	const fell = (await save.locator('.applied .zero').count()) > 0;
	const verdict = { Saved: 'makes its DEX save', 'Failed the save': 'fails its DEX save' }[saved];
	if (!verdict) throw new Error(`unexpected outcome on the Sacred Flame card: ${saved}`);
	t.scene(
		`Result: ${targetName} ${verdict}${saved === 'Saved' ? '.' : fell ? ', takes the radiant damage and drops to 0 hit points.' : ' and takes the radiant damage.'}`
	);
	await showCardTop(pl, save);
	await sleep(3000);
	// Park the pointer beside the views, above the caption band, before the cut.
	await pl.pointer.glide({ x: 1860, y: 600 }, 400);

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

/** Wheel a view's chat up until the first line of `card` (the target and its outcome) shows. */
async function showCardTop(view, card) {
	const log = view.ui.locator(CHAT_LOG);
	const line = card.locator('.target .line').first();
	await view.wheelUntil(log, -60, async () => {
		const [l, b] = [await line.boundingBox(), await log.boundingBox()];
		return !!l && !!b && l.y >= b.y + 4;
	});
}

/** Wheel a view's chat up until `el` is wholly inside it (nothing to do if it already is). */
async function showInLog(view, el) {
	const log = view.ui.locator(CHAT_LOG);
	await view.wheelUntil(log, -60, async () => {
		const [e, b] = [await el.boundingBox(), await log.boundingBox()];
		return !!e && !!b && e.y >= b.y && e.y + e.height <= b.y + b.height;
	});
}

/** Wheel a view's chat back to the bottom, so it follows new lines again. */
async function logToBottom(view) {
	const log = view.ui.locator(CHAT_LOG);
	await view.wheelUntil(log, 240, async () =>
		log.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight < 4)
	);
}

/** True when the GM's turn order shows Cinderkite 1 as down (the GM sees every combatant). */
async function kiteIsDown(gm) {
	const row = gm.ui.locator('ol.order li', { hasText: 'Cinderkite 1' }).first();
	return (await row.locator('.health.down').count()) > 0;
}
