//! Un solo hilo lee el archivo y precarga los vecinos. Solo la selección llega a la GPU.

use std::{
    cmp::Ordering,
    collections::HashMap,
    fs::{self, File},
    io::{self, BufReader},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

use eframe::egui::{ColorImage, Context};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const PREFETCH_BYTES: u64 = 128 * 1024 * 1024;

fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        EXTENSIONS
            .iter()
            .any(|candidate| ext.eq_ignore_ascii_case(candidate))
    })
}

// Compara tramos numéricos por longitud y luego por valor, sin desbordar un entero.
fn natural_cmp(left: &Path, right: &Path) -> Ordering {
    fn name(path: &Path) -> &[u8] {
        path.file_name().unwrap_or_default().as_encoded_bytes()
    }
    let (mut a, mut b) = (name(left), name(right));
    while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let (na, tail_a) = digits(a);
            let (nb, tail_b) = digits(b);
            (a, b) = (tail_a, tail_b);
            na.len().cmp(&nb.len()).then_with(|| na.cmp(nb))
        } else {
            (a, b) = (&a[1..], &b[1..]);
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len()).then_with(|| left.cmp(right))
}

fn digits(bytes: &[u8]) -> (&[u8], &[u8]) {
    let end = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    let start = bytes[..end].iter().take_while(|&&b| b == b'0').count();
    (&bytes[start..end], &bytes[end..])
}

pub struct Metadata {
    pub path: PathBuf,
    pub name: String,
    pub original_size: (u32, u32),
    pub bytes: u64,
    pub format: &'static str,
}

pub struct Decoded {
    pub meta: Metadata,
    pub pixels: DynamicImage,
}

impl Decoded {
    pub fn preview(&self, max_side: u32) -> ColorImage {
        let original = &self.pixels;
        let reduced;
        let image = if original.width().max(original.height()) > max_side {
            reduced = original.thumbnail(max_side, max_side);
            &reduced
        } else {
            original
        };
        let size = [image.width() as usize, image.height() as usize];
        match image {
            DynamicImage::ImageRgb8(rgb) => ColorImage::from_rgb(size, rgb),
            DynamicImage::ImageLuma8(gray) => ColorImage::from_gray(size, gray),
            DynamicImage::ImageRgba8(rgba) => ColorImage::from_rgba_unmultiplied(size, rgba),
            _ => ColorImage::from_rgba_unmultiplied(size, &image.to_rgba8()),
        }
    }
}

fn decode(path: &Path, budget: Option<u64>) -> Result<Decoded, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    let bytes = file.metadata()?.len();
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let format = match reader.format() {
        Some(ImageFormat::Png) => "PNG",
        Some(ImageFormat::Jpeg) => "JPEG",
        Some(ImageFormat::Gif) => "GIF",
        Some(ImageFormat::WebP) => "WebP",
        Some(ImageFormat::Bmp) => "BMP",
        _ => return Err("Formato desconocido o archivo dañado".into()),
    };
    let mut limits = Limits::default();
    if let Some(bytes) = budget {
        limits.max_alloc = Some(bytes);
    }
    // Algunos decodificadores copian el archivo completo al leer su cabecera.
    if limits.max_alloc.is_some_and(|limit| bytes > limit) {
        return Err("El archivo supera el límite de memoria".into());
    }
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err("Dimensiones no válidas".into());
    }
    // into_decoder no reserva el búfer de salida como lo hace ImageReader::decode.
    let rgba_bytes = (u64::from(width) * u64::from(height)).saturating_mul(4);
    limits.reserve(decoder.total_bytes().max(rgba_bytes))?;
    let orientation = decoder.orientation()?;
    let mut pixels = DynamicImage::from_decoder(decoder)?;
    pixels.apply_orientation(orientation);
    let oriented_size = (pixels.width(), pixels.height());
    Ok(Decoded {
        meta: Metadata {
            path: path.to_owned(),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            original_size: oriented_size,
            bytes,
            format,
        },
        pixels,
    })
}

#[derive(Default)]
struct Folder {
    paths: Vec<PathBuf>,
    index: usize,
    cache: HashMap<usize, Arc<Decoded>>,
}

impl Folder {
    fn open(path: PathBuf) -> Self {
        // Aunque no se pueda enumerar la carpeta, aún se puede intentar abrir el archivo.
        let mut paths = vec![path.clone()];
        if let Some(parent) = path.parent()
            && let Ok(entries) = fs::read_dir(parent)
        {
            for entry in entries.flatten() {
                let sibling = entry.path();
                if supported(&sibling)
                    && !entry
                        .file_name()
                        .eq_ignore_ascii_case(path.file_name().unwrap_or_default())
                    && entry.file_type().is_ok_and(|kind| kind.is_file())
                {
                    paths.push(sibling);
                }
            }
        }
        paths.sort_unstable_by(|a, b| natural_cmp(a, b));
        let index = paths.iter().position(|item| item == &path).unwrap_or(0);
        Self {
            paths,
            index,
            cache: HashMap::new(),
        }
    }

