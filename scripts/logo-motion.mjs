// Draws the animated logos frame by frame in headless Chromium, for logo-motion.yml to encode with ffmpeg.
// CI only: needs `npm ci` in e2e/ and `npx playwright install chromium` there first.
//
//   node scripts/logo-motion.mjs <out-dir>
//
// Writes <out-dir>/<clip>/0000.png ... at 1080 x 1080, 60 fps: 2.2 s of animation, then a 0.6 s hold on the
// last frame so a loop reads as the logo at rest. Every animation is paused and stepped by setting its
// currentTime, so a frame never depends on how fast the runner is.
import { mkdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";

// Playwright from e2e/'s lockfile, so this script adds no dependency.
const require = createRequire(new URL("../e2e/package.json", import.meta.url));
const { chromium } = require("@playwright/test");

const FPS = 60;
const ANIMATE_S = 2.2;
const HOLD_S = 0.6;
const SIZE = 1080;
// The logo at two thirds of the frame, leaving the clear space assets/brand/salted/README.md asks for.
const LOGO = 720;
const LIGHT = "#f2f3f4";
const DARK = "#14161a";
const CLIPS = [
  { name: "salted-icon", file: "icon-animated.svg", bg: LIGHT },
  { name: "salted-mark-light", file: "mark-animated.svg", bg: LIGHT },
  { name: "salted-mark-dark", file: "mark-animated.svg", bg: DARK },
];

const out = process.argv[2];
if (!out) {
  console.error("usage: node scripts/logo-motion.mjs <out-dir>");
  process.exit(2);
}

const brand = new URL("../assets/brand/salted/", import.meta.url);
const browser = await chromium.launch();
try {
  const page = await browser.newPage({
    viewport: { width: SIZE, height: SIZE },
    // The SVGs stop animating under prefers-reduced-motion.
    reducedMotion: "no-preference",
  });
  const frames = Math.round((ANIMATE_S + HOLD_S) * FPS);
  for (const clip of CLIPS) {
    const svg = await readFile(new URL(clip.file, brand), "utf8");
    // Inline, not <img>: an image's animations are out of reach of document.getAnimations().
    await page.setContent(
      `<!doctype html><style>html,body{margin:0;width:${SIZE}px;height:${SIZE}px;background:${clip.bg};` +
        `display:grid;place-items:center}svg{width:${LOGO}px;height:${LOGO}px;display:block}</style>${svg}`,
    );
    await page.evaluate(() => {
      for (const a of document.getAnimations()) a.pause();
    });
    const dir = path.join(out, clip.name);
    await mkdir(dir, { recursive: true });
    for (let i = 0; i <= frames; i++) {
      await page.evaluate((ms) => {
        for (const a of document.getAnimations()) a.currentTime = ms;
      }, (i * 1000) / FPS);
      await page.screenshot({ path: path.join(dir, `${String(i).padStart(4, "0")}.png`) });
    }
    console.log(`${clip.name}: ${frames + 1} frames`);
  }
} finally {
  await browser.close();
}
