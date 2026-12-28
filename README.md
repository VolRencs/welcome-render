# welcome-render

Нативный компоновщик сцены для welcome-картинок GOPlay. Не парсит SVG и не
загружает шрифты на каждый рендер: получает готовые координаты, фон, аватар и
текст, а возвращает готовый RGB PNG или JPEG.

- Rust + N-API 10, Node.js 26.15.0+
- HarfRust (HarfBuzz 15.2) + Skrifa/Fontations: шейпинг, контуры, COLR v0/v1 и
  растровые цветные эмодзи (CBDT/sbix)
- SIMD-ресайз (`fast_image_resize`, Lanczos3) для нормализации, фона и аватара
- шрифты загружаются один раз при старте
- контентно-адресуемые кэши: фоновая основа, спрайты аватара и готовый
  PNG/JPEG (ключи по xxh3-128 содержимого, без ручных `*Key`)
- рендер выполняется в libuv thread pool и не блокирует event loop
- без C-зависимостей, линковки с fontconfig и base64 в горячем пути
- один `.node` для `linux-x64-gnu`, без optional-пакетов

## Установка

Пакет распространяется через GitHub Releases:

```bash
pnpm add https://github.com/VolRencs/welcome-render/releases/download/v2.0.1/welcome-render-2.0.1.tgz
```

Требования: Linux x64 с glibc, Node.js >= 26.15.0, Rust 1.101+ только для
сборки из исходников.

## Быстрый старт

```js
import { WelcomeRenderer } from "welcome-render";

const renderer = await WelcomeRenderer.fromFiles({
  regular: "/path/Onest-Regular.ttf",
  bold: "/path/Onest-Bold.ttf",
  systemFonts: true,
  cacheBytes: 64 * 1024 * 1024,
  outputCacheBytes: 32 * 1024 * 1024,
  avatarCacheBytes: 16 * 1024 * 1024,
});

const png = await renderer.renderAsync({
  width: 900,
  height: 480,
  background: backgroundBuffer, // PNG, JPEG или WebP
  overlay: { color: "#000000", opacity: 0.25 },
  avatar: avatarBuffer,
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
});
```

Без фона canvas будет `900x480` и зальётся градиентом `#111827 → #312e81`.
Если фон передан, размер canvas по умолчанию равен размеру фона.

### Координаты

Пакет не знает про дизайн 900x480 и не масштабирует конфиг. Координаты, размеры
и радиусы передаются уже в пикселях итогового canvas. В GOPlay для этого
используется общий `welcomeLayout(config, width, height)`, который также
используют SVG-превью в дашборде.

### Шрифты

- `regular` обязателен; `bold` используется для weight >= 600.
- `systemFonts: true` один раз сканирует системные шрифты и добавляет fallback
  для CJK, арабского, иврита и других письменностей, включая цветные
  эмодзи-шрифты (`Noto Color Emoji`, `Apple Color Emoji`, `Twemoji` и др.).
- Дополнительные файлы можно передать в `fallback: [path, ...]`.
- Данные шрифтов можно передать напрямую в конструктор:

```js
const renderer = new WelcomeRenderer(
  { regular: regularBuffer, bold: boldBuffer, fallback: [] },
  { systemFonts: false, cacheBytes: 32 * 1024 * 1024 },
);
```

Цветные эмодзи рендерятся из COLR v0/v1 (заливки, линейные/радиальные
градиенты, клипы, трансформации, слои и композитинг — в разумном объёме) и
растровых страйков CBDT/sbix. SVG-глифы внутри OpenType и монохромные
растровые EBDT-маски не рисуются; для них используется контурный fallback.

## API

Все бинарные входы (`regular`, `bold`, `fallback`, `background`, `avatar`,
`probeImage`, `normalizeImage`) принимаются как `Buffer` или `Uint8Array`,
передаются в native без копирования.

### `WelcomeRenderer.fromFiles(options)`

