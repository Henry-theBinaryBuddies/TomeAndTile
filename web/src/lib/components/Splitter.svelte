<script lang="ts">
	// A divider you can drag with the mouse, a pen or a finger, or move with the arrow keys.
	// It knows nothing about docks. A drag reports `ondrag(total)`: how far the pointer is from where
	// the drag began, in px (positive is right or down). Reporting the total, not each step, means a
	// divider held at a limit does not lose the pointer: going back past the limit starts moving it
	// again only when the pointer is back where the divider is. The arrow keys report `onnudge(delta)`.
	// It is a focusable separator, so it works without a mouse.
	let {
		orientation,
		label,
		value,
		min,
		max,
		valueText,
		controls,
		onstart,
		ondrag,
		onnudge
	}: {
		/** `vertical` is a vertical line (it moves left and right); `horizontal` moves up and down. */
		orientation: 'vertical' | 'horizontal';
		label: string;
		value: number;
		min?: number;
		max?: number;
		valueText?: string;
		/** The ids of the elements this divider resizes (aria-controls). */
		controls?: string;
		/** A drag is about to begin: take note of what it will change. */
		onstart?: () => void;
		ondrag: (total: number) => void;
		onnudge: (delta: number) => void;
	} = $props();

	let origin: number | null = null;
	const at = (e: PointerEvent) => (orientation === 'vertical' ? e.clientX : e.clientY);

	function down(e: PointerEvent) {
		if (e.pointerType === 'mouse' && e.button !== 0) return;
		e.preventDefault();
		(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
		origin = at(e);
		onstart?.();
	}
	function move(e: PointerEvent) {
		if (origin === null) return;
		ondrag(at(e) - origin);
	}
	function up() {
		origin = null;
	}

	// 16 px a press, or 64 px with Shift. Left and Up are negative, Right and Down positive.
	function key(e: KeyboardEvent) {
		const back = orientation === 'vertical' ? 'ArrowLeft' : 'ArrowUp';
		const forward = orientation === 'vertical' ? 'ArrowRight' : 'ArrowDown';
		if (e.key !== back && e.key !== forward) return;
		e.preventDefault();
		onnudge((e.key === back ? -1 : 1) * (e.shiftKey ? 64 : 16));
	}
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
	class="splitter {orientation}"
	role="separator"
	tabindex="0"
	aria-orientation={orientation}
	aria-label={label}
	aria-valuenow={Math.round(value)}
	aria-valuemin={min}
	aria-valuemax={max}
	aria-valuetext={valueText}
	aria-controls={controls}
	title="Drag, or use the arrow keys. Hold Shift to move faster."
	onpointerdown={down}
	onpointermove={move}
	onpointerup={up}
	onpointercancel={up}
	onkeydown={key}
>
	<span class="line" aria-hidden="true"></span>
</div>

<style>
	.splitter {
		position: relative;
		flex: 0 0 auto;
		display: flex;
		align-items: center;
		justify-content: center;
		touch-action: none;
		user-select: none;
		pointer-events: auto;
		z-index: 5;
	}
	.splitter.vertical {
		width: 8px;
		cursor: col-resize;
	}
	.splitter.horizontal {
		height: 8px;
		cursor: row-resize;
	}
	.line {
		display: block;
		background: var(--border);
		border-radius: 2px;
	}
	.vertical .line {
		width: 2px;
		height: 100%;
	}
	.horizontal .line {
		height: 2px;
		width: 100%;
	}
	.splitter:hover .line,
	.splitter:focus-visible .line {
		background: var(--accent);
	}
	/* The ring, not only the colour, shows which divider has focus. */
	.splitter:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: -2px;
	}
</style>
