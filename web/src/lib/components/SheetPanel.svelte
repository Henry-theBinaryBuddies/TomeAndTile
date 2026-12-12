<script lang="ts">
	import { tick, untrack } from 'svelte';
	import { Role, RollMode } from '@tomeandtile/contracts';
	import { canEditConditions, conditionList, immunityList, roundOf } from '../conditions';
	import { noSheetText } from '../status';
	import ConditionChips from './ConditionChips.svelte';
	import ConditionEditor from './ConditionEditor.svelte';
	import { getGameClient } from '../net';
	import { rejectionText, rememberUse } from '../chat';
	import {
		abilityGroups,
		actingTokenId,
		beginTargeting,
		buildUseAbilityKind,
		chosenTokenFor,
		endTargeting,
		keepTargeting,
		limitWarning,
		liveState,
		ordinal,
		pickCount,
		pickHint,
		pickToken,
		picksFull,
		picksTargets,
		removePick,
		selectActingToken,
		selectCreature,
		selectedChoice,
		sentSlotLevel,
		setCastLevel,
		setMode,
		sheetChoices,
		sheetSelection,
		spellSlotsView,
		startTargeting,
		statBlockView,
		targetingSession,
		updateTargeting,
		type AbilityView
	} from '../sheet';

	const client = getGameClient();
	const { state: panelState, lastRejection } = client;

	// ---- whose sheet ----
	const choices = $derived(sheetChoices($panelState));
	// Which character, and which token acts, are kept in a shared store (sheet/session.ts): this
	// panel's body is unmounted when it is collapsed or closed, and picking must survive that.
	const current = $derived(selectedChoice(choices, $sheetSelection));
	// A plain string: `current` is rebuilt on every server update, but the id only changes when
	// another character is shown. Effects that must ignore unrelated updates read this.
	const currentId = $derived(current?.creatureId ?? '');
	// Which token acts, when the character has more than one on this map.
	const chosenTokenId = $derived(chosenTokenFor($sheetSelection, currentId));
	const actingId = $derived(current ? actingTokenId(current, chosenTokenId) : null);
	const creature = $derived(current ? $panelState.creatures[current.creatureId] : undefined);
	// The viewer's token for this character (the one that acts), if it is known which: hit points
	// and health are live on the token, not on the creature.
	const actingToken = $derived.by(() => {
		const id = current ? actingTokenId(current, chosenTokenId) : null;
		return id ? $panelState.tokens[id] : undefined;
	});
	// The token's own pools and recharge marks, when this viewer may see them (see liveState). Two
	// tokens of one creature keep their own, so this follows the token that acts.
	const live = $derived(
		creature
			? liveState(actingToken, creature, {
					userId: $panelState.userId,
					isGm: $panelState.role === Role.GM
				})
			: undefined
	);
	const block = $derived(creature ? statBlockView(creature, actingToken, live) : null);
	const conditions = $derived(conditionList(
			actingToken,
			creature,
			$panelState.tokens,
			actingToken ? roundOf($panelState.encounters, actingToken.tokenId) : undefined
		));
	const immunities = $derived(immunityList(creature));
	const isGm = $derived(canEditConditions($panelState.role));
	let editing = $state(false);
	let editButton = $state<HTMLButtonElement>();
	async function closeEditor() {
		editing = false;
		await tick();
		editButton?.focus();
	}
	// Another character or token: the editor was for the one before.
	$effect(() => {
		actingId;
		untrack(() => (editing = false));
	});
	const groups = $derived(creature ? abilityGroups(creature, live) : []);
	// The Spell slots row: one chip per level, from the token's own pools when this viewer may see them.
	const slotChips = $derived(creature ? spellSlotsView(creature, live) : []);
	const canAct = $derived(actingId !== null);

	// ---- targeting ----
	// Kept in a shared store, not here: the map adds picks too, and on a phone this panel is
	// closed (unmounted) while the person taps the map.
	const targeting = $derived($targetingSession?.state ?? null);
	// What the ability being aimed will spend at the chosen level, read from the current list so it
	// follows an update.
	const spendText = $derived.by(() => {
		if (!targeting) return '';
		const aimed = groups.flatMap((g) => g.abilities).find((a) => a.abilityId === targeting.abilityId);
		if (!aimed) return '';
		if (targeting.castLevel === aimed.ownLevel) return aimed.spendText;
		return aimed.levelChoices.find((c) => c.level === targeting.castLevel)?.spendText ?? '';
	});
	let startedFrom = '';
	let wasTargeting = false;
	let sentId = $state<string | null>(null);
	let sentName = $state('');
	let sendNote = $state('');
	let targetingEl = $state<HTMLElement>();

	const sceneTokens = $derived(
		Object.values($panelState.tokens).filter(
			(t) => $panelState.activeSceneId === '' || t.sceneId === $panelState.activeSceneId
		)
	);
	const warning = $derived(targeting ? limitWarning(targeting) : '');
	const rejection = $derived(
		$lastRejection && sentId && $lastRejection.clientIntentId === sentId
			? rejectionText($lastRejection.code)
			: ''
	);

	function tokenName(id: string): string {
		return $panelState.tokens[id]?.name.trim() || 'Unknown';
	}

	async function start(ability: AbilityView) {
		if (!current) return;
		beginTargeting(currentId, startTargeting(ability));
		startedFrom = `ability-${ability.abilityId}`;
		sentId = null;
		sendNote = '';
		await tick();
		targetingEl?.focus();
	}

	function stop() {
		endTargeting();
	}

	// However picking ended (Confirm, Cancel, Escape, another character), put focus back on the
	// ability's button if this panel is on screen.
	$effect(() => {
		const active = targeting !== null;
		if (wasTargeting && !active) {
			void tick().then(() => document.getElementById(startedFrom)?.focus());
		}
		wasTargeting = active;
	});

	function confirm() {
		if (!targeting || !actingId) return;
		const id = client.send(buildUseAbilityKind(actingId, targeting));
		if (id === null) {
			sendNote = 'Not connected, so that was not sent.';
			return;
		}
		sendNote = '';
		sentId = id;
		sentName = targeting.abilityName;
		// So the GM's Re-roll on the result can send the same use again.
		rememberUse(id, {
			sourceTokenId: actingId,
			abilityId: targeting.abilityId,
			targetTokenIds: picksTargets(targeting) ? [...targeting.picks] : [],
			mode: targeting.mode,
			slotLevel: sentSlotLevel(targeting)
		});
		stop();
	}

	// Escape is handled for the whole page by the map (the Sheet may be closed), and it runs
	// before the phone layout's own Escape handler, so the first Escape only ends picking.

	// Leave targeting if the person switches character, or the character goes away. Reads only
	// the id, so an unrelated server update (a roll, a move) does not end it mid-pick.
	$effect(() => {
		const shown = currentId;
		untrack(() => {
			if ($targetingSession && !keepTargeting($targetingSession.creatureId, shown)) endTargeting();
		});
	});

	const MODES: [RollMode, string][] = [
		[RollMode.NORMAL, 'Normal'],
		[RollMode.ADVANTAGE, 'Advantage'],
		[RollMode.DISADVANTAGE, 'Disadvantage']
	];
