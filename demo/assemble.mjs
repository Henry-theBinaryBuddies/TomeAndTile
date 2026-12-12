// Turns a recording (frames, scene marks, cards) into the final video: drops everything before the
// first caption and inside cut marks, speeds up marked parts, adds the title and closing cards,
// burns in the captions, and checks the length with ffprobe.
import { copyFileSync, linkSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { findFfmpeg, probeDuration, run } from './lib/ffmpeg.mjs';

export const TITLE_SECONDS = 5;
export const CLOSING_SECONDS = 5;
export const MIN_SECONDS = 60;
export const MAX_SECONDS = 120;
const TAIL_SECONDS = 0.4; // keep a moment after the last action
const FPS = 30;

/** Kept stretches of the recording as [from, to, rate], in capture seconds. */
export function keptSegments(marks) {
	const sorted = [...marks].sort((a, b) => a.t - b.t);
	const first = sorted.find((m) => m.type === 'scene');
	const end = sorted.find((m) => m.type === 'end');
	if (!first || !end) throw new Error('the recording has no scenes or did not finish');
	const segments = [];
	let from = first.t;
	let keep = true;
	let rate = 1;
	for (const m of sorted) {
		if (m.t < first.t || m.type === 'scene') continue;
		if (m.type === 'end') break;
		if (keep && m.t > from) segments.push([from, m.t, rate]);
		if (m.type === 'cut') keep = false;
		if (m.type === 'keep') keep = true;
		if (m.type === 'speed') rate = m.rate;
		from = m.t;
	}
	if (keep) segments.push([from, end.t + TAIL_SECONDS, rate]);
	return segments;
}

/** Output seconds (after the title card) that the capture stretch [a, b) takes up. */
function outLength(segments, a, b) {
	let total = 0;
	for (const [s, e, rate] of segments) {
		const lo = Math.max(a, s);
		const hi = Math.min(b, e);
		if (hi > lo) total += (hi - lo) / rate;
	}
	return total;
}

/** The capture time shown at `out` seconds into the kept recording (the inverse of outLength). */
function captureTime(segments, out) {
	let left = out;
	for (const [s, e, rate] of segments) {
		const len = (e - s) / rate;
		if (left <= len) return s + left * rate;
		left -= len;
	}
	return segments[segments.length - 1][1];
}

function assTime(sec) {
	const cs = Math.round(sec * 100);
	const h = Math.floor(cs / 360000);
	const m = Math.floor((cs % 360000) / 6000);
	const s = Math.floor((cs % 6000) / 100);
	const c = cs % 100;
	return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}.${String(c).padStart(2, '0')}`;
}

/** Captions in the band under the two views (y 908 to 1080 of the 1920 x 1080 picture). */
export function captionsAss(captions) {
	const lines = [
		'[Script Info]',
		'ScriptType: v4.00+',
		'PlayResX: 1920',
		'PlayResY: 1080',
		'WrapStyle: 2',
		'ScaledBorderAndShadow: yes',
		'',
		'[V4+ Styles]',
		'Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding',
		'Style: Caption,Segoe UI,42,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,0,5,40,40,0,1',
		'',
		'[Events]',
		'Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text'
	];
	for (const c of captions) {
		const text = c.text.replace(/[{}\\]/g, '').replace(/\n/g, '\\N');
		lines.push(`Dialogue: 0,${assTime(c.start)},${assTime(c.end)},Caption,,0,0,0,,{\\pos(960,994)}${text}`);
	}
	return lines.join('\n') + '\n';
}

export function assemble({ work, out }) {
	const { ffmpeg, ffprobe } = findFfmpeg();
	const { frames, marks } = JSON.parse(readFileSync(path.join(work, 'timeline.json'), 'utf8'));
	if (frames.length === 0) throw new Error('the recording has no frames');
	const segments = keptSegments(marks);
	const start = segments[0][0];
	const stop = segments[segments.length - 1][1];
	const body = outLength(segments, start, stop);
	const total = TITLE_SECONDS + body + CLOSING_SECONDS;
	console.log(`[assemble] recording ${(stop - start).toFixed(1)} s, kept ${body.toFixed(1)} s, video ${total.toFixed(1)} s`);
	if (total < MIN_SECONDS || total > MAX_SECONDS) {
		throw new Error(`the video would be ${total.toFixed(1)} s, outside ${MIN_SECONDS}-${MAX_SECONDS} s: adjust the waits in scenes.mjs`);
	}

	// A constant 30 fps picture sequence: for each output frame, the last captured frame painted at
	// or before that moment (hard links, so nothing is copied), with the cards before and after.
	const seq = path.join(work, 'seq');
	rmSync(seq, { recursive: true, force: true });
	mkdirSync(seq);
	const count = Math.round(total * FPS);
	const titleEnd = TITLE_SECONDS;
	const bodyEnd = TITLE_SECONDS + body;
	let f = 0;
	for (let k = 0; k < count; k++) {
		const at = (k + 0.5) / FPS;
		let source;
		if (at < titleEnd) source = path.join(work, 'title.jpg');
		else if (at >= bodyEnd) source = path.join(work, 'closing.jpg');
		else {
			const t = captureTime(segments, at - TITLE_SECONDS);
			while (f + 1 < frames.length && frames[f + 1].t <= t) f++;
			source = path.join(work, 'frames', frames[f].file);
		}
		const target = path.join(seq, `${String(k).padStart(6, '0')}.jpg`);
		try {
			linkSync(source, target);
		} catch {
			copyFileSync(source, target);
		}
	}
	console.log(`[assemble] ${count} frames at ${FPS} fps`);

	// Captions: each scene's words from its start until the next scene starts.
	const scenes = marks.filter((m) => m.type === 'scene').sort((a, b) => a.t - b.t);
	const captions = scenes.map((m, i) => {
		const next = i + 1 < scenes.length ? scenes[i + 1].t : stop;
		return {
			start: TITLE_SECONDS + outLength(segments, start, m.t),
			end: TITLE_SECONDS + outLength(segments, start, next),
			text: m.caption
		};
	});
	writeFileSync(path.join(work, 'captions.ass'), captionsAss(captions));
	writeFileSync(path.join(work, 'captions.json'), JSON.stringify(captions, null, 1));

	run(
		ffmpeg,
		[
			'-y',
			'-hide_banner',
			'-loglevel',
			'error',
			'-framerate',
			String(FPS),
			'-i',
			'seq/%06d.jpg',
			'-vf',
			'scale=1920:1080,subtitles=captions.ass,format=yuv420p',
			'-r',
			String(FPS),
			'-c:v',
			'libx264',
			'-preset',
			'medium',
			'-crf',
			'23',
			'-pix_fmt',
			'yuv420p',
			'-movflags',
			'+faststart',
			'-an',
			out
		],
		{ cwd: work }
	);

	const duration = probeDuration(ffprobe, out);
	console.log(`[assemble] ${out}: ${duration.toFixed(2)} s`);
	if (!(duration >= MIN_SECONDS && duration <= MAX_SECONDS)) {
		throw new Error(`the video is ${duration.toFixed(2)} s long, outside ${MIN_SECONDS}-${MAX_SECONDS} s`);
	}
	return duration;
}
