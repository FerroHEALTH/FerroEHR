// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// Compares the screenshots of two CI runs and prints every difference, none left out.
//
//   node compare-captures.mjs OLD_DIR NEW_DIR
//
// Screens that differ in the same place are one line, so an icon on every page reads as one thing to
// explain. The lines go from the smallest place to the largest: a stray button is a few hundred pixels
// and a moved clock thousands, so a list by size hides what matters under what does not.
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { inflateSync } from 'node:zlib';

const [before, after] = process.argv.slice(2);
if (!before || !after) {
    process.stderr.write('usage: node compare-captures.mjs OLD_DIR NEW_DIR\n');
    process.exit(2);
}

/** The size, the channels and the packed rows of a PNG as Playwright writes it. */
function open(file) {
    const bytes = readFileSync(file);
    const data = [];
    let head = Buffer.alloc(13);
    for (let at = 8; at < bytes.length;) {
        const length = bytes.readUInt32BE(at);
        const type = bytes.toString('latin1', at + 4, at + 8);
        const chunk = bytes.subarray(at + 8, at + 8 + length);
        if (type === 'IHDR') head = chunk;
        if (type === 'IDAT') data.push(chunk);
        at += 12 + length;
    }
    const channels = { 2: 3, 6: 4 }[head[9]];
    // Eight bits a channel, and not interlaced.
    if (head[8] !== 8 || !channels || head[12] !== 0) throw new Error(`${file}: not a screenshot's PNG`);
    return {
        width: head.readUInt32BE(0),
        height: head.readUInt32BE(4),
        channels,
        raw: inflateSync(Buffer.concat(data)),
    };
}

/** What a row's filter took from a byte, given its neighbours (PNG 3, section 9). */
function guess(filter, left, up, corner) {
    if (filter === 1) return left;
    if (filter === 2) return up;
    if (filter === 3) return (left + up) >> 1;
    if (filter !== 4) return 0;
    const near = left + up - corner;
    const [byLeft, byUp, byCorner] = [left, up, corner].map((one) => Math.abs(near - one));
    if (byLeft <= byUp && byLeft <= byCorner) return left;
    return byUp <= byCorner ? up : corner;
}

/** The pixels of a screenshot. */
function decode(file) {
    const { width, height, channels, raw } = open(file);
    const stride = width * channels;
    const pixels = Buffer.alloc(stride * height);
    for (let y = 0; y < height; y += 1) {
        const packed = y * (stride + 1);
        const row = y * stride;
        for (let x = 0; x < stride; x += 1) {
            const left = x >= channels ? pixels[row + x - channels] : 0;
            const up = y > 0 ? pixels[row - stride + x] : 0;
            const corner = x >= channels && y > 0 ? pixels[row - stride + x - channels] : 0;
            pixels[row + x] = (raw[packed + 1 + x] + guess(raw[packed], left, up, corner)) & 255;
        }
    }
    return { width, height, channels, pixels };
}

/** Where two screens of one size differ: the box, the pixels in it and the largest step of a channel. */
function difference(old, now) {
    const box = { left: Infinity, top: Infinity, right: -1, bottom: -1 };
    let count = 0;
    let most = 0;
    for (let at = 0; at < old.width * old.height; at += 1) {
        let step = 0;
        for (let channel = 0; channel < 3; channel += 1) {
            const one = old.pixels[at * old.channels + channel] - now.pixels[at * now.channels + channel];
            step = Math.max(step, Math.abs(one));
        }
        if (step === 0) continue;
        count += 1;
        most = Math.max(most, step);
        const x = at % old.width;
        const y = Math.floor(at / old.width);
        box.left = Math.min(box.left, x);
        box.right = Math.max(box.right, x);
        box.top = Math.min(box.top, y);
        box.bottom = Math.max(box.bottom, y);
    }
    return { box, count, most };
}

const screens = (dir) => readdirSync(dir, { recursive: true }).filter((name) => name.endsWith('.png'));
const now = screens(after).toSorted((one, other) => one.localeCompare(other));
const groups = new Map();
const add = (place, area, screen) => {
    const group = groups.get(place) ?? { area, screens: [] };
    group.screens.push(screen);
    groups.set(place, group);
};
let same = 0;
for (const name of now) {
    if (!existsSync(join(before, name))) {
        add('new, look at each', 0, name);
        continue;
    }
    if (readFileSync(join(before, name)).equals(readFileSync(join(after, name)))) {
        same += 1;
        continue;
    }
    const [old, fresh] = [decode(join(before, name)), decode(join(after, name))];
    if (old.width !== fresh.width || old.height !== fresh.height) {
        const sizes = `${old.width}x${old.height} to ${fresh.width}x${fresh.height}`;
        add(`another size, ${sizes}`, Infinity, name);
        continue;
    }
    const { box, count, most } = difference(old, fresh);
    if (count === 0) {
        same += 1;
        continue;
    }
    const place = `x ${box.left} to ${box.right}, y ${box.top} to ${box.bottom}`;
    add(place, (box.right - box.left + 1) * (box.bottom - box.top + 1), `${name} (${count} px, step ${most})`);
}
for (const name of screens(before)) if (!existsSync(join(after, name))) add('gone', 0, name);

process.stdout.write(`${now.length} screens, ${same} the same, ${groups.size} differences to explain\n`);
for (const [place, group] of [...groups].toSorted(([, one], [, other]) => one.area - other.area)) {
    const lines = [place, ...group.screens.map((screen) => `    ${screen}`)];
    process.stdout.write(`\n${lines.join('\n')}\n`);
}
