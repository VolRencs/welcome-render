import { execFileSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { monitorEventLoopDelay, performance } from "node:perf_hooks";

import { WelcomeRenderer, type Scene } from "../index.js";

const root = join(import.meta.dirname, "..");
const fixtures = join(root, "test", "fixtures");
const regular = join(fixtures, "fonts", "Onest-Regular.ttf");
const bold = join(fixtures, "fonts", "Onest-Bold.ttf");

const [background900, background1920, jpeg1920, avatar] = await Promise.all([
  readFile(join(fixtures, "images", "background.png")),
  readFile(join(fixtures, "images", "background-1920.png")),
  readFile(join(fixtures, "images", "background-1920.jpg")),
  readFile(join(fixtures, "images", "avatar.png")),
]);

const title = "Новый участник";
const subtitle = "Добро пожаловать на сервер! · Участник #123";

function scene(background: Buffer | null, width: number, height: number): Scene {
  const scale = width / 900;
  return {
    width,
    height,
    ...(background ? { background } : {}),
    overlay: { color: "#000000", opacity: 0.25 },
    avatar,
    avatarEllipse: { cx: 450 * scale, cy: 175 * scale, rx: 82 * scale, ry: 82 * scale },
    texts: [
      { text: title, x: 450 * scale, y: 315 * scale, size: 38 * scale, color: "#f8fafc", weight: 700 },
      { text: subtitle, x: 450 * scale, y: 360 * scale, size: 22 * scale, color: "#e2e8f0" },
    ],
  };
}

function summary(label: string, times: number[]) {
  const sorted = times.toSorted((a, b) => a - b);
  const median = sorted[Math.floor(sorted.length / 2)] ?? 0;
  const p95 = sorted[Math.floor(sorted.length * 0.95)] ?? 0;
  return {
    scenario: label,
    "median ms": +median.toFixed(2),
    "p95 ms": +p95.toFixed(2),
  };
}

const DEFAULT_RUNS = 50;
const requestedRuns = Number(process.env["BENCH_RUNS"] ?? DEFAULT_RUNS);
const runs =
  Number.isInteger(requestedRuns) && requestedRuns > 0 ? requestedRuns : DEFAULT_RUNS;

function runResvgBench(): Map<string, { median: number; p95: number }> {
  const stdout = execFileSync(
    "cargo",
    [
      "run",
      "--release",
      "--quiet",
      "--manifest-path",
      join(root, "bench", "resvg-bench", "Cargo.toml"),
      "--",
      fixtures,
      String(runs),
    ],
    { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
  );
  const results = new Map<string, { median: number; p95: number }>();
  for (const line of stdout.trim().split("\n")) {
    const [tag, name, mode, median, p95] = line.split("|");
    if (tag === "RESULT" && name && mode) {
      results.set(`${name}|${mode}`, { median: Number(median), p95: Number(p95) });
    }
  }
  return results;
}

const resvgResults = runResvgBench();
const resvgRow = (name: string, mode: "parse" | "tree") => {
  const value = resvgResults.get(`${name}|${mode}`);
  if (!value) throw new Error(`missing resvg result for ${name} ${mode}`);
  return {
    scenario: `resvg  ${name} (${mode === "parse" ? "parse+render" : "cached tree"})`,
    "median ms": +value.median.toFixed(2),
    "p95 ms": +value.p95.toFixed(2),
  };
};

const renderer = await WelcomeRenderer.fromFiles({
  regular,
  bold,
  systemFonts: false,
  cacheBytes: 64 * 1024 * 1024,
  outputCacheBytes: 0,
  avatarCacheBytes: 16 * 1024 * 1024,
});
const cachedRenderer = await WelcomeRenderer.fromFiles({
  regular,
  bold,
  systemFonts: false,
  cacheBytes: 64 * 1024 * 1024,
  outputCacheBytes: 16 * 1024 * 1024,
  avatarCacheBytes: 16 * 1024 * 1024,
});

async function bench(name: string, width: number, height: number, background: Buffer | null) {
  const sceneInput = scene(background, width, height);

  await renderer.renderAsync(sceneInput);
  const warm: number[] = [];
  const cold: number[] = [];
  for (let index = 0; index < runs; index += 1) {
    const started = performance.now();
    renderer.render(sceneInput);
    warm.push(performance.now() - started);

    renderer.clearCache();
    const coldStart = performance.now();
    renderer.render(sceneInput);
    cold.push(performance.now() - coldStart);
  }

  await cachedRenderer.renderAsync(sceneInput);
  const outputCache: number[] = [];
  for (let index = 0; index < runs; index += 1) {
    const started = performance.now();
    cachedRenderer.render(sceneInput);
    outputCache.push(performance.now() - started);
  }

  return [
    resvgRow(name, "parse"),
    resvgRow(name, "tree"),
    summary(`ours   ${name} (warm cache)`, warm),
    summary(`ours   ${name} (cold cache)`, cold),
    summary(`ours   ${name} (output cache)`, outputCache),
  ];
}

const rows = [
  ...(await bench("900x480", 900, 480, background900)),
  ...(await bench("1920x1080 png", 1920, 1080, background1920)),
  ...(await bench("1920x1080 jpg", 1920, 1080, jpeg1920)),
];

console.table(rows);

const histogram = monitorEventLoopDelay({ resolution: 10 });
histogram.enable();
await Promise.all(
  Array.from({ length: 20 }, () =>
    renderer.renderAsync(scene(background1920, 1920, 1080)),
  ),
);
histogram.disable();

console.log("event loop delay (ms)", {
  mean: +(histogram.mean / 1e6).toFixed(2),
  p95: +(histogram.percentile(95) / 1e6).toFixed(2),
  max: +(histogram.max / 1e6).toFixed(2),
});

console.log("ours stats", renderer.stats, cachedRenderer.stats);
renderer.dispose();
cachedRenderer.dispose();
