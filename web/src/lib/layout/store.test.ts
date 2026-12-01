import { get } from 'svelte/store';
import { describe, expect, it } from 'vitest';
import { defaultLayout } from './model';
import { LAYOUT_STORAGE_KEY, createLayoutStore } from './store';

const vp = { width: 1000, height: 700 };

function fakeStorage(initial?: string) {
	const data = new Map<string, string>();
	if (initial !== undefined) data.set(LAYOUT_STORAGE_KEY, initial);
	return {
		data,
		getItem: (k: string) => data.get(k) ?? null,
		setItem: (k: string, v: string) => void data.set(k, v),
		removeItem: (k: string) => void data.delete(k)
	};
}

describe('layout store', () => {
	it('saves under a new key, so a layout from before the sizes existed is not used', () => {
		expect(LAYOUT_STORAGE_KEY).toBe('tt:layout:v2');
		const storage = fakeStorage();
		storage.data.set('tt:layout:v1', JSON.stringify({ panels: { chat: { placement: 'bottom' } } }));
		expect(get(createLayoutStore(storage)).panels.chat.placement).toBe('right');
	});

	it('removes the old v1 entry, and works with a storage that cannot remove', () => {
		const storage = fakeStorage();
		storage.data.set('tt:layout:v1', '{}');
		createLayoutStore(storage);
		expect(storage.data.has('tt:layout:v1')).toBe(false);
		const plain = {
			getItem: (k: string) => storage.data.get(k) ?? null,
			setItem: (k: string, v: string) => void storage.data.set(k, v)
		};
		expect(() => createLayoutStore(plain)).not.toThrow();
		const throwing = {
			...fakeStorage(),
			removeItem: () => {
				throw new Error('blocked');
			}
		};
		expect(get(createLayoutStore(throwing)).panels.chat.placement).toBe('right');
	});

	it('re-clamps a dock size saved on a bigger screen when the window is measured', () => {
		const storage = fakeStorage(JSON.stringify({ panels: {}, docks: { left: 1044 } }));
		const store = createLayoutStore(storage);
		const small = { width: 1280, height: 720 };
		expect(get(store).docks.left).toBe(1044);
		store.clamp(small);
		expect(get(store).docks.left + get(store).docks.right).toBeLessThanOrEqual(
			Math.floor(small.width * 0.7)
		);
		// The clamped size is what is saved from then on.
		expect(get(createLayoutStore(storage)).docks.left).toBe(get(store).docks.left);
	});

	it('counts a divider drag from where it began, so going past a limit and back stays in step', () => {
		const store = createLayoutStore(fakeStorage());
		const base = get(store);
		const share = (delta: number) => {
			store.resizePanelsFrom(base, 'right', 'video', delta, 600);
			return get(store).panels.video.share;
		};
		const atLimit = share(10_000);
		expect(share(20_000)).toBe(atLimit);
		// Coming back a little from far past the limit does not move it: the pointer is still past.
		expect(share(15_000)).toBe(atLimit);
		// Back where the divider began, the shares are the starting shares.
		expect(share(0)).toBe(base.panels.video.share);
		expect(get(store).panels.chat.share).toBe(base.panels.chat.share);
	});

	it('remembers sizes across a reload, and Reset layout brings back the default', () => {
		const storage = fakeStorage();
		const a = createLayoutStore(storage);
		a.setDockSize('left', 360, vp);
		a.resizePanels('right', 'video', 40, 600);
		const b = createLayoutStore(storage);
		expect(get(b).docks.left).toBe(360);
		expect(get(b).panels.video.share).not.toBe(defaultLayout().panels.video.share);
		b.reset();
		expect(get(b)).toEqual(defaultLayout());
		expect(get(createLayoutStore(storage))).toEqual(defaultLayout());
	});

	it('starts from the defaults when nothing is saved', () => {
		const store = createLayoutStore(fakeStorage());
		expect(get(store).panels.chat.placement).toBe('right');
	});

	it('saves every change and restores it in a new store', () => {
		const storage = fakeStorage();
		const a = createLayoutStore(storage);
		a.dock('chat', 'left');
		a.toggleCollapsed('video');
		a.setPlacement('tools', 'floating', vp);
		const b = createLayoutStore(storage);
		expect(get(b).panels.chat.placement).toBe('left');
		expect(get(b).panels.video.collapsed).toBe(true);
		expect(get(b).panels.tools.placement).toBe('floating');
	});

	it('ignores corrupt saved data', () => {
		const store = createLayoutStore(fakeStorage('{not json'));
		expect(get(store).panels.sheet.placement).toBe('left');
	});

	it('survives a storage that throws', () => {
		const broken = {
			getItem: () => {
				throw new Error('blocked');
			},
			setItem: () => {
				throw new Error('full');
			}
		};
		const store = createLayoutStore(broken);
		expect(() => store.toggleCollapsed('chat')).not.toThrow();
		expect(get(store).panels.chat.collapsed).toBe(true);
	});

	it('reset restores the defaults', () => {
		const store = createLayoutStore(fakeStorage());
		store.dock('chat', 'left');
		store.reset();
		expect(get(store).panels.chat.placement).toBe('right');
	});
});
