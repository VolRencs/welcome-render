import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { after, before, describe, test } from "node:test";
import { inflateSync } from "node:zlib";

import {
  RenderError,
  WelcomeRenderer,
  normalizeImage,
  probeImage,
  type NormalizeImageOptions,
  type Scene,
} from "../index.js";

const fixtures = join(import.meta.dirname, "fixtures");
const fontRegular = join(fixtures, "fonts/Onest-Regular.ttf");
const fontBold = join(fixtures, "fonts/Onest-Bold.ttf");

const [backgroundPng, backgroundJpg, backgroundWebp, avatar] = await Promise.all([
  readFile(join(fixtures, "images/background.png")),
  readFile(join(fixtures, "images/background.jpg")),
  readFile(join(fixtures, "images/background.webp")),
  readFile(join(fixtures, "images/avatar.png")),
]);

type LooseScene = { [K in keyof Scene]?: Scene[K] | undefined };

function scene(overrides: LooseScene = {}): Scene {
  return {
    width: 900,
    height: 480,
    background: backgroundPng,
    overlay: { color: "#000000", opacity: 0.25 },
    avatar,
    avatarEllipse: { cx: 450, cy: 175, rx: 82, ry: 82 },
    texts: [
      { text: "Новый участник", x: 450, y: 315, size: 38, color: "#f8fafc", weight: 700 },
      {
        text: "Добро пожаловать на сервер! · Участник #123",
        x: 450,
        y: 360,
        size: 22,
        color: "#e2e8f0",
      },
    ],
    ...overrides,
  } as Scene;
}

