//! Reusable font discovery and caching for Typst compilation.

use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use typst::foundations::Bytes;
use typst::text::{Font, FontBook, FontInfo};
use typst::utils::LazyHash;
use typst_kit::fonts::{FontSource, FontStore};

use crate::error::{Result, TypstError};

/// Controls which fonts are loaded for Typst compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontOptions {
    /// Include Typst's bundled fallback fonts (Libertinus Serif, New Computer Modern, DejaVu Sans Mono).
    /// Has an effect with the `embedded-fonts` Cargo feature, or when the collection is built
    /// with [`FontCollection::from_options_with_fallback`] (as `bolivar-ffi` does).
    pub embedded_fonts: bool,
    /// Scan OS system font directories.
    /// Requires the `system-fonts` Cargo feature.
    pub system_fonts: bool,
    /// Additional font files or directories to scan recursively.
    pub font_paths: Vec<PathBuf>,
    /// In-memory font files (TTF, OTF, TTC, OTC).
    pub font_bytes: Vec<Vec<u8>>,
}

impl Default for FontOptions {
    fn default() -> Self {
        Self {
            embedded_fonts: true,
            system_fonts: true,
            font_paths: Vec::new(),
            font_bytes: Vec::new(),
        }
    }
}

impl FontOptions {
    /// True when this matches the default font configuration (eligible for the shared cache).
    pub fn is_default(&self) -> bool {
        self.embedded_fonts
            && self.system_fonts
            && self.font_paths.is_empty()
            && self.font_bytes.is_empty()
    }
}

/// Fallback font files that many [`FontCollection`]s share, such as the Typst fonts a
/// binding ships outside its native library.
///
/// [`FallbackFonts::from_paths`] reads each file once for its metadata, keeps no font bytes,
/// and holds the file open. A face is read only when a document first uses it, and then once
/// per process: every collection built from this set (and every clone of it) shares the
/// loaded face. Because the file is held open, a face still loads after the file is deleted
/// (for example by a temp-folder cleaner): POSIX keeps a deleted file readable through an open
/// handle, and Windows refuses to delete an open file. Cloning is cheap. Thread-safe.
#[derive(Clone, Default)]
pub struct FallbackFonts {
    faces: Arc<[(SharedFace, FontInfo)]>,
}

impl FallbackFonts {
    /// Index the font files (TTF, OTF, TTC, OTC) at `paths`. Errors when a file cannot be
    /// read or holds no valid font.
    pub fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Result<Self> {
        let mut faces = Vec::new();
        for path in paths {
            let fail = |e: std::io::Error| {
                TypstError::Font(format!("cannot read font file {}: {e}", path.display()))
            };
            let mut file = File::open(&path).map_err(fail)?;
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(fail)?;
            let file = Arc::new(Mutex::new(file));
            let before = faces.len();
            // The bytes drop at the end of this iteration: only metadata and the handle stay.
            faces.extend(Font::iter(Bytes::new(data)).map(|font| {
                let face = SharedFace(Arc::new(LazyFace {
                    file: Arc::clone(&file),
                    index: font.index(),
                    font: OnceLock::new(),
                }));
                (face, font.info().clone())
            }));
            if faces.len() == before {
                return Err(TypstError::Font(format!(
                    "no valid font found in file: {}",
                    path.display()
                )));
            }
        }
        Ok(Self {
            faces: faces.into(),
        })
    }

    /// Number of font faces.
    pub fn len(&self) -> usize {
        self.faces.len()
    }

    /// Whether no font faces are held.
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }
}

impl fmt::Debug for FallbackFonts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FallbackFonts")
            .field("faces", &self.faces.len())
            .finish()
    }
}

/// One face of a fallback font file, loaded on first use and then kept.
struct LazyFace {
    /// Shared by the faces of one collection file (TTC, OTC). The lock keeps the seek and the
    /// read of one load together.
    file: Arc<Mutex<File>>,
    index: u32,
    font: OnceLock<Font>,
}

impl LazyFace {
    fn read(&self) -> std::io::Result<Vec<u8>> {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        file.seek(SeekFrom::Start(0))?;
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        Ok(data)
    }
}

/// A [`LazyFace`] shared by every collection built from one [`FallbackFonts`].
#[derive(Clone)]
struct SharedFace(Arc<LazyFace>);

impl FontSource for SharedFace {
    fn load(&self) -> Option<Font> {
        if let Some(font) = self.0.font.get() {
            return Some(font.clone());
        }
        // A failed read is not cached, so a later compile tries again. Typst's `FontSource`
        // has no error channel; `from_paths` already read and parsed this open file.
        let data = self.0.read().ok()?;
        let font = Font::new(Bytes::new(data), self.0.index)?;
        Some(self.0.font.get_or_init(|| font).clone())
    }
}

