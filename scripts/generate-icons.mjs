// Rasterizes the ZagSIP SVG marks in native/icons into the PNG, ICO and ICNS files used by
// the Slint window, the Windows executable/installer and the macOS bundle, plus the Android
// and iOS launcher sets. Small sizes use the pixel-aligned variants so the mark stays sharp
// instead of being downscaled.
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateSync } from "node:zlib";
import { Resvg } from "@resvg/resvg-js";

const dir = fileURLToPath(new URL("../native/icons/", import.meta.url));
const read = (name) => readFileSync(join(dir, name), "utf8");
const sources = { 16: read("icon-16.svg"), 24: read("icon-24.svg"), 512: read("icon.svg") };
const sourceFor = (size) => (size <= 18 ? sources[16] : size <= 32 ? sources[24] : sources[512]);

// Platform variants derived from the master, so icon.svg stays the single design source.
const master = sources[512];
const defs = master.match(/<defs>[\s\S]*?<\/defs>/)[0];
const mark = master.match(/<g id="mark">[\s\S]*?<\/g>/)[0];
const svg = (body) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">${defs}${body}</svg>`;
// iOS masks the corners itself and rejects transparency, so the tile fills the canvas.
const fullBleed = (source) =>
  source
    .replace(/<rect x="4"[^>]*\/>/, "")
    .replace(/(<rect width="(\d+)" height="\2") rx="[^"]*"/, "$1");
const round = svg(
  `<circle cx="256" cy="256" r="256" fill="url(#tile)"/>` +
    `<circle cx="256" cy="256" r="252" fill="none" stroke="#fff" stroke-opacity=".08" stroke-width="8"/>${mark}`,
);
// Adaptive-icon foreground: 108dp canvas, launcher masks to ~72dp; keep the mark at the
// same share of the visible area as on the tile.
const foreground = svg(`<g transform="translate(256 256) scale(.68) translate(-256 -256)">${mark}</g>`);
const androidBackground = "#1C2C36";

const cache = new Map();
function render(source, size) {
  const key = `${size}:${source}`;
  if (!cache.has(key)) {
    cache.set(key, new Resvg(source, { fitTo: { mode: "width", value: size } }).render());
  }
  return cache.get(key);
}
const png = (size) => render(sourceFor(size), size);
const pngBytes = (size) => Buffer.from(png(size).asPng());
const sizeOf = (file) => readFileSync(file).readUInt32BE(16);

// 32-bit BMP entries for small sizes keep older ICO consumers happy; 256 is stored as PNG.
function bmp(size) {
  const rgba = png(size).pixels;
  const maskStride = Math.ceil(size / 32) * 4;
  const out = Buffer.alloc(40 + size * size * 4 + maskStride * size);
  out.writeUInt32LE(40, 0);
  out.writeInt32LE(size, 4);
  out.writeInt32LE(size * 2, 8);
  out.writeUInt16LE(1, 12);
  out.writeUInt16LE(32, 14);
  out.writeUInt32LE(size * size * 4, 20);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const src = ((size - 1 - y) * size + x) * 4;
      const dst = 40 + (y * size + x) * 4;
      out[dst] = rgba[src + 2];
      out[dst + 1] = rgba[src + 1];
      out[dst + 2] = rgba[src];
      out[dst + 3] = rgba[src + 3];
    }
  }
  return out;
}

function ico(sizes) {
  const images = sizes.map((size) => (size >= 256 ? pngBytes(size) : bmp(size)));
  const header = Buffer.alloc(6 + sizes.length * 16);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(sizes.length, 4);
  let offset = header.length;
  sizes.forEach((size, i) => {
    const entry = 6 + i * 16;
    header[entry] = size >= 256 ? 0 : size;
    header[entry + 1] = size >= 256 ? 0 : size;
    header.writeUInt16LE(1, entry + 4);
    header.writeUInt16LE(32, entry + 6);
    header.writeUInt32LE(images[i].length, entry + 8);
    header.writeUInt32LE(offset, entry + 12);
    offset += images[i].length;
  });
  return Buffer.concat([header, ...images]);
}

function icns(entries) {
  const chunks = entries.map(([type, size]) => {
    const data = pngBytes(size);
    const head = Buffer.alloc(8);
    head.write(type, 0, "ascii");
    head.writeUInt32BE(data.length + 8, 4);
    return Buffer.concat([head, data]);
  });
  const head = Buffer.alloc(8);
  head.write("icns", 0, "ascii");
  head.writeUInt32BE(8 + chunks.reduce((n, c) => n + c.length, 0), 4);
  return Buffer.concat([head, ...chunks]);
}

// App Store icons must not carry an alpha channel, so iOS gets RGB PNGs.
const crcTable = Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
  return n >>> 0;
});
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const byte of buf) c = crcTable[(c ^ byte) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
function opaquePng(image) {
  const { width, height, pixels } = image;
  const raw = Buffer.alloc((width * 3 + 1) * height);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      pixels.copy(raw, y * (width * 3 + 1) + 1 + x * 3, (y * width + x) * 4, (y * width + x) * 4 + 3);
    }
  }
  const chunk = (type, data) => {
    const out = Buffer.alloc(12 + data.length);
    out.writeUInt32BE(data.length, 0);
    out.write(type, 4, "ascii");
    data.copy(out, 8);
    out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length);
    return out;
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const pngsIn = (folder) =>
  readdirSync(folder)
    .filter((f) => f.endsWith(".png"))
    .map((f) => join(folder, f));

// Re-render every square PNG already in the icon folders at its current size.
for (const file of pngsIn(dir)) writeFileSync(file, pngBytes(sizeOf(file)));
for (const file of pngsIn(join(dir, "ios"))) {
  const size = sizeOf(file);
  writeFileSync(file, opaquePng(render(fullBleed(sourceFor(size)), size)));
}
const android = join(dir, "android");
for (const density of readdirSync(android).filter((d) => d.startsWith("mipmap-") && !d.includes("anydpi"))) {
  for (const file of pngsIn(join(android, density))) {
    const size = sizeOf(file);
    const source = file.endsWith("_foreground.png")
      ? foreground
      : file.endsWith("_round.png")
        ? round
        : sourceFor(size);
    writeFileSync(file, Buffer.from(render(source, size).asPng()));
  }
}
writeFileSync(
  join(android, "values", "ic_launcher_background.xml"),
  `<?xml version="1.0" encoding="utf-8"?>\n<resources>\n  <color name="ic_launcher_background">${androidBackground}</color>\n</resources>`,
);
writeFileSync(join(dir, "icon.ico"), ico([16, 20, 24, 32, 40, 48, 64, 256]));
writeFileSync(
  join(dir, "icon.icns"),
  icns([
    ["icp4", 16],
    ["icp5", 32],
    ["icp6", 64],
    ["ic07", 128],
    ["ic08", 256],
    ["ic09", 512],
    ["ic10", 1024],
    ["ic11", 32],
    ["ic12", 64],
    ["ic13", 256],
    ["ic14", 512],
  ]),
);
console.log("Icons generated in", dir);