    fn relative(&self, delta: isize) -> usize {
        (self.index as isize + delta).rem_euclid(self.paths.len() as isize) as usize
    }

    fn current(&mut self) -> Result<Arc<Decoded>, String> {
        let path = &self.paths[self.index];
        if let Some(image) = self.cache.get(&self.index) {
            return Ok(Arc::clone(image));
        }
        let image = Arc::new(decode(path, None).map_err(|err| {
            format!(
                "{} · {err}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        })?);
        self.cache.insert(self.index, Arc::clone(&image));
        Ok(image)
    }

    fn neighbors(&mut self) -> Vec<usize> {
        let mut indices = vec![self.relative(-1), self.relative(1)];
        indices.dedup();
        // La imagen anterior puede ser demasiado grande para conservarla como vecina.
        let mut budget = PREFETCH_BYTES;
        self.cache.retain(|key, item| {
            if *key == self.index {
                return true;
            }
            let bytes = item.pixels.as_bytes().len() as u64;
            if indices.contains(key) && bytes <= budget {
                budget -= bytes;
                return true;
            }
            false
        });
        indices.retain(|key| *key != self.index && !self.cache.contains_key(key));
        indices
    }

    fn prefetch(&mut self, index: usize) {
        if index >= self.paths.len() {
            return;
        }
        let used: u64 = self
            .cache
            .iter()
            .filter(|(key, _)| **key != self.index)
            .map(|(_, item)| item.pixels.as_bytes().len() as u64)
            .sum();
        let budget = PREFETCH_BYTES.saturating_sub(used);
        // Si falla una precarga, se reintentará al seleccionar ese archivo.
        if budget > 0
            && let Ok(image) = decode(&self.paths[index], Some(budget))
        {
            self.cache.insert(index, Arc::new(image));
        }
    }

    fn remove(&mut self, deleted_path: &Path) -> bool {
        let Some(removed) = self.paths.iter().position(|item| {
            item == deleted_path
                || item
                    .as_os_str()
                    .eq_ignore_ascii_case(deleted_path.as_os_str())
        }) else {
            return false;
        };
        let old_len = self.paths.len();
        self.paths.remove(removed);
        let old_cache = std::mem::take(&mut self.cache);
        for (key, value) in old_cache {
            if key < removed {
                self.cache.insert(key, value);
            } else if key > removed {
                self.cache.insert(key - 1, value);
            }
        }
        self.index = next_index_after_removal(old_len, self.index, removed).unwrap_or(0);
        true
    }
}

pub fn next_index_after_removal(len: usize, current: usize, removed: usize) -> Option<usize> {
    if len <= 1 || removed >= len {
        return None;
    }
    let next = if current == removed {
        if removed + 1 < len {
            removed
        } else {
            removed - 1
        }
    } else if current > removed {
        current - 1
    } else {
        current
    };
    Some(next)
}

#[derive(Clone)]
pub enum Selection {
    Open(PathBuf),
    RefreshSaved(PathBuf),
    RemoveDeleted(PathBuf),
    Step(isize),
}

struct Request {
    id: u64,
    selection: Selection,
    max_side: u32,
}

pub enum PageContent {
    Image {
        decoded: Arc<Decoded>,
        preview: ColorImage,
        is_reload: bool,
    },
    Empty,
    Error(String),
}

pub struct Page {
    pub position: usize,
    pub count: usize,
    pub content: PageContent,
}

pub struct ImageLoader {
    requests: mpsc::Sender<Request>,
    results: mpsc::Receiver<(u64, Page)>,
    latest: u64,
}

impl ImageLoader {
    pub fn new(ctx: Context) -> io::Result<Self> {
        let (requests, jobs) = mpsc::channel();
        let (pages, results) = mpsc::channel();
        thread::Builder::new()
            .name("fastview-loader".into())
            .spawn(move || worker(ctx, jobs, pages))?;
        Ok(Self {
            requests,
            results,
            latest: 0,
        })
    }

    pub fn request(&mut self, selection: Selection, max_side: usize) -> Result<(), String> {
        let selection = match selection {
            Selection::Open(path) => {
                if !supported(&path) {
                    return Err("Elige una imagen PNG, JPEG, GIF, WebP o BMP".into());
                }
                Selection::Open(std::path::absolute(path).map_err(|e| e.to_string())?)
            }
            Selection::RefreshSaved(path) => {
                if !supported(&path) {
                    return Err("Elige una imagen PNG, JPEG, GIF, WebP o BMP".into());
                }
                Selection::RefreshSaved(std::path::absolute(path).map_err(|e| e.to_string())?)
            }
            Selection::RemoveDeleted(path) => {
                Selection::RemoveDeleted(std::path::absolute(path).map_err(|e| e.to_string())?)
            }
            step => step,
        };
        self.latest += 1;
        self.requests
            .send(Request {
                id: self.latest,
                selection,
                max_side: max_side.clamp(1, u32::MAX as usize) as u32,
            })
            .map_err(|_| "No se pudo iniciar la carga".to_owned())
    }

    pub fn poll(&self) -> Option<Page> {
        // Ignora respuestas antiguas si el usuario ya ha avanzado a otra imagen.
        self.results
            .try_iter()
            .find_map(|(id, page)| (id == self.latest).then_some(page))
    }
}

fn worker(ctx: Context, jobs: mpsc::Receiver<Request>, pages: mpsc::Sender<(u64, Page)>) {
    let mut folder = Folder::default();
    let mut pending = Vec::new();
    loop {
        let mut job = match jobs.try_recv() {
            Ok(job) => job,
            Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {
                if let Some(index) = pending.pop() {
                    folder.prefetch(index);
                    continue;
                }
                let Ok(job) = jobs.recv() else { break };
                job
            }
        };
        // Acumula pulsaciones rápidas y da prioridad a la selección sobre las precargas.
        let mut is_reload = false;
        let mut saw_remove = false;
        loop {
            match job.selection {
                Selection::Open(path) => {
                    is_reload = false;
                    saw_remove = false;
                    folder = Folder::open(path);
                }
                Selection::RefreshSaved(path) => {
                    is_reload = true;
                    saw_remove = false;
                    folder = Folder::open(path);
                }
                Selection::RemoveDeleted(path) => {
                    is_reload = false;
                    saw_remove = folder.remove(&path) || saw_remove;
                }
                Selection::Step(delta) if !folder.paths.is_empty() => {
                    is_reload = false;
                    folder.index = folder.relative(delta);
                }
                Selection::Step(_) => {}
            }
            let Ok(next) = jobs.try_recv() else { break };
            job = next;
        }
        if folder.paths.is_empty() {
            pending.clear();
            if saw_remove {
                let page = Page {
                    position: 0,
                    count: 0,
                    content: PageContent::Empty,
                };
                if pages.send((job.id, page)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
            continue;
        }
        pending = folder.neighbors();
        let content = match folder.current() {
            Ok(decoded) => {
                let preview = decoded.preview(job.max_side);
                PageContent::Image {
                    decoded,
                    preview,
                    is_reload,
                }
            }
            Err(err) => PageContent::Error(err),
        };
        let page = Page {
            position: folder.index + 1,
            count: folder.paths.len(),
            content,
        };
        if pages.send((job.id, page)).is_err() {
            break;
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, ImageEncoder, codecs::jpeg::JpegEncoder};
    use std::time::Duration;

    #[test]
    fn filters_extensions_case_insensitively() {
        for name in ["a.PNG", "b.jPg", "c.JPEG", "d.gif", "e.WeBp", "f.BMP"] {
            assert!(supported(Path::new(name)), "{name}");
        }
        for name in ["a.avif", "b", "c.png.txt", "d.tiff", ".jpg", "e.svg"] {
            assert!(!supported(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn sorts_numeric_runs_without_integer_overflow() {
        let mut paths = [
            "img10.png",
            "IMG2.png",
            "img1.png",
            "img2-10.png",
            "img2-3.png",
            "img999999999999999999999999999999.png",
        ]
        .map(Path::new);
        paths.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            paths,
            [
                "img1.png",
                "img2-3.png",
                "img2-10.png",
                "IMG2.png",
                "img10.png",
                "img999999999999999999999999999999.png",
            ]
            .map(Path::new)
        );
        assert!(natural_cmp(Path::new("x0002.png"), Path::new("x10.png")).is_lt());
    }

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("test-{name}-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn applies_exif_before_scaling_only_the_preview() {
        let dir = Fixture::new("exif");
        let path = dir.0.join("foto de cámara.jpg");
        // TIFF little-endian: un campo Orientation (0x0112) con valor 6.
        let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new(&mut jpeg);
        encoder.set_exif_metadata(exif.to_vec()).unwrap();
        encoder.encode_image(&image::RgbImage::new(80, 40)).unwrap();
        fs::write(&path, &jpeg).unwrap();

        let decoded = decode(&path, None).unwrap();
        assert_eq!(decoded.meta.original_size, (40, 80));
        assert_eq!(decoded.meta.bytes, jpeg.len() as u64);
        assert_eq!(decoded.meta.format, "JPEG");
        assert_eq!(decoded.preview(20).resolution(), [10, 20]);
        assert_eq!(decoded.pixels.dimensions(), (40, 80));
        assert_eq!(fs::read(path).unwrap(), jpeg);
    }

    #[test]
    fn reads_only_siblings_and_keeps_the_two_neighbors() {
        let dir = Fixture::new("gallery");
        for name in ["img1.png", "img2.gif", "img10.webp", "img11.bmp"] {
            let path = dir.0.join(name);
            DynamicImage::new_rgba8(16, 8).save(&path).unwrap();
            assert_eq!(decode(&path, None).unwrap().pixels.dimensions(), (16, 8));
        }
        fs::create_dir(dir.0.join("folder.png")).unwrap();
        fs::write(dir.0.join("folder.png/hidden.png"), []).unwrap();
        fs::write(dir.0.join("notes.txt"), []).unwrap();
        let mut folder = Folder::open(dir.0.join("img2.gif"));
        assert_eq!((folder.index, folder.paths.len()), (1, 4));
        folder.current().unwrap();
        for index in folder.neighbors() {
            folder.prefetch(index);
        }
        assert_eq!(folder.cache.len(), 3);
        let cached = Arc::clone(&folder.cache[&2]);
        folder.index = folder.relative(1);
        assert!(Arc::ptr_eq(&folder.current().unwrap(), &cached));
        assert_eq!(cached.meta.name, "img10.webp");
        for index in folder.neighbors() {
            folder.prefetch(index);
        }
        assert_eq!(folder.cache.len(), 3);
        assert!(!folder.cache.contains_key(&0));
    }

    #[test]
    #[cfg(windows)]
    fn locked_file_returns_an_error() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = Fixture::new("locked");
        let path = dir.0.join("locked.png");
        DynamicImage::new_rgb8(12, 6).save(&path).unwrap();
        let lock = File::options()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(decode(&path, None).is_err());
        drop(lock);
        assert!(decode(&path, None).is_ok());
    }

    #[test]
    fn worker_recovers_after_a_truncated_file() {
        let dir = Fixture::new("worker");
        let broken = dir.0.join("1.png");
        fs::write(&broken, b"\x89PNG\r\n\x1a\n").unwrap();
        DynamicImage::new_rgb8(12, 6)
            .save(dir.0.join("2.png"))
            .unwrap();
        let mut loader = ImageLoader::new(Context::default()).unwrap();
        let timeout = Duration::from_secs(5);
        loader.request(Selection::Open(broken), 8).unwrap();
        let (_, first) = loader.results.recv_timeout(timeout).unwrap();
        assert!(matches!(first.content, PageContent::Error(_)));
        loader.request(Selection::Step(1), 8).unwrap();
        let (_, second) = loader.results.recv_timeout(timeout).unwrap();
        assert_eq!((second.position, second.count), (2, 2));
        match second.content {
            PageContent::Image { preview, .. } => assert_eq!(preview.resolution(), [8, 4]),
            _ => panic!("Se esperaba imagen válida tras avanzar"),
        }
    }

    #[test]
    fn computes_next_index_after_removing_first_middle_last_and_only_image() {
        assert_eq!(next_index_after_removal(4, 0, 0), Some(0));
        assert_eq!(next_index_after_removal(4, 1, 1), Some(1));
        assert_eq!(next_index_after_removal(4, 3, 3), Some(2));
        assert_eq!(next_index_after_removal(1, 0, 0), None);
        assert_eq!(next_index_after_removal(0, 0, 0), None);
        assert_eq!(next_index_after_removal(3, 2, 0), Some(1));
    }

    #[test]
    fn folder_remove_purges_deleted_entry_and_reindexes_cache() {
        let dir = Fixture::new("remove");
        for name in ["1.png", "2.png", "3.png"] {
            DynamicImage::new_rgb8(8, 8).save(dir.0.join(name)).unwrap();
        }
        let mut folder = Folder::open(dir.0.join("2.png"));
        folder.current().unwrap();
        for idx in folder.neighbors() {
            folder.prefetch(idx);
        }
        assert_eq!(folder.cache.len(), 3);

        // Borrar intermedia ("2.png", índice 1): debe avanzar a "3.png" (nuevo índice 1).
        assert!(folder.remove(&dir.0.join("2.png")));
        assert_eq!(folder.paths.len(), 2);
        assert_eq!(folder.index, 1);
        assert_eq!(folder.cache.len(), 2);
        assert_eq!(folder.current().unwrap().meta.name, "3.png");

        // Borrar última ("3.png", índice 1): debe retroceder a "1.png" (índice 0).
        assert!(folder.remove(&dir.0.join("3.png")));
        assert_eq!(folder.paths.len(), 1);
        assert_eq!(folder.index, 0);
        assert_eq!(folder.current().unwrap().meta.name, "1.png");

        // Borrar única ("1.png"): deja la carpeta vacía y limpia la caché.
        assert!(folder.remove(&dir.0.join("1.png")));
        assert!(folder.paths.is_empty());
        assert!(folder.cache.is_empty());
    }
}
