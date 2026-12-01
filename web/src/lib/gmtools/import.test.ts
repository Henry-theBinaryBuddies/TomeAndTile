import { create, toBinary } from '@bufbuild/protobuf';
import { describe, expect, it, vi } from 'vitest';
import { CreatureSchema, ImportResultSchema, WarningSchema } from '@tomeandtile/contracts';
import {
	IMPORT_TIMEOUT_MS,
	MAX_IMPORT_BYTES,
	checkImportFile,
	importCreature,
	importFailureText
} from './import';

const file = (text = '{}', name = 'goblin.json') =>
	new File([text], name, { type: 'application/json' });

const reply = (over: Parameters<typeof create<typeof ImportResultSchema>>[1] = {}) =>
	toBinary(
		ImportResultSchema,
		create(ImportResultSchema, {
			creature: create(CreatureSchema, { creatureId: 'c1', name: 'Goblin' }),
			...over
		})
	);
const ok = (bytes: Uint8Array) => vi.fn(async () => new Response(bytes as unknown as BodyInit, { status: 200 })) as unknown as typeof fetch;
const fail = (status: number, body: unknown) =>
	vi.fn(async () => new Response(typeof body === 'string' ? body : JSON.stringify(body), { status })) as unknown as typeof fetch;
const options = (over: Partial<Parameters<typeof importCreature>[0]> = {}) => ({
	baseUrl: 'http://srv:8787',
	campaignId: 'camp 1',
	token: 'secret-token',
	file: file(),
	...over
});

describe('checkImportFile', () => {
	it('refuses an empty file, a big file and a file that is not .json', () => {
		expect(checkImportFile({ size: 0, name: 'a.json' })).toBe('empty_file');
		expect(checkImportFile({ size: MAX_IMPORT_BYTES + 1, name: 'a.json' })).toBe('file_too_large');
		expect(checkImportFile({ size: 10, name: 'a.txt' })).toBe('wrong_type');
	});

	it('accepts a .json file up to the limit, in any letter case', () => {
		expect(checkImportFile({ size: MAX_IMPORT_BYTES, name: 'A.JSON' })).toBeNull();
	});
});