/// A thread-safe, reusable collection of discovered and in-memory fonts.
pub struct FontCollection {
    store: FontStore,
}

impl FontCollection {
    /// Build a font collection according to `options`.
    pub fn from_options(options: &FontOptions) -> Result<Self> {
        Self::from_options_with_fallback(options, None)
    }

    /// Build a font collection according to `options`. When `options.embedded_fonts` is set,
    /// `fallback` supplies the bundled fonts in place of the `embedded-fonts` Cargo feature.
    /// With `fallback` None this is [`FontCollection::from_options`]. Errors when a font
    /// path does not exist, cannot be read, or holds no valid font.
    pub fn from_options_with_fallback(
        options: &FontOptions,
        fallback: Option<&FallbackFonts>,
    ) -> Result<Self> {
        let mut store = FontStore::new();

        // 1. User-supplied in-memory fonts take highest priority.
        for (idx, bytes) in options.font_bytes.iter().enumerate() {
            let shared = Bytes::new(bytes.clone());
            let mut found = false;
            for font in Font::iter(shared) {
                let info = font.info().clone();
                store.push((font, info));
                found = true;
            }
            if !found {
                return Err(TypstError::Font(format!(
                    "font_bytes[{idx}] does not contain a valid font"
                )));
            }
        }

        // 2. User-supplied font paths (files or directories).
        for path in &options.font_paths {
            if !path.exists() {
                return Err(TypstError::invalid_option(
                    "font_paths",
                    format!("font path does not exist: {}", path.display()),
                ));
            }
            if path.is_file() {
                let data = std::fs::read(path)?;
                let shared = Bytes::new(data);
                let mut found = false;
                for font in Font::iter(shared) {
                    let info = font.info().clone();
                    store.push((font, info));
                    found = true;
                }
                if !found {
                    return Err(TypstError::Font(format!(
                        "no valid font found in file: {}",
                        path.display()
                    )));
                }
            } else {
                #[cfg(feature = "system-fonts")]
                {
                    store.extend(typst_kit::fonts::scan(path));
                }
                #[cfg(not(feature = "system-fonts"))]
                {
                    scan_dir_fallback(path, &mut store)?;
                }
            }
        }

        // 3. System fonts.
        #[cfg(feature = "system-fonts")]
        if options.system_fonts {
            store.extend(typst_kit::fonts::system());
        }

        // 4. Bundled fallback fonts: the caller's parsed set, else Typst's embedded assets.
        if options.embedded_fonts {
            match fallback {
                Some(fallback) => store.extend(fallback.faces.iter().cloned()),
                None => {
                    #[cfg(feature = "embedded-fonts")]
                    store.extend(typst_kit::fonts::embedded());
                }
            }
        }

        Ok(Self { store })
    }

    /// Return the process-wide cached default font collection.
    pub fn shared_default() -> Arc<Self> {
        static DEFAULT: OnceLock<Arc<FontCollection>> = OnceLock::new();
        Arc::clone(DEFAULT.get_or_init(|| {
            Arc::new(
                Self::from_options(&FontOptions::default())
                    .expect("default font collection must build"),
            )
        }))
    }

    pub(crate) fn book(&self) -> &LazyHash<FontBook> {
        self.store.book()
    }

    pub(crate) fn font(&self, index: usize) -> Option<Font> {
        self.store.font(index)
    }

    /// Number of font faces registered in this collection.
    pub fn len(&self) -> usize {
        self.store
            .book()
            .families()
            .map(|(_, infos)| infos.count())
            .sum()
    }

    /// Number of distinct font families registered in this collection.
    pub fn family_count(&self) -> usize {
        self.store.book().families().count()
    }

    /// Whether no font faces are loaded.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(not(feature = "system-fonts"))]
fn scan_dir_fallback(dir: &std::path::Path, store: &mut FontStore) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            scan_dir_fallback(&path, store)?;
        } else if file_type.is_file()
            && let Some(ext) = path.extension().and_then(|e| e.to_str())
        {
            let ext = ext.to_ascii_lowercase();
            if matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc") {
                let data = std::fs::read(&path).map_err(|e| {
                    TypstError::Font(format!("cannot read font file {}: {e}", path.display()))
                })?;
                let mut found = false;
                for font in Font::iter(Bytes::new(data)) {
                    let info = font.info().clone();
                    store.push((font, info));
                    found = true;
                }
                if !found {
                    return Err(TypstError::Font(format!(
                        "no valid font found in file: {}",
                        path.display()
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Returns the raw bytes of Typst's embedded fonts when the `embedded-fonts` feature is enabled.
pub fn embedded_font_bytes() -> Vec<&'static [u8]> {
    #[cfg(feature = "embedded-fonts")]
    {
        typst_assets::fonts().collect()
    }
    #[cfg(not(feature = "embedded-fonts"))]
    {
        Vec::new()
    }
}
