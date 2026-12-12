// Finds ffmpeg and ffprobe: the FFMPEG (and optionally FFPROBE) environment variables first, then
// the PATH. Install on Windows with `winget install Gyan.FFmpeg`, on macOS `brew install ffmpeg`,
// on Debian or Ubuntu `sudo apt install ffmpeg`.
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import path from 'node:path';

function works(cmd) {
	const r = spawnSync(cmd, ['-version'], { stdio: 'ignore' });
	return !r.error && r.status === 0;
}

function resolve(envName, name, besides) {
	const fromEnv = process.env[envName];
	if (fromEnv) {
		if (!works(fromEnv)) throw new Error(`${envName} is set but ${fromEnv} does not run`);
		return fromEnv;
	}
	if (besides) {
		const exe = path.join(path.dirname(besides), name + (process.platform === 'win32' ? '.exe' : ''));
		if (existsSync(exe) && works(exe)) return exe;
	}
	if (works(name)) return name;
	return null;
}

export function findFfmpeg() {
	const ffmpeg = resolve('FFMPEG', 'ffmpeg');
	if (!ffmpeg) {
		throw new Error(
			'ffmpeg was not found. Install it (Windows: winget install Gyan.FFmpeg; macOS: brew install ffmpeg; ' +
				'Linux: apt install ffmpeg), open a new terminal, or set FFMPEG to the full path of ffmpeg.'
		);
	}
	const ffprobe = resolve('FFPROBE', 'ffprobe', ffmpeg.includes(path.sep) || ffmpeg.includes('/') ? ffmpeg : null);
	if (!ffprobe) throw new Error('ffprobe was not found next to ffmpeg or on the PATH; set FFPROBE to its full path.');
	return { ffmpeg, ffprobe };
}

export function run(cmd, args, opts = {}) {
	const r = spawnSync(cmd, args, { stdio: ['ignore', 'inherit', 'inherit'], ...opts });
	if (r.error) throw r.error;
	if (r.status !== 0) throw new Error(`${path.basename(cmd)} failed with code ${r.status}`);
	return r;
}

/** The first video stream's codec, size, pixel format, colour tags and frame rate, and the length. */
export function probeVideo(ffprobe, file) {
	const r = spawnSync(
		ffprobe,
		[
			'-v',
			'error',
			'-select_streams',
			'v:0',
			'-show_entries',
			'stream=codec_name,width,height,pix_fmt,color_range,color_space,r_frame_rate:format=duration',
			'-of',
			'json',
			file
		],
		{ encoding: 'utf8' }
	);
	if (r.status !== 0) throw new Error(`ffprobe could not read ${file}`);
	const { streams = [], format = {} } = JSON.parse(r.stdout);
	const v = streams[0] ?? {};
	return {
		codec: v.codec_name,
		width: v.width,
		height: v.height,
		pixFmt: v.pix_fmt,
		colorRange: v.color_range,
		colorSpace: v.color_space,
		fps: v.r_frame_rate,
		duration: Number(format.duration)
	};
}