describe('importCreature', () => {
	it('posts the raw file to the campaign imports address with the bearer token', async () => {
		const f = ok(reply());
		await importCreature(options({ fetch: f }));
		const [url, init] = (f as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [string, RequestInit];
		expect(url).toBe('http://srv:8787/campaigns/camp%201/imports');
		expect(init.method).toBe('POST');
		expect((init.headers as Record<string, string>).Authorization).toBe('Bearer secret-token');
		expect(url).not.toContain('secret-token');
	});

	it('returns the name and the importer notes on success', async () => {
		const bytes = reply({
			replaced: true,
			notes: [
				create(WarningSchema, { code: 'multiattack_text', message: 'Multiattack kept as text.' }),
				create(WarningSchema, { code: 'no_message', message: '' })
			]
		});
		const out = await importCreature(options({ fetch: ok(bytes) }));
		expect(out).toEqual({
			ok: true,
			name: 'Goblin',
			replaced: true,
			notes: ['Multiattack kept as text.', 'no_message']
		});
	});

	it('keeps markup in a note as plain text and cuts a very long one', async () => {
		const bytes = reply({
			notes: [create(WarningSchema, { code: 'x', message: `<img src=x onerror=alert(1)>${'a'.repeat(500)}` })]
		});
		const out = await importCreature(options({ fetch: ok(bytes) }));
		if (!out.ok) throw new Error('expected success');
		expect(out.notes[0].startsWith('<img src=x onerror=alert(1)>')).toBe(true);
		expect(out.notes[0].length).toBe(300);
	});

	it('reports an unnamed creature as Unknown', async () => {
		const out = await importCreature(
			options({ fetch: ok(reply({ creature: create(CreatureSchema, { name: ' ' }) })) })
		);
		expect(out).toMatchObject({ ok: true, name: 'Unknown' });
	});

	it('does not send an empty or oversized file', async () => {
		const f = ok(reply());
		expect(await importCreature(options({ fetch: f, file: file('') }))).toEqual({ ok: false, reason: 'empty_file' });
		const big = new File([new Uint8Array(MAX_IMPORT_BYTES + 1)], 'big.json');
		expect(await importCreature(options({ fetch: f, file: big }))).toEqual({ ok: false, reason: 'file_too_large' });
		expect(f).not.toHaveBeenCalled();
	});

	it('returns the server code from a JSON error', async () => {
		for (const [status, code] of [
			[400, 'bad_creature'],
			[400, 'bad_cauldron_file'],
			[400, 'wrong_app'],
			[500, 'importer_error'],
			[403, 'not_permitted'],
			[413, 'file_too_large'],
			[415, 'format_not_supported_yet'],
			[503, 'busy']
		] as const) {
			const out = await importCreature(options({ fetch: fail(status, { code, message: 'x' }) }));
			// Only bad_creature and bad_cauldron_file carry the server's message: it names the field to fix.
			const withDetail = code === 'bad_creature' || code === 'bad_cauldron_file';
			expect(out).toEqual(withDetail ? { ok: false, reason: code, detail: 'x' } : { ok: false, reason: code });
		}
	});

	it('falls back to the status when the error is not usable JSON or the code looks wrong', async () => {
		expect(await importCreature(options({ fetch: fail(502, '<html>bad gateway</html>') }))).toEqual({ ok: false, reason: 'http_502' });
		expect(await importCreature(options({ fetch: fail(400, { code: '<script>', message: '' }) }))).toEqual({ ok: false, reason: 'http_400' });
	});

	it('says network when the request cannot be made, and bad_response for a bad answer', async () => {
		const down = vi.fn(async () => { throw new TypeError('down'); }) as unknown as typeof fetch;
		expect(await importCreature(options({ fetch: down }))).toEqual({ ok: false, reason: 'network' });
		expect(await importCreature(options({ fetch: ok(new Uint8Array([255, 255, 255])) }))).toEqual({ ok: false, reason: 'bad_response' });
		expect(await importCreature(options({ fetch: ok(toBinary(ImportResultSchema, create(ImportResultSchema, {}))) }))).toEqual({ ok: false, reason: 'bad_response' });
	});
});

describe('importFailureText', () => {
	it('has plain words for every code the server sends', () => {
		for (const code of ['empty_file', 'file_too_large', 'wrong_type', 'bad_creature', 'wrong_app', 'bad_cauldron_file', 'importer_error', 'format_not_supported_yet', 'too_many_creatures', 'bad_body', 'unauthorized', 'not_permitted', 'unknown_campaign', 'upload_timeout', 'busy', 'method_not_allowed', 'no_active_map', 'network', 'bad_response']) {
			const text = importFailureText(code);
			expect(text, code).not.toContain('_');
			expect(text, code).not.toMatch(/failed\. Try again\.$/);
		}
	});

	it('tells the GM to open a map when there is no active map to import into', () => {
		expect(importFailureText('no_active_map')).toMatch(/Open a map first/);
		expect(importFailureText('no_active_map')).not.toMatch(/Reload/);
	});

	it('has a fallback for an unknown code and for an unknown status', () => {
		expect(importFailureText('weird_code')).toBe('The import failed. Try again.');
		expect(importFailureText('http_418')).toMatch(/could not use that file/);
		expect(importFailureText('http_500')).toMatch(/problem/);
	});
});

describe('bad_creature names the field', () => {
	const bad = (message: unknown) => fail(400, { code: 'bad_creature', message });

	it('keeps the server message as detail, as text, cut to a safe length', async () => {
		const out = await importCreature(options({ fetch: bad('armor_class must be 0 to 40, got 99') }));
		expect(out).toEqual({ ok: false, reason: 'bad_creature', detail: 'armor_class must be 0 to 40, got 99' });
		const long = await importCreature(options({ fetch: bad('x'.repeat(1000)) }));
		expect(!long.ok && long.detail?.length).toBe(300);
	});

	it('has no detail when the message is missing, empty or not text', async () => {
		for (const message of [undefined, '', '   ', 42]) {
			expect(await importCreature(options({ fetch: bad(message) }))).toEqual({ ok: false, reason: 'bad_creature' });
		}
	});

	it('does not keep the message of any other code', async () => {
		expect(await importCreature(options({ fetch: fail(403, { code: 'not_permitted', message: 'secret words' }) }))).toEqual({
			ok: false,
			reason: 'not_permitted'
		});
	});

	it('puts the field in the words shown, and falls back to the generic text without it', () => {
		const generic = importFailureText('bad_creature');
		expect(generic).toMatch(/Check that it is a creature export/);
		// The generic sentence comes first, then the server's words.
		expect(importFailureText('bad_creature', 'armor_class must be 0 to 40')).toBe(
			`${generic} The server said: armor_class must be 0 to 40`
		);
		const cauldron = importFailureText('bad_cauldron_file');
		expect(importFailureText('bad_cauldron_file', 'name is empty')).toBe(`${cauldron} The server said: name is empty`);
		// The server's message is never shown for another code.
		expect(importFailureText('busy', 'secret words')).not.toContain('secret');
	});
});

describe('the new Creature Cauldron codes', () => {
	it('says a file of an unsupported kind or version cannot be read, and what to do', () => {
		const text = importFailureText('format_not_supported_yet');
		expect(text).toMatch(/kind or version/);
		expect(text).toMatch(/Export a monster from an up-to-date Creature Cauldron/);
		// A 415 with no usable code gets the same words.
		expect(importFailureText('http_415')).toBe(text);
		// Not the old words, which said Cauldron files were not supported at all.
		expect(text).not.toMatch(/cannot read Creature Cauldron files yet/);
	});

	it('says what to do for each one', () => {
		expect(importFailureText('wrong_app')).toMatch(/not from Creature Cauldron/);
		expect(importFailureText('importer_error')).toMatch(/problem on its side/);
		expect(importFailureText('bad_cauldron_file')).toMatch(/Export it again/);
	});

	it('mentions both size limits when a file is too large', () => {
		expect(importFailureText('file_too_large')).toMatch(/1 MiB.*256 KiB/);
	});
});

describe('stopping a send', () => {
	// A fetch that never answers until it is aborted, as a stalled upload would.
	const stalled = () =>
		vi.fn(
			(_url: string, init?: RequestInit) =>
				new Promise<Response>((_resolve, reject) => {
					init?.signal?.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')));
				})
		) as unknown as typeof fetch;

	it('has a time limit well under the server\'s own 120 seconds', () => {
		expect(IMPORT_TIMEOUT_MS).toBeLessThan(120_000);
	});

	it('stops a send that takes too long and says so', async () => {
		const out = await importCreature(options({ fetch: stalled(), timeoutMs: 20 }));
		expect(out).toEqual({ ok: false, reason: 'upload_timeout' });
	});

	it('stops when the caller aborts, and says cancelled, not network', async () => {
		const controller = new AbortController();
		const pending = importCreature(options({ fetch: stalled(), signal: controller.signal }));
		controller.abort();
		expect(await pending).toEqual({ ok: false, reason: 'cancelled' });
	});

	it('does not send at all when the caller had already aborted', async () => {
		const controller = new AbortController();
		controller.abort();
		const f = stalled();
		const out = await importCreature(options({ fetch: f, signal: controller.signal }));
		expect(out).toEqual({ ok: false, reason: 'cancelled' });
		expect(f).not.toHaveBeenCalled();
	});

	it('has words for cancelled and clears its timer when the answer comes in time', async () => {
		expect(importFailureText('cancelled')).toBe('The import was cancelled.');
		const out = await importCreature(options({ fetch: ok(reply()), timeoutMs: 20 }));
		expect(out.ok).toBe(true);
		await new Promise((r) => setTimeout(r, 40));
	});
});

describe('the Adventurer\'s Anvil fixtures', () => {
	// The five exports kept unchanged in contracts/fixtures/anvil, read as the raw bytes the
	// browser would send.
	const raw = import.meta.glob('../../../../contracts/fixtures/anvil/*.json', {
		query: '?raw',
		import: 'default',
		eager: true
	}) as Record<string, string>;
	const files = Object.entries(raw).map(([path, text]) => ({ name: path.split('/').pop()!, text }));

	it('finds all five', () => {
		expect(files).toHaveLength(5);
	});

	it('may be sent: not empty, under 1 MiB, and named .json', () => {
		for (const f of files) {
			expect(checkImportFile({ size: new Blob([f.text]).size, name: f.name }), f.name).toBeNull();
		}
	});

	it('are posted unchanged, byte for byte', async () => {
		for (const f of files) {
			const sent = ok(reply({ creature: create(CreatureSchema, { creatureId: 'c1', name: f.name }) }));
			const out = await importCreature(options({ fetch: sent, file: file(f.text, f.name) }));
			expect(out.ok, f.name).toBe(true);
			const init = (sent as unknown as ReturnType<typeof vi.fn>).mock.calls[0][1] as RequestInit;
			expect(await (init.body as Blob).text(), f.name).toBe(f.text);
		}
	});
});
