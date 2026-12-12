// The title and closing cards, drawn as HTML and saved as 1920 x 1080 JPEG stills.

const style = `
	html, body { margin: 0; width: 1920px; height: 1080px; overflow: hidden; }
	body { background: radial-gradient(circle at 50% 38%, #24313f 0%, #111820 62%, #0a0e13 100%);
		color: #eef2f6; font-family: "Segoe UI", system-ui, sans-serif; display: flex; flex-direction: column;
		align-items: center; justify-content: center; text-align: center; }
	h1 { font: 700 132px/1.05 Georgia, "Times New Roman", serif; margin: 0 0 18px; letter-spacing: 1px; color: #f6e7c1; }
	.sub { font-size: 46px; color: #d5dde6; margin: 0 0 56px; }
	.rule { width: 520px; height: 3px; background: linear-gradient(90deg, transparent, #c9a45c, transparent); margin: 0 0 48px; }
	.meta { font-size: 36px; color: #b7c3cf; margin: 8px 0; }
	.meta b { color: #eef2f6; font-weight: 600; }
	ul { list-style: none; padding: 0; margin: 0 0 44px; font-size: 38px; line-height: 1.6; color: #d5dde6; }
	ul b { color: #f6e7c1; font-weight: 600; }
	.link { font: 600 40px/1.5 Consolas, "Cascadia Mono", monospace; color: #9fd3ff; margin: 6px 0; }
	.small { font-size: 28px; color: #8e9aa6; margin-top: 40px; }
`;

const page = (body) =>
	`<!doctype html><html><head><meta charset="utf-8"><style>${style}</style></head><body>${body}</body></html>`;

export const titleCard = page(`
	<h1>Tome &amp; Tile</h1>
	<p class="sub">An open-source virtual tabletop for D&amp;D 5e</p>
	<div class="rule"></div>
	<p class="meta">Team: <b>Henry</b>, <b>John</b>, <b>Adrian</b></p>
	<p class="meta">TCSS 490 moonshot &middot; demo video</p>
`);

export const closingCard = page(`
	<h1 style="font-size:96px">Tome &amp; Tile</h1>
	<div class="rule"></div>
	<ul>
		<li><b>Server:</b> Rust (axum), holds the rules and rolls every die</li>
		<li><b>Map:</b> Rust compiled to WebAssembly, drawn with WebGPU or WebGL2</li>
		<li><b>Web app:</b> SvelteKit &middot; <b>Contracts:</b> protobuf</li>
	</ul>
	<p class="meta">Self-hosted at</p>
	<p class="link">tt.creaturecauldron.com</p>
	<p class="link">github.com/Henry-theBinaryBuddies/TomeAndTile</p>
	<p class="small">Recorded on a local server with development sign-in. AGPL-3.0.</p>
`);