| Поле | Тип | По умолчанию | Описание |
|---|---|---|---|
| `regular` | `string \| URL` | — | обычный шрифт |
| `bold` | `string \| URL` | — | жирный шрифт |
| `fallback` | `(string \| URL)[]` | `[]` | дополнительные шрифты |
| `systemFonts` | `boolean` | `true` | сканировать системные шрифты один раз |
| `cacheBytes` | `number` | 64 MiB | лимит кэша фоновых полотен |
| `outputCacheBytes` | `number` | 32 MiB | лимит кэша готовых PNG/JPEG, `0` отключает |
| `avatarCacheBytes` | `number` | 16 MiB | лимит кэша спрайтов аватара, `0` отключает |
| `maxDimension` | `number` | 4096 | максимальная сторона изображения |
| `maxPixels` | `number` | 4096 × 4096 | максимальное число пикселей |

### `renderer.renderAsync(scene)`

Основной метод. Возвращает `Promise<Buffer>` с RGB PNG или JPEG в зависимости
от `format`. Работает в libuv thread pool, event loop не блокируется.

`renderer.render(scene)` — синхронный вариант для тестов и скриптов.

### `probeImage(data)`

Синхронно читает заголовок PNG/JPEG/WebP и возвращает
`{ width, height, format, orientation }`. Для JPEG учитывает EXIF orientation.

### `normalizeImage(data, options)`

Декодирует PNG/JPEG/WebP, применяет EXIF orientation, вписывает изображение в
`maxDimension`/`maxPixels`, заливает прозрачность `background` и кодирует в
`png` или `jpeg`. Возвращает `{ data, width, height, format, originalWidth,
originalHeight, orientation }`.

```js
const normalized = await normalizeImage(buffer, {
  maxDimension: 2560,
  maxPixels: 4_000_000,
  format: "jpeg",
  quality: 88,
  background: "#111827",
});
```

### Сцена

| Поле | Тип | Описание |
|---|---|---|
| `width`, `height` | `number?` | размер canvas; по умолчанию размер фона или 900x480 |
| `background` | `Uint8Array?` | PNG, JPEG или WebP; `null` — градиент |
| `overlay` | `{ color, opacity }?` | затемнение; по умолчанию чёрный 0.25 |
| `avatar` | `Uint8Array?` | PNG/JPEG/WebP |
| `avatarEllipse` | `{ cx, cy, rx, ry }?` | эллипс аватара |
| `texts` | `TextSpec[]` | до 16 текстовых слоёв |
| `format` | `"png" \| "jpeg" \| "jpg"` | формат выхода, по умолчанию `png` |
| `quality` | `number?` | качество JPEG 1–100, по умолчанию 90 |
| `strictBackground` | `boolean?` | вернуть ошибку вместо градиента при битом фоне |

`TextSpec`: `{ text, x, y, size, color, weight? }`. `y` — baseline, `x` —
центр строки (`text-anchor: middle`). `weight` — целое 1–1000 (>= 600 — bold),
по умолчанию 400. Цвета: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`.
Текст ограничен 4096 символами.

### Кэш и статистика

Ключи кэшей вычисляются из содержимого, поэтому `backgroundKey`/`avatarKey`
не нужны: одинаковые байты фона, аватара и сцены дают попадание, изменённые —
новую запись. Ошибки декодирования фона не кэшируются.

```js
renderer.stats;
// {
//   renders,
//   cacheHits, cacheMisses, cacheBytes, cacheEntries,               // фоновая основа
//   outputCacheHits, outputCacheMisses, outputCacheBytes, outputCacheEntries,
//   avatarCacheHits, avatarCacheMisses, avatarCacheBytes, avatarCacheEntries,
//   backgroundFailures, avatarFailures
// }

