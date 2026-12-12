// The recording page: two views of the same table side by side, GM on the left and a player on
// the right, each a same-origin iframe of the real web app. Playwright serves this page itself (a
// routed URL on the web app's origin), so nothing is added to web/.

export const FRAME = { width: 1200, height: 1080 }; // each view's own CSS size
export const SCALE = 0.8; // shown at 960 x 864
export const LABEL_H = 44; // label strip above the views
export const SHOWN = { width: FRAME.width * SCALE, height: FRAME.height * SCALE };
export const CAPTION_TOP = LABEL_H + SHOWN.height; // 908: captions go below this line

export function harnessHtml(left, right) {
	const view = (id, x, label, src) => `
	<div class="label" style="left:${x}px">${label}</div>
	<iframe id="${id}" src="${src}" style="left:${x}px" allow="autoplay"></iframe>`;
	return `<!doctype html>
<html><head><meta charset="utf-8"><title>Tome &amp; Tile demo</title>
<style>
	html, body { margin: 0; width: 1920px; height: 1080px; overflow: hidden; background: #101418; }
	.label { position: absolute; top: 0; width: ${SHOWN.width}px; height: ${LABEL_H}px; line-height: ${LABEL_H}px;
		text-align: center; font: 600 22px/44px "Segoe UI", system-ui, sans-serif; color: #e8edf2;
		background: #1b232c; border-bottom: 2px solid #2f3b47; box-sizing: border-box; }
	iframe { position: absolute; top: ${LABEL_H}px; width: ${FRAME.width}px; height: ${FRAME.height}px; border: 0;
		transform: scale(${SCALE}); transform-origin: 0 0; background: #000; }
	.divider { position: absolute; left: ${SHOWN.width - 1}px; top: 0; width: 2px; height: ${CAPTION_TOP}px; background: #2f3b47; z-index: 2; }
	#band { position: absolute; left: 0; top: ${CAPTION_TOP}px; width: 1920px; height: ${1080 - CAPTION_TOP}px; background: #0b0e12; }
	/* A pointer drawn over both views, moved by the script with the real mouse, so the viewer can
	   see where each click and drag happens (a headless browser draws no cursor of its own). */
	#cursor { position: absolute; left: -100px; top: -100px; width: 28px; height: 28px; z-index: 10; pointer-events: none;
		transition: none; filter: drop-shadow(0 1px 2px rgba(0,0,0,.8)); }
	#cursor .ring { position: absolute; left: -16px; top: -16px; width: 32px; height: 32px; border-radius: 50%;
		border: 3px solid #ffd54a; opacity: 0; transform: scale(.4); transition: opacity .15s, transform .15s; }
	#cursor.down .ring { opacity: 1; transform: scale(1); }
</style></head>
<body>
	${view('left', 0, left.label, left.src)}
	${view('right', SHOWN.width, right.label, right.src)}
	<div class="divider"></div>
	<div id="band"></div>
	<div id="cursor"><div class="ring"></div><svg width="28" height="28" viewBox="0 0 28 28"><path d="M2 2 L2 22 L8 16.5 L12 25 L15.5 23.5 L11.5 15 L19 15 Z" fill="#fff" stroke="#111" stroke-width="1.6" stroke-linejoin="round"/></svg></div>
	<script>
		const cursor = document.getElementById('cursor');
		window.__cursor = (x, y, down) => {
			cursor.style.left = x + 'px';
			cursor.style.top = y + 'px';
			if (down !== undefined) cursor.classList.toggle('down', down);
		};
	</script>
</body></html>`;
}
