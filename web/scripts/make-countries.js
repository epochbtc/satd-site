// Write the countries page's two data files from published sources. Run by
// hand when a source changes, not by the build; its output is committed.
//
//   node scripts/make-countries.js <world-atlas>/countries-110m.json \
//        <i18n-iso-countries>/codes.json
//
// - src/lib/countries.json: each ISO 3166-1 alpha-2 code and its English
//   name, from the ICU data Node ships (CLDR, Unicode licence). The
//   gateway reads the same file, so a page reads the same with script off.
// - static/world-110m.json: one SVG path per country, drawn from Natural
//   Earth's 1:110m countries (public domain) as world-atlas 2.0.2 (ISC)
//   redistributes them, in an equirectangular projection with Antarctica
//   cut off, simplified, and keyed by alpha-2 code; the few shapes without
//   a code (Kosovo, Somaliland, N. Cyprus) are drawn and never shaded.

import { readFileSync, writeFileSync } from 'node:fs';

const [atlasPath, codesPath] = process.argv.slice(2);
if (!atlasPath || !codesPath) {
	console.error('usage: make-countries.js <countries-110m.json> <codes.json>');
	process.exit(2);
}
const topo = JSON.parse(readFileSync(atlasPath, 'utf8'));
const codes = JSON.parse(readFileSync(codesPath, 'utf8'));

// Names.
const display = new Intl.DisplayNames(['en'], { type: 'region', fallback: 'none' });
/** @type {Record<string, string>} */
const names = {};
/** @type {Record<string, string>} */
const byNumeric = {};
for (const [alpha2, , numeric] of codes) {
	const name = display.of(alpha2);
	if (name && name !== alpha2) names[alpha2] = name;
	byNumeric[numeric] = alpha2;
}
const sorted = Object.fromEntries(Object.entries(names).sort(([a], [b]) => a.localeCompare(b)));
writeFileSync('src/lib/countries.json', JSON.stringify(sorted, null, '\t') + '\n');

// Shapes.
const TOP = 84;
const BOTTOM = -58;
const [sx, sy] = topo.transform.scale;
const [tx, ty] = topo.transform.translate;
/** The arcs, decoded from their deltas into longitude and latitude. */
const arcs = topo.arcs.map((/** @type {number[][]} */ arc) => {
	let x = 0;
	let y = 0;
	return arc.map(([dx, dy]) => {
		x += dx;
		y += dy;
		return [x * sx + tx, y * sy + ty];
	});
});
/** @param {number[]} indices */
function ring(indices) {
	/** @type {number[][]} */
	const points = [];
	for (const i of indices) {
		const arc = i < 0 ? arcs[~i].slice().reverse() : arcs[i];
		points.push(...(points.length ? arc.slice(1) : arc));
	}
	return points;
}
const round = (/** @type {number} */ v) => Math.round(v * 10) / 10;
/**
 * A ring as an SVG subpath in relative steps, dropping points closer than
 * half a degree to the last one kept: at the page's width a degree is
 * about two pixels.
 */
function subpath(/** @type {number[][]} */ points) {
	/** @type {number[][]} */
	const kept = [];
	// A shape that crosses the antimeridian (Russia, Fiji) would otherwise
	// draw a line across the whole map: each point's longitude is kept
	// within half a turn of the one before, and what falls past the map's
	// edge is clipped there.
	let prev = points[0]?.[0] ?? 0;
	for (let [lon, lat] of points) {
		while (lon - prev > 180) lon -= 360;
		while (prev - lon > 180) lon += 360;
		prev = lon;
		const p = [round(lon + 180), round(TOP - Math.max(BOTTOM, Math.min(TOP, lat)))];
		const last = kept[kept.length - 1];
		if (last && Math.hypot(p[0] - last[0], p[1] - last[1]) < 0.5) continue;
		kept.push(p);
	}
	if (kept.length < 3) return '';
	const [x0, y0] = kept[0];
	let steps = '';
	for (let i = 1; i < kept.length; i++) {
		const dx = round(kept[i][0] - kept[i - 1][0]);
		const dy = round(kept[i][1] - kept[i - 1][1]);
		steps += `${dx}${dy < 0 ? '' : ' '}${dy} `;
	}
	return `M${x0} ${y0}l${steps.trim().replace(/ -/g, '-')}z`;
}
/** @type {{ c: string | null, d: string }[]} */
const shapes = [];
for (const g of topo.objects.countries.geometries) {
	const code = g.id ? (byNumeric[g.id] ?? null) : null;
	if (code === 'AQ') continue;
	const polygons = g.type === 'Polygon' ? [g.arcs] : g.type === 'MultiPolygon' ? g.arcs : [];
	const d = polygons
		.flatMap((/** @type {number[][]} */ rings) => rings.map((r) => subpath(ring(r))))
		.join('');
	if (d) shapes.push({ c: code, d });
}
shapes.sort((a, b) => (a.c ?? '~').localeCompare(b.c ?? '~'));
const out = {
	source:
		'Natural Earth 1:110m countries (public domain), as world-atlas 2.0.2 (ISC) redistributes them; simplified',
	viewBox: `0 0 360 ${TOP - BOTTOM}`,
	shapes
};
writeFileSync('static/world-110m.json', JSON.stringify(out) + '\n');
console.log(`${Object.keys(sorted).length} names, ${shapes.length} shapes`);
