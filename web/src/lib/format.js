// How the site writes numbers and times. The gateway writes the same
// strings into the HTML it serves (gateway/src/page.rs); both are checked
// against format-vectors.json, so a page reads the same before and after
// its script runs.

/** @param {number} n */
export function count(n) {
	return String(Math.trunc(n)).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
}

/**
 * @param {number} n
 * @param {string} one
 * @param {string} many
 */
export function counted(n, one, many) {
	return `${count(n)} ${n === 1 ? one : many}`;
}

/** @param {number} secs */
export function duration(secs) {
	const days = Math.floor(secs / 86400);
	const hours = Math.floor((secs % 86400) / 3600);
	const minutes = Math.floor((secs % 3600) / 60);
	if (days > 0) {
		return hours > 0
			? `${counted(days, 'day', 'days')}, ${counted(hours, 'hour', 'hours')}`
			: counted(days, 'day', 'days');
	}
	if (hours > 0) {
		return minutes > 0
			? `${counted(hours, 'hour', 'hours')}, ${counted(minutes, 'minute', 'minutes')}`
			: counted(hours, 'hour', 'hours');
	}
	return minutes > 0 ? counted(minutes, 'minute', 'minutes') : 'less than a minute';
}

/**
 * `n` as a share of `total`, to a tenth of a percent, rounded half up:
 * `42.9%`. A share too small to show as a tenth is `<0.1%`, not zero.
 * @param {number} n
 * @param {number} total
 */
export function percent(n, total) {
	if (n === 0 || total === 0) return '0%';
	const tenths = Math.floor((n * 2000 + total) / (2 * total));
	return tenths === 0 ? '<0.1%' : `${Math.floor(tenths / 10)}.${tenths % 10}%`;
}

/**
 * `n`'s share of `total` as an SVG length for a bar: as `percent`, but a
 * share under a tenth of a percent is `0.1%`, so a count that is there is
 * drawn, and every value is a length.
 * @param {number} n
 * @param {number} total
 */
export function bar(n, total) {
	const p = percent(n, total);
	return p === '<0.1%' ? '0.1%' : p;
}

/**
 * A size in bytes, in decimal units to a tenth, rounded half up: `512 B`,
 * `1.2 kB`, `3.4 MB`, `1.0 GB`.
 * @param {number} bytes
 */
export function size(bytes) {
	if (bytes < 1000) return `${bytes} B`;
	/** @param {number} unit */
	const tenths = (unit) => Math.floor((bytes * 20 + unit) / (2 * unit));
	for (const [unit, name] of /** @type {const} */ ([
		[1e3, 'kB'],
		[1e6, 'MB']
	])) {
		const t = tenths(unit);
		if (t < 10000) return `${Math.floor(t / 10)}.${t % 10} ${name}`;
	}
	const t = tenths(1e9);
	return `${Math.floor(t / 10)}.${t % 10} GB`;
}

/**
 * A token bucket in words: `60 a minute, 30 at once` or `1 an hour, 1 at
 * once`.
 * @param {{ per_minute?: number, per_hour?: number, burst: number }} b
 */
export function rate(b) {
	const hourly = (b.per_hour ?? 0) > 0;
	const n = hourly ? (b.per_hour ?? 0) : (b.per_minute ?? 0);
	return `${count(n)} ${hourly ? 'an hour' : 'a minute'}, ${count(b.burst)} at once`;
}

/** A Unix time as `HH:MM UTC`. @param {number} unix */
export function clock(unix) {
	const d = new Date(unix * 1000);
	const pad = (/** @type {number} */ n) => String(n).padStart(2, '0');
	return `${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())} UTC`;
}

/** A Unix time as `YYYY-MM-DD HH:MM UTC`. @param {number} unix */
export function datetime(unix) {
	return `${new Date(unix * 1000).toISOString().slice(0, 10)} ${clock(unix)}`;
}

/** @type {Record<string, string>} */
const NETWORK_NAMES = {
	main: 'mainnet',
	signet: 'signet',
	testnet4: 'testnet4',
	testnet5: 'testnet5',
	regtest: 'regtest'
};

/** @param {string} network */
export function networkName(network) {
	return NETWORK_NAMES[network] ?? network;
}
