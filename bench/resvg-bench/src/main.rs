use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use base64::Engine as _;
use resvg::tiny_skia;
use resvg::usvg::{self, FontdbResolver, Options, Resolvers};

const DEFAULT_RUNS: usize = 50;

struct Scenario {
    name: &'static str,
    width: u32,
    height: u32,
    background: &'static str,
    mime: &'static str,
}

fn data_uri(data: &[u8], mime: &str) -> String {
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(data)
    )
}

fn build_svg(background: &[u8], mime: &str, width: u32, height: u32, avatar: &[u8]) -> String {
    let scale = width as f32 / 900.0;
    let avatar_width = 164.0 * scale;
    let avatar_height = 164.0 * scale;
    let cx = 450.0 * scale;
    let cy = 175.0 * scale;
    let title = "Новый участник";
    let subtitle = "Добро пожаловать на сервер! · Участник #123";
    format!(
        r##"<svg viewBox="0 0 {width} {height}" width="{width}" height="{height}" xmlns="http://www.w3.org/2000/svg">
    <rect width="100%" height="100%" fill="#111827"/>
    <image href="{}" width="{width}" height="{height}"/>
    <rect width="100%" height="100%" fill="#000" opacity=".25"/>
    <clipPath id="c"><ellipse cx="{cx}" cy="{cy}" rx="{}" ry="{}"/></clipPath>
    <image href="{}" x="{}" y="{}" width="{avatar_width}" height="{avatar_height}" preserveAspectRatio="xMidYMid slice" clip-path="url(#c)"/>
    <text x="{cx}" y="{}" text-anchor="middle" fill="#f8fafc" font-family="Onest, sans-serif" font-size="{}" font-weight="700">{title}</text>
    <text x="{cx}" y="{}" text-anchor="middle" fill="#e2e8f0" font-family="Onest, sans-serif" font-size="{}">{subtitle}</text>
  </svg>"##,
        data_uri(background, mime),
        avatar_width / 2.0,
        avatar_height / 2.0,
        data_uri(avatar, "image/png"),
        cx - avatar_width / 2.0,
        cy - avatar_height / 2.0,
        315.0 * scale,
        38.0 * scale,
        360.0 * scale,
        22.0 * scale,
    )
}

fn summary(times: &mut [f64]) -> (f64, f64) {
    times.sort_by(|a, b| a.total_cmp(b));
    let median = times[times.len() / 2];
    let p95 = times[(times.len() as f64 * 0.95) as usize % times.len()];
    (median, p95)
}

fn render_png(
    tree: &usvg::Tree,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or("failed to allocate pixmap")?;
    resvg::render(tree, tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    Ok(pixmap.encode_png()?)
}

fn bench(
    fixtures: &Path,
    avatar: &[u8],
    resolver: &FontdbResolver,
    runs: usize,
    scenario: &Scenario,
) {
    let background = fs::read(fixtures.join("images").join(scenario.background)).unwrap();
    let svg = build_svg(
        &background,
        scenario.mime,
        scenario.width,
        scenario.height,
        avatar,
    );
    let options = Options::default();
    let resolvers = Resolvers {
        font: resolver,
        ..Default::default()
    };

    // Warm up parsing, font loading and raster image decoding.
    let warm_tree = usvg::Tree::from_str(&svg, &options, &resolvers).unwrap();
    let _ = render_png(&warm_tree, scenario.width, scenario.height).unwrap();

    let mut parse_render = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        let tree = usvg::Tree::from_str(&svg, &options, &resolvers).unwrap();
        let png = render_png(&tree, scenario.width, scenario.height).unwrap();
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(png);
        parse_render.push(elapsed);
    }

    let tree = usvg::Tree::from_str(&svg, &options, &resolvers).unwrap();
    let mut cached_tree = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        let png = render_png(&tree, scenario.width, scenario.height).unwrap();
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(png);
        cached_tree.push(elapsed);
    }

    let (parse_median, parse_p95) = summary(&mut parse_render);
    let (tree_median, tree_p95) = summary(&mut cached_tree);
    println!(
        "RESULT|{}|parse|{parse_median:.3}|{parse_p95:.3}",
        scenario.name
    );
    println!(
        "RESULT|{}|tree|{tree_median:.3}|{tree_p95:.3}",
        scenario.name
    );
}

fn main() {
    let mut args = env::args().skip(1);
    let fixtures = PathBuf::from(args.next().expect("fixtures directory argument"));
    let runs = args
        .next()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|runs| *runs > 0)
        .unwrap_or(DEFAULT_RUNS);

    let regular = fixtures.join("fonts/Onest-Regular.ttf");
    let bold = fixtures.join("fonts/Onest-Bold.ttf");
    let mut db = usvg::fontdb::Database::new();
    db.load_font_data(fs::read(&regular).expect("read regular font"));
    db.load_font_data(fs::read(&bold).expect("read bold font"));
    let db = Arc::new(db);
    let resolver = FontdbResolver::new(move || db);

    let avatar = fs::read(fixtures.join("images/avatar.png")).unwrap();

    let scenarios = [
        Scenario {
            name: "900x480",
            width: 900,
            height: 480,
            background: "background.png",
            mime: "image/png",
        },
        Scenario {
            name: "1920x1080 png",
            width: 1920,
            height: 1080,
            background: "background-1920.png",
            mime: "image/png",
        },
        Scenario {
            name: "1920x1080 jpg",
            width: 1920,
            height: 1080,
            background: "background-1920.jpg",
            mime: "image/jpeg",
        },
    ];

    for scenario in &scenarios {
        bench(&fixtures, &avatar, &resolver, runs, scenario);
    }
}
