// Sends one creature file to the server (ADR 0015): a POST of the raw file bytes to
// `{server}/campaigns/{campaign_id}/imports` with the same token the socket uses, and an
// `ImportResult` in the answer. The server runs the importer and decides what is stored: the
// browser only refuses what it can tell cheaply, so an empty or huge file is never sent.
// The creature list on screen changes when the server's CreatureUpserted arrives, not from
// this answer.
import { fromBinary } from '@bufbuild/protobuf';
import { ImportResultSchema } from '@tomeandtile/contracts';

/** The server's limit (crates/server `MAX_IMPORT_BYTES`): 1 MiB. */
export const MAX_IMPORT_BYTES = 1024 * 1024;

/** Longest note shown. The server's notes are short; this only guards the page. */
const MAX_NOTE_CHARS = 300;

/** How long a send may take before it is stopped. The server stops reading a body after 120 s. */
export const IMPORT_TIMEOUT_MS = 60_000;

/** The server's own `code`, or one of `wrong_type`, `network`, `bad_response`, `http_<status>`. */
export type ImportFailure = string;

export interface ImportDone {
	ok: true;
	name: string;
	/** True when the file replaced a creature imported earlier. */
	replaced: boolean;
	/** What the importer could not map. Plain text, never HTML. */
	notes: string[];
}
export interface ImportFailed {
	ok: false;
	reason: ImportFailure;
	/**
	 * For `bad_creature` and `bad_cauldron_file` only: the server's message, which names the
	 * field that was wrong. Plain text, cut short. The server's words are shown for these two
	 * codes because it is the only way the GM can tell which field to fix.
	 */
	detail?: string;
}
export type ImportOutcome = ImportDone | ImportFailed;

/** The parts of a `File` the helper uses, so tests need no real file. */
export interface ImportFile {
	readonly size: number;
	readonly name: string;
}

export interface ImportOptions {
	/** The server's HTTP address. See `httpBaseFromSocketUrl` in `../upload`. */
	baseUrl: string;
	campaignId: string;
	token: string;
	file: ImportFile & Blob;
	/** Defaults to the browser's `fetch`. */
	fetch?: typeof fetch;
	/** Aborting this stops the send; the answer is `cancelled`. */
	signal?: AbortSignal;
	/** Defaults to `IMPORT_TIMEOUT_MS`. */
	timeoutMs?: number;
}

/** Why a file cannot be sent at all, or null if it may be tried. The server checks again. */
export function checkImportFile(file: ImportFile): ImportFailure | null {
	if (file.size === 0) return 'empty_file';
	if (file.size > MAX_IMPORT_BYTES) return 'file_too_large';
	if (!file.name.toLowerCase().endsWith('.json')) return 'wrong_type';
	return null;
}

const MESSAGES: Record<string, string> = {
	// Checked in the browser first, and sent back by the server as well.
	empty_file: 'That file is empty. Choose a creature file (.json).',
	file_too_large: 'That file is too large. A creature file must be under 1 MiB, and a Creature Cauldron file under 256 KiB.',
	wrong_type: 'Choose a creature file that ends in .json.',
	// From the server (crates/server/src/import.rs).
	bad_creature: 'The server could not use that file as a creature. Check that it is a creature export.',
	wrong_app: 'That file is not from Creature Cauldron. Export the creature from Creature Cauldron and try again.',
	bad_cauldron_file: 'The server could not read that Creature Cauldron file. Export it again and try again.',
	importer_error: 'The server could not finish the import because of a problem on its side. Tell the developers, then try again later.',
	format_not_supported_yet:
		"This Creature Cauldron file is a kind or version this server can't read yet. Export a monster from an up-to-date Creature Cauldron and try again.",
	too_many_creatures: 'This campaign has as many creatures as it can hold.',
	bad_body: 'The server could not read the file. Try again.',
	unauthorized: 'The server did not accept your sign-in. Reload the page and try again.',
	not_permitted: 'Only the GM can import creatures.',
	unknown_campaign: 'The server does not know this campaign. Reload the page and try again.',
	upload_timeout: 'The upload took too long and was stopped. Check your connection and try again.',
	cancelled: 'The import was cancelled.',
	busy: 'The server is busy with other imports. Try again in a moment.',
	method_not_allowed: 'The page and the server do not agree on how to import. Reload the page and try again.',
	// Not from the server.
	no_active_map: 'There is no active map to import into. Open a map first, then try again.',
	network: 'Could not reach the server. Check your connection and try again.',
	bad_response: 'The server answered, but not in a way this page understands. Try again.'
};

