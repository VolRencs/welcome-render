use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use fontdb::{Database, Family, ID, Query, Source, Stretch, Style, Weight};
use skrifa::Font;

use crate::error::{RenderError, RenderResult};

const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;

fn push_unique(target: &mut Vec<ID>, id: ID) {
    if !target.contains(&id) {
        target.push(id);
    }
}

fn load_faces(db: &mut Database, data: Vec<u8>, label: &str) -> RenderResult<Vec<ID>> {
    if data.is_empty() {
        return Err(RenderError::font(format!("{label} font data is empty")));
    }
    if data.len() > MAX_FONT_BYTES {
        return Err(RenderError::font(format!(
            "{label} font is {} bytes, max is {MAX_FONT_BYTES}",
            data.len()
        )));
    }

    let source: Source = Source::Binary(Arc::new(data) as Arc<dyn AsRef<[u8]> + Send + Sync>);
    let ids: Vec<ID> = db.load_font_source(source).into_iter().collect();
    if ids.is_empty() {
        return Err(RenderError::font(format!(
            "{label} does not contain a usable font face"
        )));
    }
    Ok(ids)
}

fn all_system_faces(db: &Database, weight: Weight) -> Vec<ID> {
    let mut faces: Vec<&fontdb::FaceInfo> = db.faces().collect();
    faces.sort_by_key(|face| (face.weight != weight, face.style != Style::Normal));
    faces.into_iter().map(|face| face.id).collect()
}

fn query_system_families(db: &Database, weight: Weight) -> Vec<ID> {
    const FAMILIES: &[Family<'_>] = &[
        Family::SansSerif,
        Family::Serif,
        Family::Monospace,
        Family::Name("Noto Sans"),
        Family::Name("Noto Sans CJK SC"),
        Family::Name("Noto Sans CJK JP"),
        Family::Name("Noto Sans CJK"),
        Family::Name("Noto Serif CJK SC"),
        Family::Name("WenQuanYi Micro Hei"),
        Family::Name("Droid Sans Fallback"),
        Family::Name("Noto Sans Arabic"),
        Family::Name("Noto Sans Arabic UI"),
        Family::Name("Noto Naskh Arabic"),
        Family::Name("Noto Kufi Arabic"),
        Family::Name("Noto Sans Hebrew"),
        Family::Name("Noto Sans Thai"),
        Family::Name("Noto Sans Devanagari"),
        Family::Name("Noto Sans Bengali"),
        Family::Name("Noto Sans Tamil"),
        Family::Name("Noto Sans Telugu"),
        Family::Name("Noto Sans Malayalam"),
        Family::Name("Noto Sans Gujarati"),
        Family::Name("Noto Sans Gurmukhi"),
        Family::Name("Noto Sans Kannada"),
        Family::Name("Noto Sans Sinhala"),
        Family::Name("Noto Sans Myanmar"),
        Family::Name("Noto Sans Khmer"),
        Family::Name("Noto Sans Lao"),
        Family::Name("Noto Sans Georgian"),
        Family::Name("Noto Sans Armenian"),
        Family::Name("DejaVu Sans"),
        Family::Name("Liberation Sans"),
        Family::Name("Noto Color Emoji"),
        Family::Name("Apple Color Emoji"),
        Family::Name("Segoe UI Emoji"),
        Family::Name("Twemoji"),
        Family::Name("Twitter Color Emoji"),
        Family::Name("JoyPixels"),
        Family::Name("EmojiOne Color"),
        Family::Name("Noto Emoji"),
        Family::Name("Noto Sans Symbols"),
        Family::Name("Noto Sans Symbols 2"),
    ];

    let mut ids = Vec::new();
    for family in FAMILIES {
        let query = Query {
            families: std::slice::from_ref(family),
            weight,
            stretch: Stretch::Normal,
            style: Style::Normal,
        };
        if let Some(id) = db.query(&query) {
            push_unique(&mut ids, id);
        }
    }
    ids
}

type SharedFontData = Arc<dyn AsRef<[u8]> + Send + Sync>;
type FileCache = Arc<Mutex<HashMap<PathBuf, SharedFontData>>>;

enum FaceSource {
    Binary(SharedFontData),
    File(PathBuf),
}

pub struct Face {
    source: FaceSource,
    index: u32,
    file_cache: FileCache,
    font: OnceLock<Option<Font>>,
}

fn load_font_file(path: &Path) -> Option<SharedFontData> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: system font files are mapped read-only; like fontdb's own
    // memmap backend we rely on system fonts not being modified in place.
    let mmap = unsafe { memmap2::MmapOptions::new().map(&file).ok()? };
    Some(Arc::new(mmap) as SharedFontData)
}

fn load_file_cached(path: &Path, cache: &FileCache) -> Option<SharedFontData> {
    if let Some(data) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(path)
        .cloned()
    {
        return Some(data);
    }
    let data = load_font_file(path)?;
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(
        cache
            .entry(path.to_path_buf())
            .or_insert_with(|| data.clone())
            .clone(),
    )
}

impl Face {
    fn new(source: FaceSource, index: u32, file_cache: FileCache) -> Self {
        Self {
            source,
            index,
            file_cache,
            font: OnceLock::new(),
        }
    }

