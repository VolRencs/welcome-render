import { readFile } from "node:fs/promises";

let nativeModule;
let nativeLoadError;

try {
  nativeModule = await import("./native.js");
} catch (error) {
  nativeLoadError = error;
}

const ERROR_CODE = /^\[(?<code>[A-Z_]+)\]\s+(?<message>.*)$/s;

function invalid(message) {
  return new RenderError("INVALID_ARGUMENT", message);
}

function nativeUnavailable() {
  const detail =
    nativeLoadError instanceof Error
      ? nativeLoadError.message
      : String(nativeLoadError ?? "native addon is unavailable");
  return new RenderError("NATIVE_LOAD", `native addon is unavailable: ${detail}`, {
    cause: nativeLoadError,
  });
}

function toRenderError(error) {
  if (error instanceof RenderError) return error;
  const message = error instanceof Error ? error.message : String(error);
  const match = ERROR_CODE.exec(message);
  if (match) {
    return new RenderError(match.groups.code, match.groups.message, { cause: error });
  }
  const statusCode = error?.code ?? error?.cause?.code;
  if (
    error instanceof TypeError
    || error instanceof RangeError
    || error?.code === "ERR_INVALID_ARG_TYPE"
    || typeof statusCode === "string"
  ) {
    return new RenderError("INVALID_ARGUMENT", message, { cause: error });
  }
  return new RenderError("INTERNAL", message, { cause: error });
}

const SCENE_OPTIONAL_KEYS = [
  "width",
  "height",
  "background",
  "overlay",
  "avatar",
  "avatarEllipse",
  "format",
  "quality",
  "strictBackground",
];

function stripNullish(value) {
  if (value == null || typeof value !== "object" || Array.isArray(value)) return value;
  let cleaned = value;
  for (const [key, entry] of Object.entries(value)) {
    if (entry == null) {
      if (cleaned === value) cleaned = { ...value };
      delete cleaned[key];
    }
  }
  return cleaned;
}

function normalizeScene(scene) {
  if (!scene || typeof scene !== "object" || Array.isArray(scene)) return scene;
  let normalized = scene;
  if (SCENE_OPTIONAL_KEYS.some((key) => Object.hasOwn(scene, key) && scene[key] == null)) {
    normalized = { ...scene };
    for (const key of SCENE_OPTIONAL_KEYS) {
      if (Object.hasOwn(normalized, key) && normalized[key] == null) delete normalized[key];
    }
  }
  if (
    Array.isArray(normalized.texts)
    && normalized.texts.some(
      (text) =>
        text
        && typeof text === "object"
        && Object.hasOwn(text, "weight")
        && text.weight == null,
    )
  ) {
    if (normalized === scene) normalized = { ...scene };
    normalized.texts = normalized.texts.map((text) => {
      if (!text || typeof text !== "object" || !Object.hasOwn(text, "weight") || text.weight != null) {
        return text;
      }
      const copy = { ...text };
      delete copy.weight;
      return copy;
    });
  }
  return normalized;
}

async function readFont(pathOrUrl, label) {
  try {
    return await readFile(pathOrUrl);
  } catch (error) {
    throw new RenderError("FONT_READ", `failed to read ${label}: ${String(pathOrUrl)}`, {
      cause: error,
    });
  }
}

export class RenderError extends Error {
  constructor(code, message, options) {
    super(message, options);
    this.name = "RenderError";
    this.code = code;
  }
}

export class WelcomeRenderer {
  #native;

  constructor(fonts, options) {
    if (!nativeModule) throw nativeUnavailable();
    if (!fonts || typeof fonts !== "object" || Array.isArray(fonts)) {
      throw invalid("fonts must be an object");
    }
    if (fonts.regular == null) {
      throw invalid("regular font data is required");
    }
    try {
      this.#native = new nativeModule.NativeWelcomeRenderer(
        stripNullish(fonts),
        options == null ? undefined : stripNullish(options),
      );
    } catch (error) {
      throw toRenderError(error);
    }
  }

  static async fromFiles(options = {}) {
    if (!nativeModule) throw nativeUnavailable();
    if (!options || typeof options !== "object" || Array.isArray(options)) {
      throw invalid("options must be an object");
    }
    const {
      regular,
      bold,
      fallback = [],
      systemFonts,
      cacheBytes,
      outputCacheBytes,
      avatarCacheBytes,
      maxDimension,
      maxPixels,
    } = options;
    if (regular == null) throw invalid("regular font path is required");
    const fallbackPaths = fallback ?? [];
    if (!Array.isArray(fallbackPaths)) {
      throw invalid("fallback must be an array of font paths");
    }

    const [regularData, boldData, fallbackData] = await Promise.all([
      readFont(regular, "regular font"),
      bold == null ? undefined : readFont(bold, "bold font"),
      Promise.all(fallbackPaths.map((path, index) => readFont(path, `fallback font ${index}`))),
    ]);

    const nativeOptions = {
      ...(systemFonts !== undefined ? { systemFonts } : {}),
      ...(cacheBytes !== undefined ? { cacheBytes } : {}),
      ...(outputCacheBytes !== undefined ? { outputCacheBytes } : {}),
      ...(avatarCacheBytes !== undefined ? { avatarCacheBytes } : {}),
      ...(maxDimension !== undefined ? { maxDimension } : {}),
      ...(maxPixels !== undefined ? { maxPixels } : {}),
    };
    return new WelcomeRenderer(
      { regular: regularData, bold: boldData, fallback: fallbackData },
      nativeOptions,
    );
  }

  render(scene) {
    try {
      return this.#native.render(normalizeScene(scene));
    } catch (error) {
      throw toRenderError(error);
    }
  }

  async renderAsync(scene) {
    try {
      return await this.#native.renderAsync(normalizeScene(scene));
    } catch (error) {
      throw toRenderError(error);
    }
  }

  clearCache() {
    try {
      return this.#native.clearCache();
    } catch (error) {
      throw toRenderError(error);
    }
  }

  get stats() {
    try {
      return this.#native.stats;
    } catch (error) {
      throw toRenderError(error);
    }
  }

  dispose() {
    try {
      this.#native.dispose();
    } catch (error) {
      throw toRenderError(error);
    }
  }

  [Symbol.dispose]() {
    this.dispose();
  }

  async [Symbol.asyncDispose]() {
    this.dispose();
  }
}

export function probeImage(data) {
  if (!nativeModule) throw nativeUnavailable();
  try {
    return nativeModule.probeImage(data);
  } catch (error) {
    throw toRenderError(error);
  }
}

export async function normalizeImage(data, options) {
  if (!nativeModule) throw nativeUnavailable();
  try {
    return await nativeModule.normalizeImage(
      data,
      options == null ? undefined : stripNullish(options),
    );
  } catch (error) {
    throw toRenderError(error);
  }
}

export default WelcomeRenderer;
