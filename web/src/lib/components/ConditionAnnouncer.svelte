<script lang="ts">
	import { getGameClient } from '../net';
	import { conditionChanges } from '../conditions';

	// One spoken line when a token's conditions change, whether or not an encounter is running
	// and whichever panels are open. This is mounted by the shell and is never removed. The
	// first state after joining is not announced.
	const { state: panelState } = getGameClient();

	let announcement = $state('');
	let seen: typeof $panelState.tokens | null = null;
	$effect(() => {
		const now = $panelState.tokens;
		if (seen && seen !== now) {
			const said = conditionChanges(seen, now);
			if (said.length > 0) announcement = said.join('. ');
		}
		seen = now;
	});
</script>

<p class="sr-only" aria-live="polite" aria-atomic="true">{announcement}</p>