    /// Returns the parsed Fontations font model, or `None` if the face cannot
    /// be loaded/parsed by `skrifa`.
    pub fn font(&self) -> Option<&Font> {
        self.font
            .get_or_init(|| {
                let data = match &self.source {
                    FaceSource::Binary(data) => data.clone(),
                    FaceSource::File(path) => load_file_cached(path, &self.file_cache)?,
                };
                Font::new(data, self.index)
            })
            .as_ref()
    }
}

pub struct FontStore {
    faces: Vec<Face>,
    regular_chain: Vec<usize>,
    bold_chain: Vec<usize>,
    /// char + bold -> global face index
    char_cache: Mutex<HashMap<(char, bool), usize>>,
}

impl FontStore {
    pub fn new(
        regular: Vec<u8>,
        bold: Option<Vec<u8>>,
        fallback: Vec<Vec<u8>>,
        system_fonts: bool,
    ) -> RenderResult<Self> {
        let mut db = Database::new();

        let regular_ids = load_faces(&mut db, regular, "regular")?;
        let bold_ids = match bold {
            Some(data) => load_faces(&mut db, data, "bold")?,
            None => Vec::new(),
        };

        let mut fallback_ids = Vec::new();
        for (index, data) in fallback.into_iter().enumerate() {
            let ids = load_faces(&mut db, data, &format!("fallback[{index}]"))?;
            for id in ids {
                push_unique(&mut fallback_ids, id);
            }
        }

        let (system_regular, system_bold) = if system_fonts {
            db.load_system_fonts();
            let mut regular = query_system_families(&db, Weight::NORMAL);
            for id in all_system_faces(&db, Weight::NORMAL) {
                push_unique(&mut regular, id);
            }
            let mut bold = query_system_families(&db, Weight::BOLD);
            for id in all_system_faces(&db, Weight::BOLD) {
                push_unique(&mut bold, id);
            }
            (regular, bold)
        } else {
            (Vec::new(), Vec::new())
        };

        let mut regular_chain_ids = Vec::new();
        for id in &regular_ids {
            push_unique(&mut regular_chain_ids, *id);
        }
        for id in &bold_ids {
            push_unique(&mut regular_chain_ids, *id);
        }
        for id in &fallback_ids {
            push_unique(&mut regular_chain_ids, *id);
        }
        for id in &system_regular {
            push_unique(&mut regular_chain_ids, *id);
        }

        let mut bold_chain_ids = Vec::new();
        for id in &bold_ids {
            push_unique(&mut bold_chain_ids, *id);
        }
        for id in &regular_ids {
            push_unique(&mut bold_chain_ids, *id);
        }
        for id in &fallback_ids {
            push_unique(&mut bold_chain_ids, *id);
        }
        for id in &system_bold {
            push_unique(&mut bold_chain_ids, *id);
        }
        for id in &system_regular {
            push_unique(&mut bold_chain_ids, *id);
        }

        let user_ids: Vec<ID> = regular_ids
            .iter()
            .chain(&bold_ids)
            .chain(&fallback_ids)
            .copied()
            .collect();

        let mut faces = Vec::new();
        let mut face_by_id: HashMap<ID, usize> = HashMap::new();
        let file_cache: FileCache = Arc::new(Mutex::new(HashMap::new()));
        for id in regular_chain_ids.iter().chain(&bold_chain_ids) {
            if face_by_id.contains_key(id) {
                continue;
            }
            let Some(info) = db.face(*id) else {
                continue;
            };
            let source = match &info.source {
                Source::Binary(data) => FaceSource::Binary(data.clone()),
                Source::File(path) => FaceSource::File(path.clone()),
                Source::SharedFile(_, data) => FaceSource::Binary(data.clone()),
            };
            let face = Face::new(source, info.index, Arc::clone(&file_cache));
            if user_ids.contains(id) && face.font().is_none() {
                return Err(RenderError::font(
                    "failed to parse font face with Fontations",
                ));
            }
            let face_index = faces.len();
            faces.push(face);
            face_by_id.insert(*id, face_index);
        }

        let to_indices = |ids: &[ID]| -> Vec<usize> {
            let mut out = Vec::new();
            for id in ids {
                if let Some(&index) = face_by_id.get(id)
                    && !out.contains(&index)
                {
                    out.push(index);
                }
            }
            out
        };
        let regular_chain = to_indices(&regular_chain_ids);
        let bold_chain = to_indices(&bold_chain_ids);
        if regular_chain.is_empty() {
            return Err(RenderError::font("regular font has no usable faces"));
        }

        Ok(Self {
            faces,
            regular_chain,
            bold_chain,
            char_cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn face(&self, index: usize) -> Option<&Face> {
        self.faces.get(index)
    }

    pub fn chain(&self, bold: bool) -> &[usize] {
        if bold {
            &self.bold_chain
        } else {
            &self.regular_chain
        }
    }

    /// Returns the global face index that should be used for `ch`.
    pub fn face_for_char(&self, ch: char, bold: bool) -> usize {
        {
            let cache = self
                .char_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(index) = cache.get(&(ch, bold)) {
                return *index;
            }
        }

        let chain = self.chain(bold);
        let mut found = chain.first().copied().unwrap_or(0);
        for &face_index in chain {
            let has_glyph = self
                .faces
                .get(face_index)
                .and_then(Face::font)
                .is_some_and(|font| font.charmap().map_unicode(ch).is_some());
            if has_glyph {
                found = face_index;
                break;
            }
        }

        let mut cache = self
            .char_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.insert((ch, bold), found);
        found
    }
}