/** The codes whose server message names what was wrong, so the GM can fix the file. */
const CODES_WITH_DETAIL = ['bad_creature', 'bad_cauldron_file'];

/**
 * Plain-language text for a failure. The server's own words are added after our sentence for
 * two codes only, `bad_creature` and `bad_cauldron_file`, so the GM can see what to fix.
 */
export function importFailureText(reason: ImportFailure, detail?: string): string {
	const known = MESSAGES[reason];
	if (CODES_WITH_DETAIL.includes(reason) && detail && known) {
		return `${known} The server said: ${detail}`;
	}
	if (known) return known;
	const status = /^http_(\d{3})$/.exec(reason)?.[1];
	if (status === '401') return MESSAGES.unauthorized;
	if (status === '403') return MESSAGES.not_permitted;
	if (status === '413') return MESSAGES.file_too_large;
	if (status === '415') return MESSAGES.format_not_supported_yet;
	if (status?.startsWith('4')) return 'The server could not use that file. Choose a creature file under 1 MiB.';
	if (status) return 'The server had a problem with the import. Try again.';
	return 'The import failed. Try again.';
}

async function failureOf(response: Response): Promise<ImportFailed> {
	try {
		const body: unknown = await response.json();
		const { code, message } = (body ?? {}) as { code?: unknown; message?: unknown };
		if (typeof code === 'string' && /^[a-z_]{1,40}$/.test(code)) {
			const detail =
				CODES_WITH_DETAIL.includes(code) && typeof message === 'string'
					? message.trim().slice(0, MAX_NOTE_CHARS)
					: '';
			return detail ? { ok: false, reason: code, detail } : { ok: false, reason: code };
		}
	} catch {
		// Not JSON (a proxy's error page, say): fall through to the status.
	}
	return { ok: false, reason: `http_${response.status}` };
}

export async function importCreature(options: ImportOptions): Promise<ImportOutcome> {
	const early = checkImportFile(options.file);
	if (early) return { ok: false, reason: early };

	const doFetch = options.fetch ?? globalThis.fetch.bind(globalThis);
	const url = `${options.baseUrl}/campaigns/${encodeURIComponent(options.campaignId)}/imports`;
	// One controller for both ways of stopping: the caller's signal and the time limit.
	const controller = new AbortController();
	let timedOut = false;
	const timer = setTimeout(() => {
		timedOut = true;
		controller.abort();
	}, options.timeoutMs ?? IMPORT_TIMEOUT_MS);
	const stop = () => controller.abort();
	if (options.signal?.aborted) stop();
	else options.signal?.addEventListener('abort', stop, { once: true });

	try {
		// Already stopped: nothing is sent.
		if (controller.signal.aborted) return { ok: false, reason: 'cancelled' };
		let response: Response;
		try {
			response = await doFetch(url, {
				method: 'POST',
				headers: { Authorization: `Bearer ${options.token}`, 'Content-Type': 'application/json' },
				body: options.file,
				signal: controller.signal
			});
		} catch {
			if (timedOut) return { ok: false, reason: 'upload_timeout' };
			if (controller.signal.aborted) return { ok: false, reason: 'cancelled' };
			return { ok: false, reason: 'network' };
		}
		if (!response.ok) return await failureOf(response);

		try {
			const result = fromBinary(ImportResultSchema, new Uint8Array(await response.arrayBuffer()));
			if (!result.creature) return { ok: false, reason: 'bad_response' };
			return {
				ok: true,
				name: result.creature.name.trim() || 'Unknown',
				replaced: result.replaced,
				notes: result.notes
					.map((n) => (n.message.trim() || n.code).slice(0, MAX_NOTE_CHARS))
					.filter((t) => t !== '')
			};
		} catch {
			if (timedOut) return { ok: false, reason: 'upload_timeout' };
			if (controller.signal.aborted) return { ok: false, reason: 'cancelled' };
			return { ok: false, reason: 'bad_response' };
		}
	} finally {
		clearTimeout(timer);
		options.signal?.removeEventListener('abort', stop);
	}
}