function pngInfo(png: Buffer) {
  assert.equal(png.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
  return {
    width: png.readUInt32BE(16),
    height: png.readUInt32BE(20),
    colorType: png[25],
  };
}

function decodeRgbPng(png: Buffer): { width: number; height: number; pixels: Buffer } {
  const info = pngInfo(png);
  assert.equal(info.colorType, 2);
  assert.equal(png[24], 8);
  let offset = 8;
  const idat: Buffer[] = [];
  while (offset < png.length) {
    const length = png.readUInt32BE(offset);
    const type = png.subarray(offset + 4, offset + 8).toString("latin1");
    if (type === "IDAT") idat.push(png.subarray(offset + 8, offset + 8 + length));
    offset += 12 + length;
  }
  const raw = inflateSync(Buffer.concat(idat));
  const stride = info.width * 3;
  const pixels = Buffer.alloc(stride * info.height);
  const previous = Buffer.alloc(stride);
  let source = 0;
  for (let y = 0; y < info.height; y += 1) {
    const filter = raw[source++];
    const row = Buffer.from(raw.subarray(source, source + stride));
    source += stride;
    for (let x = 0; x < stride; x += 1) {
      const current = row[x] ?? 0;
      const left = x >= 3 ? (row[x - 3] ?? 0) : 0;
      const up = previous[x] ?? 0;
      const upperLeft = x >= 3 ? (previous[x - 3] ?? 0) : 0;
      if (filter === 1) row[x] = (current + left) & 0xff;
      else if (filter === 2) row[x] = (current + up) & 0xff;
      else if (filter === 3) row[x] = (current + ((left + up) >> 1)) & 0xff;
      else if (filter === 4) {
        const p = left + up - upperLeft;
        const pa = Math.abs(p - left);
        const pb = Math.abs(p - up);
        const pc = Math.abs(p - upperLeft);
        const prediction = pa <= pb && pa <= pc ? left : pb <= pc ? up : upperLeft;
        row[x] = (current + prediction) & 0xff;
      }
    }
    row.copy(pixels, y * stride);
    row.copy(previous);
  }
  return { width: info.width, height: info.height, pixels };
}

function jpegWithOrientation(data: Buffer, orientation: number): Buffer {
  const tiff = Buffer.alloc(26);
  tiff.write("MM", 0, "latin1");
  tiff.writeUInt16BE(42, 2);
  tiff.writeUInt32BE(8, 4);
  tiff.writeUInt16BE(1, 8);
  tiff.writeUInt16BE(0x0112, 10);
  tiff.writeUInt16BE(3, 12);
  tiff.writeUInt32BE(1, 14);
  tiff.writeUInt16BE(orientation, 18);
  tiff.writeUInt32BE(0, 22);
  const payload = Buffer.concat([Buffer.from("Exif\0\0", "latin1"), tiff]);
  const header = Buffer.alloc(4);
  header[0] = 0xff;
  header[1] = 0xe1;
  header.writeUInt16BE(payload.length + 2, 2);
  return Buffer.concat([data.subarray(0, 2), header, payload, data.subarray(2)]);
}

describe("WelcomeRenderer", () => {
  let renderer: WelcomeRenderer;

  before(async () => {
    renderer = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 32 * 1024 * 1024,
    });
  });

  after(() => {
    renderer.dispose();
  });

  test("renders an opaque RGB PNG", async () => {
    const png = await renderer.renderAsync(scene());
    const info = pngInfo(png);
    assert.deepEqual(info, { width: 900, height: 480, colorType: 2 });
  });

  test("accepts PNG, JPEG and WebP backgrounds", async () => {
    const cases = [
      { data: backgroundPng, width: 900, height: 480 },
      { data: backgroundJpg, width: 640, height: 360 },
      { data: backgroundWebp, width: 320, height: 200 },
    ];
    for (const item of cases) {
      const png = await renderer.renderAsync(
        scene({
          width: item.width,
          height: item.height,
          background: item.data,
          avatarEllipse: { cx: item.width / 2, cy: item.height / 3, rx: 50, ry: 50 },
          texts: [{ text: "Тест", x: item.width / 2, y: item.height * 0.8, size: 24, color: "#ffffff" }],
        }),
      );
      const info = pngInfo(png);
      assert.equal(info.width, item.width);
      assert.equal(info.height, item.height);
    }
  });

  test("uses design size without a background", async () => {
    const png = await renderer.renderAsync(
      scene({ width: undefined, height: undefined, background: undefined }),
    );
    assert.deepEqual(pngInfo(png), { width: 900, height: 480, colorType: 2 });
  });

  test("normalizes null optional fields", async () => {
    const png = await renderer.renderAsync(
      scene({
        background: null,
        overlay: null,
        avatar: null,
        avatarEllipse: null,
        format: null,
        strictBackground: null,
      }),
    );
    assert.equal(pngInfo(png).width, 900);
  });

  test("text and avatar change the output", async () => {
    const plain = await renderer.renderAsync(
      scene({ avatar: null, avatarEllipse: null, texts: [] }),
    );
    const withText = await renderer.renderAsync(scene({ avatar: null, avatarEllipse: null }));
    const withAvatar = await renderer.renderAsync(scene({ texts: [] }));
    assert.equal(plain.equals(withText), false);
    assert.equal(plain.equals(withAvatar), false);
  });

  test("caches decoded backgrounds", async () => {
    const local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 16 * 1024 * 1024,
      outputCacheBytes: 0,
      avatarCacheBytes: 0,
    });
    try {
      await local.renderAsync(scene());
      assert.equal(local.stats.cacheMisses, 1);
      assert.equal(local.stats.cacheHits, 0);
      await local.renderAsync(scene({ texts: [{ text: "Другой текст", x: 450, y: 300, size: 30, color: "#fff" }] }));
      assert.equal(local.stats.cacheHits, 1);
      assert.ok(local.stats.cacheBytes > 0);
      const freed = local.clearCache();
      assert.ok(freed > 0);
      assert.equal(local.stats.cacheBytes, 0);
    } finally {
      local.dispose();
    }
  });

  test("caches complete renders by content", async () => {
    const local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 0,
      outputCacheBytes: 16 * 1024 * 1024,
      avatarCacheBytes: 0,
    });
    try {
      const first = await local.renderAsync(scene());
      assert.equal(local.stats.outputCacheMisses, 1);
      assert.equal(local.stats.outputCacheHits, 0);
      const second = await local.renderAsync(scene());
      assert.equal(local.stats.outputCacheHits, 1);
      assert.ok(first.equals(second));

      const changed = await local.renderAsync(scene({ background: backgroundJpg }));
      assert.equal(local.stats.outputCacheMisses, 2);
      assert.equal(first.equals(changed), false);

      const changedText = await local.renderAsync(scene({ texts: [] }));
      assert.equal(local.stats.outputCacheMisses, 3);
      assert.equal(first.equals(changedText), false);
    } finally {
      local.dispose();
    }
  });

  test("caches decoded avatar sprites", async () => {
    const local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 0,
      outputCacheBytes: 0,
      avatarCacheBytes: 16 * 1024 * 1024,
    });
    try {
      await local.renderAsync(scene());
      assert.equal(local.stats.avatarCacheMisses, 1);
      assert.equal(local.stats.avatarCacheHits, 0);
      await local.renderAsync(scene({ texts: [] }));
      assert.equal(local.stats.avatarCacheHits, 1);
      assert.ok(local.stats.avatarCacheBytes > 0);
    } finally {
      local.dispose();
    }
  });

  test("does not cache the fallback gradient after a decode failure", async () => {
    const local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 16 * 1024 * 1024,
      outputCacheBytes: 16 * 1024 * 1024,
    });
    try {
      const broken = Buffer.from("not an image");
      const gradient = await local.renderAsync(
        scene({ background: broken, width: undefined, height: undefined }),
      );
      assert.equal(local.stats.cacheEntries, 0);
      assert.equal(local.stats.outputCacheEntries, 0);
      assert.equal(local.stats.backgroundFailures, 1);
      await local.renderAsync(scene({ background: broken, width: undefined, height: undefined }));
      assert.equal(local.stats.cacheEntries, 0);
      assert.equal(local.stats.backgroundFailures, 2);

      const valid = await local.renderAsync(
        scene({ background: backgroundPng, width: undefined, height: undefined }),
      );
      assert.equal(local.stats.cacheEntries, 1);
      assert.equal(gradient.equals(valid), false);
    } finally {
      local.dispose();
    }
  });

  test("treats null optional text fields as defaults", async () => {
    const png = await renderer.renderAsync(
      scene({
        texts: [
          {
            text: "x",
            x: 10,
            y: 10,
            size: 12,
            color: "#fff",
            weight: null,
          },
        ],
      }),
    );
    assert.equal(pngInfo(png).width, 900);
  });

  test("rejects invalid colors with a code", async () => {
    for (const color of ["red", "#éa"]) {
      await assert.rejects(
        () =>
          renderer.renderAsync(
            scene({ texts: [{ text: "x", x: 10, y: 10, size: 12, color }] }),
          ),
        (error: unknown) => {
          assert.ok(error instanceof RenderError);
          assert.equal(error.code, "INVALID_ARGUMENT");
          return true;
        },
      );
    }
  });

  test("validates scenes before calling native", async () => {
    await assert.rejects(
      () => renderer.renderAsync({} as Scene),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "INVALID_ARGUMENT");
        return true;
      },
    );
  });

  test("does not mutate the input scene", async () => {
    const input = {
      width: 900,
      height: 480,
      background: null,
      overlay: null,
      avatar: null,
      avatarEllipse: null,
      texts: [
        {
          text: "x",
          x: 10,
          y: 10,
          size: 12,
          color: "#fff",
          weight: null,
        },
      ],
    };
    await renderer.renderAsync(input as unknown as Scene);
    assert.equal(input.background, null);
    assert.equal(input.overlay, null);
    assert.equal(input.texts[0]?.weight, null);
  });

  test("validates renderer inputs", () => {
    assert.throws(
      () => new WelcomeRenderer({ regular: "not a buffer" } as never),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "INVALID_ARGUMENT");
        return true;
      },
    );
    assert.throws(
      () =>
        new WelcomeRenderer(
          { regular: Buffer.from("font") },
          { cacheBytes: -1 },
        ),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "INVALID_ARGUMENT");
        return true;
      },
    );
    assert.throws(
      () =>
        new WelcomeRenderer(
          { regular: Buffer.from("font") },
          { maxDimension: 0 },
        ),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "INVALID_ARGUMENT");
        return true;
      },
    );
  });

  test("rejects one-sided dimensions", async () => {
    await assert.rejects(
      () => renderer.renderAsync(scene({ width: 900, height: undefined })),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "INVALID_ARGUMENT");
        return true;
      },
    );
  });

  test("rejects invalid text and avatar arguments", async () => {
    const cases = [
      scene({ texts: Array.from({ length: 17 }, (_, index) => ({
        text: `line ${index}`,
        x: 10,
        y: 10 + index,
        size: 10,
        color: "#ffffff",
      })) }),
      scene({ texts: [{ text: "x", x: Number.NaN, y: 10, size: 12, color: "#fff" }] }),
      scene({ texts: [{ text: "x", x: 10, y: 10, size: 0, color: "#fff" }] }),
      scene({ texts: [{ text: "x", x: 10, y: 10, size: 12, color: "#fff", weight: 0 }] }),
      scene({ texts: [{ text: "x", x: 10, y: 10, size: 12, color: "#fff", weight: 1001 }] }),
      scene({ texts: [{ text: "a".repeat(4097), x: 10, y: 10, size: 12, color: "#fff" }] }),
      scene({ avatarEllipse: { cx: 450, cy: 175, rx: 0, ry: 10 } }),
      scene({ format: "gif" as Scene["format"] }),
      scene({ quality: 0 }),
      scene({ quality: 101 }),
    ] as Scene[];
    for (const input of cases) {
      await assert.rejects(
        () => renderer.renderAsync(input),
        (error: unknown) => {
          assert.ok(error instanceof RenderError);
          assert.equal(error.code, "INVALID_ARGUMENT");
          return true;
        },
      );
    }
  });

  test("ignores a broken avatar", async () => {
    const local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      outputCacheBytes: 0,
    });
    try {
      const png = await local.renderAsync(scene({ avatar: Buffer.from("not an image") }));
      assert.equal(pngInfo(png).width, 900);
      assert.equal(local.stats.avatarFailures, 1);
    } finally {
      local.dispose();
    }
  });

  test("falls back to a gradient for a broken background", async () => {
    const png = await renderer.renderAsync(
      scene({ background: Buffer.from("not an image"), width: undefined, height: undefined }),
    );
    assert.deepEqual(pngInfo(png), { width: 900, height: 480, colorType: 2 });
  });

  test("clamps oversized canvases proportionally", async () => {
    const local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      maxDimension: 320,
      cacheBytes: 0,
    });
    try {
      const png = await local.renderAsync(scene({ width: 1920, height: 1080 }));
      assert.deepEqual(pngInfo(png), { width: 320, height: 180, colorType: 2 });
    } finally {
      local.dispose();
    }
  });

  test("supports synchronous render", () => {
    const png = renderer.render(scene());
    assert.equal(pngInfo(png).width, 900);
  });

  test("wraps font read and parse errors", async () => {
    await assert.rejects(
      () =>
        WelcomeRenderer.fromFiles({
          regular: join(fixtures, "fonts/does-not-exist.ttf"),
          systemFonts: false,
        }),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "FONT_READ");
        return true;
      },
    );

    assert.throws(
      () => new WelcomeRenderer({ regular: Buffer.from("not a font") }),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "FONT_PARSE");
        return true;
      },
    );
  });

  test("supports Symbol.dispose via fromFiles", async () => {
    using local = await WelcomeRenderer.fromFiles({
      regular: new URL("./fixtures/fonts/Onest-Regular.ttf", import.meta.url),
      systemFonts: false,
      cacheBytes: 0,
    });
    const png = await local.renderAsync(scene());
    assert.equal(pngInfo(png).height, 480);
  });

  test("applies EXIF orientation", async () => {
    const jpeg = jpegWithOrientation(backgroundJpg, 6);
    assert.deepEqual(probeImage(jpeg), {
      width: 360,
      height: 640,
      format: "jpeg",
      orientation: 6,
    });
    const png = await renderer.renderAsync(
      scene({ width: undefined, height: undefined, background: jpeg }),
    );
    assert.deepEqual(pngInfo(png), { width: 360, height: 640, colorType: 2 });
    const normalized = await normalizeImage(jpeg, { maxDimension: 1000, maxPixels: 1_000_000 });
    assert.equal(normalized.width, 360);
    assert.equal(normalized.height, 640);
    assert.equal(normalized.format, "jpeg");
    assert.equal(normalized.data[0], 0xff);
    assert.equal(normalized.data[1], 0xd8);
  });

  test("encodes JPEG output", async () => {
    const jpeg = await renderer.renderAsync(scene({ format: "jpeg", quality: 85 }));
    assert.equal(jpeg[0], 0xff);
    assert.equal(jpeg[1], 0xd8);
    assert.ok(jpeg.length > 0);
  });

  test("strict background returns the decode error", async () => {
    const local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 16 * 1024 * 1024,
      outputCacheBytes: 16 * 1024 * 1024,
    });
    try {
      const broken = scene({ background: Buffer.from("bad"), strictBackground: true });
      await local.renderAsync(scene({ background: Buffer.from("bad"), strictBackground: false }));
      await assert.rejects(
        () => local.renderAsync(broken),
        (error: unknown) => {
          assert.ok(error instanceof RenderError);
          assert.equal(error.code, "IMAGE_DECODE");
          return true;
        },
      );
      assert.equal(local.stats.cacheEntries, 0);
      assert.equal(local.stats.outputCacheEntries, 0);
    } finally {
      local.dispose();
    }
  });

  test("renders CJK and RTL text with system fallback", async () => {
    using local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: true,
      cacheBytes: 0,
      outputCacheBytes: 0,
    });
    const png = await local.renderAsync(
      scene({
        avatar: null,
        avatarEllipse: null,
        texts: [
          { text: "Новый участник", x: 450, y: 200, size: 36, color: "#ffffff" },
          { text: "新しいメンバー", x: 450, y: 280, size: 36, color: "#ffffff" },
          { text: "مرحبا بك في السيرفر", x: 450, y: 360, size: 36, color: "#ffffff" },
        ],
      }),
    );
    assert.equal(pngInfo(png).width, 900);
  });

  test("renders colored emoji when a color emoji font is available", async (context) => {
    const emojiFont = [
      "/usr/share/fonts/noto/NotoColorEmoji.ttf",
      "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
      "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
    ].find((path) => existsSync(path));
    if (!emojiFont) {
      context.skip("Noto Color Emoji is not installed");
      return;
    }
    using local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      fallback: [emojiFont],
      systemFonts: false,
      cacheBytes: 0,
      outputCacheBytes: 0,
    });
    const png = await local.renderAsync({
      width: 240,
      height: 160,
      overlay: { color: "#000000", opacity: 1 },
      texts: [{ text: "🎉😀❤️", x: 120, y: 110, size: 64, color: "#ffffff" }],
    });
    const { pixels } = decodeRgbPng(png);
    let colored = 0;
    for (let index = 0; index < pixels.length; index += 3) {
      const r = pixels[index] ?? 0;
      const g = pixels[index + 1] ?? 0;
      const b = pixels[index + 2] ?? 0;
      if (Math.max(r, g, b) - Math.min(r, g, b) > 30) colored += 1;
    }
    assert.ok(colored > 500, `expected colored emoji pixels, got ${colored}`);
  });

  test("probes PNG and WebP images", () => {
    assert.deepEqual(probeImage(backgroundPng), {
      width: 900,
      height: 480,
      format: "png",
      orientation: 1,
    });
    assert.deepEqual(probeImage(backgroundWebp), {
      width: 320,
      height: 200,
      format: "webp",
      orientation: 1,
    });
    assert.throws(
      () => probeImage(Buffer.from("not an image")),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "IMAGE_DECODE");
        return true;
      },
    );
  });

  test("normalizes PNG input", async () => {
    const normalized = await normalizeImage(backgroundPng, {
      format: "png",
      maxDimension: 100,
      maxPixels: 100 * 100,
      background: "#ffffff",
    });
    assert.equal(normalized.format, "png");
    assert.ok(normalized.width <= 100);
    assert.ok(normalized.height <= 100);
    assert.equal(normalized.originalWidth, 900);
    assert.equal(normalized.originalHeight, 480);
    assert.deepEqual(
      [...normalized.data.subarray(0, 8)],
      [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a],
    );
  });

  test("rejects invalid normalization options", async () => {
    const cases = [
      { quality: 0 },
      { quality: 101 },
      { format: "gif" },
      { maxDimension: 0 },
      { maxPixels: 0 },
      { maxDimension: 1.5 },
      { background: 1 },
    ] as unknown as NormalizeImageOptions[];
    for (const options of cases) {
      await assert.rejects(
        () => normalizeImage(backgroundPng, options),
        (error: unknown) => {
          assert.ok(error instanceof RenderError);
          assert.equal(error.code, "INVALID_ARGUMENT");
          return true;
        },
      );
    }
  });

  test("validates image inputs", async () => {
    assert.throws(
      () => probeImage("not bytes" as never),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "INVALID_ARGUMENT");
        return true;
      },
    );
    await assert.rejects(
      () => normalizeImage("not bytes" as never, { format: "png" }),
      (error: unknown) => {
        assert.ok(error instanceof RenderError);
        assert.equal(error.code, "INVALID_ARGUMENT");
        return true;
      },
    );
  });

  test("accepts Uint8Array inputs", async () => {
    const png = await renderer.renderAsync(
      scene({
        background: new Uint8Array(backgroundPng),
        avatar: new Uint8Array(avatar),
      }),
    );
    assert.deepEqual(pngInfo(png), { width: 900, height: 480, colorType: 2 });
    assert.deepEqual(probeImage(new Uint8Array(backgroundPng)), {
      width: 900,
      height: 480,
      format: "png",
      orientation: 1,
    });
    const normalized = await normalizeImage(new Uint8Array(backgroundPng), {
      format: "png",
      maxDimension: 100,
    });
    assert.equal(normalized.format, "png");
  });

  test("supports Symbol.asyncDispose via fromFiles", async () => {
    await using local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      systemFonts: false,
      cacheBytes: 0,
    });
    const png = await local.renderAsync(scene());
    assert.equal(pngInfo(png).width, 900);
  });

  test("disables caching with zero budgets", async () => {
    using local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 0,
      outputCacheBytes: 0,
      avatarCacheBytes: 0,
    });
    await local.renderAsync(scene());
    await local.renderAsync(scene());
    assert.equal(local.stats.cacheEntries, 0);
    assert.equal(local.stats.cacheHits, 0);
    assert.equal(local.stats.outputCacheEntries, 0);
    assert.equal(local.stats.outputCacheHits, 0);
    assert.equal(local.stats.avatarCacheEntries, 0);
    assert.equal(local.stats.avatarCacheHits, 0);
  });

  test("counts avatar failures", async () => {
    using local = await WelcomeRenderer.fromFiles({
      regular: fontRegular,
      bold: fontBold,
      systemFonts: false,
      cacheBytes: 0,
      outputCacheBytes: 0,
      avatarCacheBytes: 0,
    });
    await local.renderAsync(scene({ avatar: Buffer.from("not an image") }));
    assert.equal(local.stats.avatarFailures, 1);
  });
});
