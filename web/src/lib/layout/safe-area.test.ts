import { describe, expect, it } from 'vitest';

// Plain-text checks of the CSS and HTML rules the phone pass (#113) depends on. A browser test
// cannot give a desktop browser a home bar, so these keep the rules from being undone.
// The project has no Node type definitions, and vitest blanks out imported CSS, so the files are
// read from disk. The module names sit in variables so the type checker does not look for them.
const fsName = 'node:fs';
const urlName = 'node:url';
const { readFileSync, readdirSync } = await import(/* @vite-ignore */ fsName);
const { fileURLToPath } = await import(/* @vite-ignore */ urlName);
const read = (rel: string): string => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), 'utf8');
const componentsDir = fileURLToPath(new URL('../components/', import.meta.url));
const css = read('../../app.css');
const html = read('../../app.html');

describe('safe areas on a phone with a home bar or a notch', () => {
	it('asks the page to extend under the bars, or env(safe-area-inset-*) is always 0 on iOS', () => {
		expect(html).toMatch(/<meta name="viewport"[^>]*viewport-fit=cover/);
	});

	it('reads the insets once, with a 0 fallback', () => {
		expect(css).toContain('--safe-top: env(safe-area-inset-top, 0px);');
		expect(css).toContain('--safe-bottom: env(safe-area-inset-bottom, 0px);');
		expect(css).toContain('--safe-left: env(safe-area-inset-left, 0px);');
		expect(css).toContain('--safe-right: env(safe-area-inset-right, 0px);');
	});

	it('makes the tab bar as tall as its buttons plus the strip under them', () => {
		const tabs = css.slice(css.indexOf('.phone-tabs {'));
		expect(tabs.slice(0, tabs.indexOf('}'))).toContain('height: calc(var(--tabs-h) + var(--safe-bottom));');
	});

	it('lifts the open sheet by the bar and the strip', () => {
		const sheet = css.slice(css.indexOf('.phone-sheet {'));
		expect(sheet.slice(0, sheet.indexOf('}'))).toContain('bottom: calc(var(--tabs-h) + var(--safe-bottom));');
	});

	// The phone turn strip starts one control below the layout menu, so it never covers Reset layout
	// or How to play (#172). Both read the same top inset, so they move together under a notch.
	it('keeps the phone turn strip below the layout menu', () => {
		const block = (text: string, selector: string): string => {
			const from = text.slice(text.indexOf(`${selector} {`));
			return from.slice(0, from.indexOf('}'));
		};
		const top = (text: string): string => text.match(/\btop: ([^;]+);/)?.[1] ?? '';
		const strip = top(block(read('../components/TurnBanner.svelte'), '.turn-region.screen'));
		expect(strip).toContain('var(--control)');
		expect(strip).toContain('var(--safe-top)');
		const menu = top(block(read('../components/LayoutMenu.svelte'), '.layout-menu.phone'));
		expect(menu).toContain('var(--safe-top');
	});
});

describe('the 44 px touch rule', () => {
	it('applies to a phone-width window only, not to every touch screen', () => {
		expect(css).toMatch(/@media \(max-width: 640px\) \{\s*:root \{\s*--control: 2\.95rem/);
		expect(css).not.toMatch(/@media \(max-width: 640px\), \(pointer: coarse\)/);
	});

	it('is not made bigger for a touch screen of any width either', () => {
		expect(css).not.toContain('pointer: coarse');
	});

	// A hard-coded 44 px in a panel's own CSS would also make that control tall on a desktop.
	const files: string[] = readdirSync(componentsDir).filter((f: string) => f.endsWith('.svelte'));

	/** Lines that set `min-height: 44px` outside a phone-width media query. */
	function loose(text: string): string[] {
		const out: string[] = [];
		const stack: boolean[] = []; // true for each open block that is a phone media query
		let pending = false;
		for (const line of text.split('\n')) {
			const open = (line.match(/\{/g) ?? []).length;
			const close = (line.match(/\}/g) ?? []).length;
			if (/@media \(max-width: 640px\)/.test(line)) pending = true;
			if (/min-height: 44px/.test(line) && !stack.includes(true)) out.push(line.trim());
			for (let i = 0; i < open; i++) {
				stack.push(pending);
				pending = false;
			}
			for (let i = 0; i < close; i++) stack.pop();
		}
		return out;
	}

	it('is not hard-coded in any panel outside a phone-width media query', () => {
		for (const f of files) {
			expect(loose(read(`../components/${f}`)), f).toEqual([]);
		}
	});

	it('notices a loose rule (the check itself works)', () => {
		expect(loose('.a {\n\tmin-height: 44px;\n}')).toEqual(['min-height: 44px;']);
		expect(loose('@media (max-width: 640px) {\n\t.a {\n\t\tmin-height: 44px;\n\t}\n}')).toEqual([]);
	});
});