</script>

{#if !$panelState.joined}
	<p class="empty">Connecting…</p>
{:else if !current || !creature || !block}
	<p class="empty">{noSheetText({ role: $panelState.role })}</p>
{:else}
	<div class="sheet">
		<header class="who">
			{#if choices.length > 1}
				<label class="picker">
					<span>Character</span>
					<select
						value={current.creatureId}
						onchange={(e) => selectCreature(e.currentTarget.value)}
					>
						{#each choices as choice (choice.creatureId)}
							<option value={choice.creatureId}>{choice.name}</option>
						{/each}
					</select>
				</label>
			{:else}
				<h3 class="name">{block.name}</h3>
			{/if}
			{#if block.summary}<p class="summary">{block.summary}</p>{/if}
		</header>

		{#if current.tokens.length > 1}
			<label class="picker">
				<span>Act as</span>
				<select
					value={chosenTokenId}
					onchange={(e) => selectActingToken(currentId, e.currentTarget.value)}
					disabled={targeting !== null}
				>
					<option value="">Choose a token</option>
					{#each current.tokens as token (token.tokenId)}
						<option value={token.tokenId}>{token.name}</option>
					{/each}
				</select>
			</label>
			{#if !canAct}
				<p class="note">This character has more than one token on the map. Choose which one acts.</p>
			{/if}
		{/if}

		{#if targeting}
			<section
				class="targeting"
				aria-labelledby="targeting-title"
				tabindex="-1"
				bind:this={targetingEl}
			>
				<h3 id="targeting-title">{targeting.abilityName}</h3>

				{#if targeting.levelChoices.length > 1}
					<label class="picker">
						<span>Cast at level</span>
						<select
							value={String(targeting.castLevel)}
							onchange={(e) => {
								const level = Number(e.currentTarget.value);
								updateTargeting((t) => setCastLevel(t, level));
							}}
						>
							{#each targeting.levelChoices as level (level)}
								<option value={String(level)}>{ordinal(level)}</option>
							{/each}
						</select>
					</label>
				{/if}

				{#if picksTargets(targeting)}
					<p class="hint">{pickHint(targeting)}</p>
					<ul class="tokens" aria-label="Tokens on this map">
						{#each sceneTokens as token (token.tokenId)}
							{@const count = pickCount(targeting, token.tokenId)}
							<li>
								<!-- At the limit, an unpicked token adds nothing: aria-disabled keeps it focusable. -->
								<button
									type="button"
									aria-pressed={targeting.ordered ? undefined : count > 0}
									aria-disabled={count === 0 && picksFull(targeting) ? 'true' : undefined}
									class:picked={count > 0}
									onclick={() => updateTargeting((t) => pickToken(t, token.tokenId))}
								>
									{token.name.trim() || 'Unknown'}{token.tokenId === actingId ? ' (you)' : ''}{targeting.ordered && count > 0 ? ` ×${count}` : ''}
								</button>
							</li>
						{:else}
							<li class="empty">There are no tokens on this map.</li>
						{/each}
					</ul>
					<ol class="picks" aria-label="Chosen targets, in order">
						{#each targeting.picks as id, i (i)}
							<li>
								<span>{targeting.ordered ? `Attack ${i + 1}: ` : ''}{tokenName(id)}</span>
								<button
									type="button"
									class="small"
									aria-label="Remove {tokenName(id)}, pick {i + 1}"
									onclick={() => updateTargeting((t) => removePick(t, i))}>Remove</button
								>
							</li>
						{/each}
					</ol>
				{:else}
					<p class="hint">This ability is used on the character itself.</p>
				{/if}

				<fieldset class="mode">
					<legend>Roll mode</legend>
					{#each MODES as [value, label] (value)}
						<label>
							<input
								type="radio"
								name="roll-mode"
								checked={targeting.mode === value}
								onchange={() => updateTargeting((t) => setMode(t, value))}
							/>
							<span>{label}</span>
						</label>
					{/each}
				</fieldset>

				{#if spendText}<p class="spend">{spendText}</p>{/if}

				<p class="warn" role="status" aria-live="polite">{warning}</p>

				<div class="actions">
					<button type="button" class="primary" onclick={confirm}>Confirm</button>
					<button type="button" onclick={stop}>Cancel</button>
				</div>
				<p class="hint small-print">Press Escape to cancel.</p>
			</section>
		{/if}

		<p class="status" role="status" aria-live="polite">
			{sentId && !rejection ? `Sent ${sentName} to the server.` : ''}
		</p>
		{#if sendNote || rejection}
			<p class="error" role="alert">{sendNote || rejection}</p>
		{/if}

		<dl class="stats">
			{#each block.stats as stat (stat.label)}
				<div><dt>{stat.label}</dt><dd>{stat.value}</dd></div>
			{/each}
		</dl>
		{#if block.scores}
			<dl class="stats scores" aria-label="Ability scores">
				{#each block.scores as s (s.label)}
					<div><dt>{s.label}</dt><dd>{s.value}</dd></div>
				{/each}
			</dl>
		{:else}
			<p class="note">Ability scores: unknown.</p>
		{/if}
		<section class="conditions" aria-label="Conditions">
			<p class="line"><strong>Conditions:</strong></p>
			<ConditionChips list={conditions} />
			{#if immunities.length > 0}
				<p class="line">
					<strong>Condition immunities:</strong>
					{immunities.map((i) => i.name).join(', ')}
				</p>
			{/if}
			{#if isGm && actingId}
				{#if editing}
					<!-- Keyed: a different acting token starts a new editor, not the old boxes. -->
					{#key actingId}
						<ConditionEditor tokenId={actingId} onclose={closeEditor} />
					{/key}
				{:else}
					<button type="button" bind:this={editButton} onclick={() => (editing = true)}>
						Edit conditions
					</button>
				{/if}
			{/if}
		</section>
		{#each block.lists as list (list.label)}
			<p class="line"><strong>{list.label}:</strong> {list.value}</p>
		{/each}
		{#if block.resources.length > 0}
			<p class="line">
				<strong>{block.resourcesLive ? 'Resources' : 'Resources (stat block maximums)'}:</strong>
				{block.resources.map((r) => `${r.label} ${r.value}`).join(', ')}
			</p>
		{/if}

		{#if current.tokens.length === 0}
			<p class="note">This character has no token on the map yet, so its abilities cannot be used.</p>
		{/if}

		{#if slotChips.length > 0}
			<section class="slots" aria-labelledby="slots-title">
				<h3 id="slots-title">Spell slots</h3>
				<ul class="chips">
					{#each slotChips as chip (chip.key)}
						<li class="chip" class:spent={chip.live && chip.current === 0}>
							<span class="sr-only">{chip.text}</span>
							<span aria-hidden="true" class="chip-name">{chip.name}</span>
							{#if chip.pips.length > 0}
								<span aria-hidden="true" class="pips">
									{#each chip.pips as filled, i (i)}<span class="pip" class:filled></span>{/each}
								</span>
							{/if}
							<span aria-hidden="true" class="chip-count">{chip.live ? `${chip.current}/${chip.max}` : `up to ${chip.max}`}</span>
						</li>
					{/each}
				</ul>
			</section>
		{/if}

		{#each groups as group (group.cost)}
			<section class="group" aria-labelledby="group-{group.cost}">
				<h3 id="group-{group.cost}">{group.label}</h3>
				<ul class="abilities">
					{#each group.abilities as ability (ability.abilityId)}
						<li class="ability">
							{#if ability.kind === 'usable' || ability.kind === 'area' || ability.kind === 'unsupported'}
								<button
									type="button"
									id="ability-{ability.abilityId}"
									class="use"
									disabled={ability.kind !== 'usable' || !canAct || targeting !== null}
									aria-describedby="ability-{ability.abilityId}-info"
									onclick={() => void start(ability)}>{ability.name}</button
								>
							{:else}
								<span class="plain">{ability.name}</span>
							{/if}
							<p class="info" id="ability-{ability.abilityId}-info">
								{[
									ability.rangeText !== 'Unknown' ? ability.rangeText : '',
									ability.targetText,
									ability.resourceText,
									ability.recharging ? 'Recharging' : '',
									ability.note,
									ability.kind === 'passive' ? 'Always on.' : '',
									ability.kind === 'no_steps' ? 'Nothing to roll.' : ''
								]
									.filter(Boolean)
									.join(' · ')}
							</p>
							{#each ability.stepLines as line, i (i)}
								<p class="info step">{line}</p>
							{/each}
							{#if ability.description}
								<details>
									<summary>Details</summary>
									<p class="desc">{ability.description}</p>
								</details>
							{/if}
						</li>
					{/each}
				</ul>
			</section>
		{/each}
	</div>
{/if}

<style>
	.sheet {
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
		min-width: 0;
	}
	.who {
		display: flex;
		flex-wrap: wrap;
		gap: 0.2rem 0.8rem;
		align-items: baseline;
	}
	.name {
		margin: 0;
		font-size: 1.1rem;
		overflow-wrap: anywhere;
	}
	.summary {
		margin: 0;
		color: var(--muted);
		overflow-wrap: anywhere;
	}
	.picker {
		display: flex;
		flex-direction: column;
		gap: 0.15rem;
		font-size: 0.8rem;
		color: var(--muted);
	}
	.picker select {
		max-width: 100%;
	}
	@media (max-width: 640px) {
		.picker select {
			min-height: 44px;
		}
	}
	.stats {
		display: flex;
		flex-wrap: wrap;
		gap: 0.4rem;
		margin: 0;
	}
	.stats div {
		min-width: 4.2rem;
		padding: 0.3rem 0.55rem;
		background: var(--panel-head);
		border: 1px solid var(--border);
		border-radius: 8px;
		text-align: center;
	}
	.stats dt {
		color: var(--muted);
		font-size: 0.75rem;
	}
	.stats dd {
		margin: 0;
		font-weight: 600;
	}
	.line,
	.note,
	.hint,
	.status,
	.error,
	.warn {
		margin: 0;
		overflow-wrap: anywhere;
	}
	.note,
	.hint,
	.status {
		color: var(--muted);
		font-size: 0.85rem;
	}
	.status:empty,
	.warn:empty {
		display: none;
	}
	.error {
		color: #ff9e9e;
	}
	.warn {
		color: #ffd27a;
		font-size: 0.85rem;
	}
	.group h3,
	.slots h3,
	.targeting h3 {
		margin: 0.4rem 0 0.2rem;
		font-size: 0.95rem;
	}
	/* The Spell slots row: one chip per level. A filled dot is a slot left, a hollow ring one used;
	   the count says the same in numbers, so colour is never the only cue. */
	.chips {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		gap: 0.4rem;
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		padding: 0.2rem 0.6rem;
		background: var(--panel-head);
		border: 1px solid var(--border);
		border-radius: 999px;
		font-size: 0.85rem;
	}
	.chip.spent {
		border-style: dashed;
	}
	.chip-name {
		font-weight: 600;
	}
	.pips {
		display: inline-flex;
		gap: 0.2rem;
	}
	.pip {
		box-sizing: border-box;
		width: 0.65rem;
		height: 0.65rem;
		border: 2px solid var(--accent);
		border-radius: 50%;
	}
	.pip.filled {
		background: var(--accent);
	}
	.chip-count {
		color: var(--muted);
		font-variant-numeric: tabular-nums;
	}
	.spend {
		margin: 0;
		font-size: 0.9rem;
		overflow-wrap: anywhere;
	}
	.abilities {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 0.4rem;
	}
	.ability {
		padding: 0.4rem 0.55rem;
		background: var(--panel-head);
		border: 1px solid var(--border);
		border-radius: 8px;
		overflow-wrap: anywhere;
	}
	.use {
		padding: 0 0.8rem;
		font-weight: 600;
	}
	@media (max-width: 640px) {
		.use {
			min-height: 44px;
		}
	}
	.plain {
		font-weight: 600;
	}
	.info {
		margin: 0.2rem 0 0;
		color: var(--muted);
		font-size: 0.85rem;
	}
	.info:empty {
		display: none;
	}
	.step {
		color: var(--text);
	}
	details {
		margin-top: 0.2rem;
		font-size: 0.85rem;
	}
	summary {
		cursor: pointer;
		color: var(--muted);
		min-height: 24px;
	}
	.desc {
		margin: 0.2rem 0 0;
	}
	.targeting {
		padding: 0.6rem;
		background: var(--panel-head);
		border: 1px solid var(--accent);
		border-radius: 8px;
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
	}
	.targeting h3 {
		margin: 0;
		overflow-wrap: anywhere;
	}
	.tokens,
	.picks {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		gap: 0.6rem;
	}
	.tokens button {
		padding: 0 0.8rem;
		max-width: 100%;
		overflow-wrap: anywhere;
	}
	@media (max-width: 640px) {
		.tokens button {
			min-height: 44px;
		}
	}
	.tokens button.picked {
		border-color: var(--accent);
		box-shadow: inset 0 0 0 1px var(--accent);
	}
	.picks li {
		display: flex;
		gap: 0.4rem;
		align-items: center;
		padding: 0.15rem 0.2rem 0.15rem 0.6rem;
		border: 1px solid var(--border);
		border-radius: 999px;
		max-width: 100%;
		overflow-wrap: anywhere;
	}
	.small {
		min-height: 32px;
	}
	.mode {
		display: flex;
		flex-wrap: wrap;
		gap: 0.6rem 0.9rem;
		border: 1px solid var(--border);
		border-radius: 8px;
		margin: 0;
		padding: 0.3rem 0.6rem;
	}
	.mode legend {
		color: var(--muted);
		font-size: 0.8rem;
		padding: 0 0.3rem;
	}
	.mode label {
		display: flex;
		gap: 0.3rem;
		align-items: center;
	}
	@media (max-width: 640px) {
		.mode label {
			min-height: 44px;
		}
	}
	/* Confirm and Cancel stay on screen however long the target list is (#113). */
	.targeting .actions {
		position: sticky;
		bottom: -0.8rem; /* the panel body pads 0.8rem; stick to its edge */
		z-index: 1;
		padding: 0.5rem 0;
		background: var(--panel-head);
		box-shadow: 0 -6px 8px -4px rgb(0 0 0 / 0.4);
	}
	.actions {
		display: flex;
		gap: 0.6rem;
	}
	.actions button {
		padding: 0 1rem;
	}
	@media (max-width: 640px) {
		.actions button {
			min-height: 44px;
		}
	}
	.small-print {
		font-size: 0.75rem;
	}
</style>
