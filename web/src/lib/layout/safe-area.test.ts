import { describe, expect, it } from 'vitest';

// Plain-text checks of the CSS and HTML rules the phone pass (#113) depends on. A browser test
// cannot give a desktop browser a home bar, so these keep the rules from being undone.
// The project has no Node type definitions, and vitest blanks out imported CSS, so the files are
// read from disk. The module names sit in variables so the type checker does not look for them.
const fsName = 'node:fs';
const urlName = 'node:url';
const { readFileSync } = await import(/* @vite-ignore */ fsName);
const { fileURLToPath } = await import(/* @vite-ignore */ urlName);
const read = (rel: string): string => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), 'utf8');
const css = read('../../app.css');
const html = read('../../app.html');

describe('safe areas on a phone with a home bar or a notch', () => {
	it('asks the page to extend under the bars, or env(safe-area-inset-*) is always 0 on iOS', () => {
		expect(html).toMatch(/<meta name="viewport"[^>]*viewport-fit=cover/);
	});

	it('reads the insets once, with a 0 fallback', () => {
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
});

describe('the 44 px touch rule', () => {
	it('applies to a phone-width window only, not to every touch screen', () => {
		expect(css).toMatch(/@media \(max-width: 640px\) \{\s*:root \{\s*--control: 2\.95rem/);
		expect(css).not.toMatch(/@media \(max-width: 640px\), \(pointer: coarse\)/);
	});
});