renderer.clearCache(); // очищает все три кэша, возвращает освобождённые байты
renderer.dispose();    // то же самое + совместимо с using
```

`using renderer = await WelcomeRenderer.fromFiles(...)` работает через
`Symbol.dispose`, `await using` — через `Symbol.asyncDispose`.

### Ошибки

Ошибки приходят как `RenderError` с полем `code`:

- `NATIVE_LOAD`
- `INVALID_ARGUMENT` (включая ошибки типов при конвертации NAPI)
- `FONT_READ`
- `FONT_PARSE`
- `IMAGE_DECODE`
- `IMAGE_TOO_LARGE`
- `PNG_ENCODE`
- `JPEG_ENCODE`
- `INTERNAL`

Битый фон заменяется градиентом, битый аватар просто не рисуется — welcome-картинка
всё равно отправляется. С `strictBackground: true` ошибка фона выбрасывается
наружу. Ошибки шрифтов, текста и невалидные аргументы сцены выбрасываются всегда.

## Ограничения

- только `linux-x64-gnu`, Node.js >= 26.15.0;
- PNG/JPEG/WebP; GIF не поддерживается, у анимированных PNG/WebP берётся
  первый кадр;
- EXIF orientation поддерживается только для JPEG;
- фон/аватар больше `maxDimension`/`maxPixels` не декодируются: фон
  заменяется градиентом, аватар пропускается;
- цветные эмодзи зависят от установленного color-emoji шрифта; SVG-глифы в
  OpenType и EBDT-маски не поддерживаются;
- если явно задать `width`/`height`, отличающиеся от размера фона, фон
  масштабируется как `cover` (центральный кроп);
- SVG не парсится — координаты сцены должны быть уже в пикселях canvas.

## Производительность

Замер на Intel Xeon E5-2660 v3, Arch Linux, Node.js 26.15.0, 30 прогонов,
медиана. Для `ours` показан синхронный `render()` (чистый CPU-пайплайн); в
async-режиме добавляется планирование libuv. Baseline — `resvg 0.51.0` из
`bench/resvg-bench`, шрифты Onest предзагружены в `fontdb`, рендер в PNG.

| Сценарий | resvg 0.51 parse+render | resvg 0.51 cached tree | welcome-render warm | welcome-render cold | output cache |
|---|---:|---:|---:|---:|---:|
| 900×480 | ~35 мс | ~34 мс | **~18 мс** | ~23 мс | ~0.04 мс |
| 1920×1080 PNG-фон | ~123 мс | ~122 мс | **~48 мс** | ~67 мс | ~0.03 мс |
| 1920×1080 JPEG-фон | ~158 мс | ~157 мс | **~88 мс** | ~102 мс | ~0.07 мс |

Инициализация рендерера с `systemFonts: true` — ~18 мс: системные шрифты
маппятся лениво, при первом использовании глифа.

Event loop delay во время 20 параллельных async-рендеров: mean ~10.1 мс при
resolution 10 мс, то есть заметной блокировки нет. Размер release-бинарника:
~6,3 МБ. Воспроизвести:

```bash
pnpm bench
BENCH_RUNS=30 pnpm bench
```

`pnpm bench` собирает отдельный dev-крейт `bench/resvg-bench` (resvg 0.51) и
сравнивает его с native-рендером.

## Разработка

```bash
rustup toolchain install 1.101.0
pnpm install
pnpm build        # release .node + native.js/native.d.ts
pnpm test         # node --test, TypeScript без сборки
pnpm test:rust    # cargo test --lib
pnpm typecheck    # tsc --noEmit
pnpm check        # fmt + clippy + typecheck
pnpm check:all    # check + Rust/JS тесты + сборка
pnpm bench
```

Структура:

```
src/
  lib.rs          N-API класс и типы
  render.rs       canvas, кэши, фон, overlay, аватар, тексты
  text.rs         bidi, grapheme fallback, HarfRust shaping, кэш путей/спрайтов
  color_glyph.rs  COLR v0/v1 painter и растровые эмодзи (CBDT/sbix)
  font.rs         fontdb-скан, Fontations Font на грань, fallback-цепочки
  image.rs        PNG/JPEG/WebP декодеры, EXIF, SIMD resize
  normalize.rs    EXIF, resize, flatten, encode
  encode.rs       PNG/JPEG-энкодеры и формат выхода
  cache.rs        обобщённый LRU-кэш по байтам
  scene.rs        внутренние структуры сцены
index.js          публичный ESM-фасад (загрузка шрифтов, ошибки, dispose)
index.d.ts        публичные типы
native.js         генерируется napi-rs
bench/resvg-bench отдельный Rust-крейт для baseline (resvg 0.51)
```

Перед публикацией: `pnpm pack` прогоняет fmt, clippy, Rust/JS-тесты, typecheck
и release-сборку, затем кладёт в tarball `index.js`, `index.d.ts`, `native.js`,
`native.d.ts`, `.node`, README и лицензии.

## Лицензия

GPL-3.0-only. Исходники пакета доступны в репозитории и в теге релиза.
Сторонние компоненты и лицензия шрифта Onest перечислены в
[`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md).
