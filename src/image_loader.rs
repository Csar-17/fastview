//! Un solo hilo lee el archivo y precarga los vecinos. Solo la selección llega a la GPU.
//! La decodificación animada (GIF/WebP) se ejecuta bajo demanda en un hilo secundario acotado.

use std::{
    cmp::Ordering,
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::{self, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{ColorImage, Context};
use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
    metadata::Orientation,
};

pub use crate::config::SortMode;

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const PREFETCH_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ANIM_CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_ANIM_CACHE_FRAMES: usize = 240;
const MIN_ANIM_FRAME_DELAY: Duration = Duration::from_millis(10);
const ZERO_ANIM_FRAME_DELAY: Duration = Duration::from_millis(100);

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

fn sort_paths(paths: &mut [PathBuf], mode: SortMode) {
    match mode {
        SortMode::Name => paths.sort_unstable_by(|a, b| natural_cmp(a, b)),
        SortMode::ModifiedDesc => {
            let mut keyed: Vec<(PathBuf, SystemTime)> = paths
                .iter()
                .map(|p| {
                    let mtime = fs::metadata(p)
                        .and_then(|m| m.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    (p.clone(), mtime)
                })
                .collect();
            keyed.sort_unstable_by(|(pa, ta), (pb, tb)| {
                tb.cmp(ta).then_with(|| natural_cmp(pa, pb))
            });
            for (slot, (p, _)) in paths.iter_mut().zip(keyed) {
                *slot = p;
            }
        }
    }
}

pub fn normalize_frame_delay(raw: Duration) -> Duration {
    if raw.is_zero() {
        ZERO_ANIM_FRAME_DELAY
    } else {
        raw.max(MIN_ANIM_FRAME_DELAY)
    }
}

pub struct Metadata {
    pub path: PathBuf,
    pub name: String,
    pub original_size: (u32, u32),
    pub bytes: u64,
    pub format: &'static str,
    pub is_animated: bool,
}

pub struct Decoded {
    pub meta: Metadata,
    pub pixels: DynamicImage,
}

impl Decoded {
    pub fn preview(&self, max_side: u32) -> ColorImage {
        color_image_preview(&self.pixels, max_side)
    }
}

fn color_image_preview(original: &DynamicImage, max_side: u32) -> ColorImage {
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

fn rgba_preview(rgba: RgbaImage, orientation: Orientation, max_side: u32) -> ColorImage {
    if orientation == Orientation::NoTransforms && rgba.width().max(rgba.height()) <= max_side {
        let size = [rgba.width() as usize, rgba.height() as usize];
        return ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    }
    let mut dyn_img = DynamicImage::ImageRgba8(rgba);
    if orientation != Orientation::NoTransforms {
        dyn_img.apply_orientation(orientation);
    }
    color_image_preview(&dyn_img, max_side)
}

fn decode(path: &Path, budget: Option<u64>) -> Result<Decoded, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    let bytes = file.metadata()?.len();
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let image_format = reader.format();
    let format = match image_format {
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

    let (pixels, is_animated) = match image_format {
        Some(ImageFormat::Gif) => {
            let mut buf_reader = reader.into_inner();
            buf_reader.seek(SeekFrom::Start(0))?;
            let mut decoder = GifDecoder::new(buf_reader)?;
            let (width, height) = decoder.dimensions();
            if width == 0 || height == 0 {
                return Err("Dimensiones no válidas".into());
            }
            let rgba_bytes = (u64::from(width) * u64::from(height)).saturating_mul(4);
            limits.reserve(decoder.total_bytes().max(rgba_bytes))?;
            decoder.set_limits(limits)?;
            let mut frames = decoder.into_frames();
            let first = frames
                .next()
                .ok_or("El archivo GIF no contiene fotogramas")??;
            let animated = matches!(frames.next(), Some(Ok(_)));
            (DynamicImage::ImageRgba8(first.into_buffer()), animated)
        }
        Some(ImageFormat::WebP) => {
            let mut buf_reader = reader.into_inner();
            buf_reader.seek(SeekFrom::Start(0))?;
            let mut decoder = WebPDecoder::new(buf_reader)?;
            let (width, height) = decoder.dimensions();
            if width == 0 || height == 0 {
                return Err("Dimensiones no válidas".into());
            }
            let rgba_bytes = (u64::from(width) * u64::from(height)).saturating_mul(4);
            limits.reserve(decoder.total_bytes().max(rgba_bytes))?;
            let orientation = decoder.orientation()?;
            if decoder.has_animation() {
                let mut frames = decoder.into_frames();
                let first = frames
                    .next()
                    .ok_or("El archivo WebP animado no contiene fotogramas")??;
                let animated = matches!(frames.next(), Some(Ok(_)));
                let mut img = DynamicImage::ImageRgba8(first.into_buffer());
                img.apply_orientation(orientation);
                (img, animated)
            } else {
                let mut img = DynamicImage::from_decoder(decoder)?;
                img.apply_orientation(orientation);
                (img, false)
            }
        }
        _ => {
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
            (pixels, false)
        }
    };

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
            is_animated,
        },
        pixels,
    })
}

#[derive(Default)]
struct Folder {
    paths: Vec<PathBuf>,
    index: usize,
    sort_mode: SortMode,
    cache: HashMap<usize, Arc<Decoded>>,
}

impl Folder {
    fn open(path: PathBuf, sort_mode: SortMode) -> Self {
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
        sort_paths(&mut paths, sort_mode);
        let index = paths.iter().position(|item| item == &path).unwrap_or(0);
        Self {
            paths,
            index,
            sort_mode,
            cache: HashMap::new(),
        }
    }

    fn set_sort_mode(&mut self, sort_mode: SortMode) -> bool {
        if self.sort_mode == sort_mode {
            return false;
        }
        self.sort_mode = sort_mode;
        if self.paths.is_empty() {
            return false;
        }
        let current_path = self.paths[self.index].clone();
        let old_cache = std::mem::take(&mut self.cache);
        let mut by_path: HashMap<PathBuf, Arc<Decoded>> = old_cache
            .into_iter()
            .filter_map(|(idx, img)| self.paths.get(idx).map(|p| (p.clone(), img)))
            .collect();

        sort_paths(&mut self.paths, sort_mode);
        self.index = self
            .paths
            .iter()
            .position(|item| item == &current_path)
            .unwrap_or(0);

        for (idx, path) in self.paths.iter().enumerate() {
            if let Some(img) = by_path.remove(path) {
                self.cache.insert(idx, img);
            }
        }
        true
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
    SetSortMode(SortMode),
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
    Reordered,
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
    pub fn new(ctx: Context, sort_mode: SortMode) -> io::Result<Self> {
        let (requests, jobs) = mpsc::channel();
        let (pages, results) = mpsc::channel();
        thread::Builder::new()
            .name("fastview-loader".into())
            .spawn(move || worker(ctx, sort_mode, jobs, pages))?;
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
            other => other,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingEmit {
    None,
    Image { is_reload: bool },
    Reordered,
    Empty,
}

fn worker(
    ctx: Context,
    initial_sort: SortMode,
    jobs: mpsc::Receiver<Request>,
    pages: mpsc::Sender<(u64, Page)>,
) {
    let mut folder = Folder {
        sort_mode: initial_sort,
        ..Default::default()
    };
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
        let mut emit = PendingEmit::None;
        loop {
            match job.selection {
                Selection::Open(path) => {
                    folder = Folder::open(path, folder.sort_mode);
                    emit = PendingEmit::Image { is_reload: false };
                }
                Selection::RefreshSaved(path) => {
                    folder = Folder::open(path, folder.sort_mode);
                    emit = PendingEmit::Image { is_reload: true };
                }
                Selection::RemoveDeleted(path) => {
                    if folder.remove(&path) {
                        emit = if folder.paths.is_empty() {
                            PendingEmit::Empty
                        } else {
                            PendingEmit::Image { is_reload: false }
                        };
                    }
                }
                Selection::Step(delta) if !folder.paths.is_empty() => {
                    folder.index = folder.relative(delta);
                    emit = PendingEmit::Image { is_reload: false };
                }
                Selection::Step(_) => {}
                Selection::SetSortMode(mode) => {
                    if folder.set_sort_mode(mode) && emit == PendingEmit::None {
                        emit = PendingEmit::Reordered;
                    }
                }
            }
            let Ok(next) = jobs.try_recv() else { break };
            job = next;
        }
        if folder.paths.is_empty() {
            pending.clear();
            if emit == PendingEmit::Empty {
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
        if emit == PendingEmit::None {
            continue;
        }
        pending = folder.neighbors();
        let content = match emit {
            PendingEmit::Reordered => PageContent::Reordered,
            PendingEmit::Image { is_reload } => match folder.current() {
                Ok(decoded) => {
                    let preview = decoded.preview(job.max_side);
                    PageContent::Image {
                        decoded,
                        preview,
                        is_reload,
                    }
                }
                Err(err) => PageContent::Error(err),
            },
            PendingEmit::Empty | PendingEmit::None => unreachable!(),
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

pub struct AnimFrame {
    pub image: ColorImage,
    pub delay: Duration,
}

#[derive(Default)]
struct AnimControl {
    paused: bool,
    stopped: bool,
}

enum AnimMsg {
    Frame { frame: AnimFrame, cacheable: bool },
    StreamingMode,
    EndCached,
    Error(String),
}

pub enum AnimationTick<'a> {
    Idle,
    Frame(&'a ColorImage),
    Error(String),
}

pub struct AnimationPlayer {
    control: Arc<(Mutex<AnimControl>, Condvar)>,
    receiver: mpsc::Receiver<AnimMsg>,
    cached_frames: Vec<AnimFrame>,
    stream_queue: VecDeque<AnimFrame>,
    last_stream_frame: Option<ColorImage>,
    fully_cached: bool,
    streaming_mode: bool,
    initialized: bool,
    playing: bool,
    current_index: usize,
    current_delay: Duration,
    next_frame_at: Instant,
    pending_error: Option<String>,
}

impl AnimationPlayer {
    pub fn start(ctx: &Context, path: PathBuf, max_side: u32) -> io::Result<Self> {
        let control = Arc::new((Mutex::new(AnimControl::default()), Condvar::new()));
        let (tx, rx) = mpsc::sync_channel(3);
        let worker_control = Arc::clone(&control);
        let worker_ctx = ctx.clone();
        thread::Builder::new()
            .name("fastview-anim".into())
            .spawn(move || animation_worker(worker_ctx, path, max_side, worker_control, tx))?;

        Ok(Self {
            control,
            receiver: rx,
            cached_frames: Vec::new(),
            stream_queue: VecDeque::new(),
            last_stream_frame: None,
            fully_cached: false,
            streaming_mode: false,
            initialized: false,
            playing: true,
            current_index: 0,
            current_delay: ZERO_ANIM_FRAME_DELAY,
            next_frame_at: Instant::now(),
            pending_error: None,
        })
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn set_playing(&mut self, playing: bool, ctx: &Context) {
        if self.playing == playing {
            return;
        }
        self.playing = playing;
        let (lock, cvar) = &*self.control;
        if let Ok(mut ctrl) = lock.lock() {
            ctrl.paused = !playing;
            cvar.notify_all();
        }
        if playing {
            self.next_frame_at = Instant::now();
            ctx.request_repaint();
        }
    }

    pub fn tick(&mut self, ctx: &Context) -> AnimationTick<'_> {
        while let Ok(msg) = self.receiver.try_recv() {
            match msg {
                AnimMsg::Frame { frame, cacheable } => {
                    if !self.initialized {
                        self.initialized = true;
                        self.current_delay = frame.delay;
                        self.next_frame_at = Instant::now() + frame.delay;
                        if self.playing {
                            ctx.request_repaint_after(frame.delay);
                        }
                    }
                    if cacheable && !self.streaming_mode {
                        self.cached_frames.push(frame);
                    } else {
                        self.stream_queue.push_back(frame);
                    }
                }
                AnimMsg::StreamingMode => {
                    self.streaming_mode = true;
                    let mut remaining = VecDeque::new();
                    if self.current_index + 1 < self.cached_frames.len() {
                        for frame in self.cached_frames.drain(self.current_index + 1..) {
                            remaining.push_back(frame);
                        }
                    }
                    self.cached_frames.clear();
                    self.cached_frames.shrink_to_fit();
                    remaining.append(&mut self.stream_queue);
                    self.stream_queue = remaining;
                }
                AnimMsg::EndCached => {
                    self.fully_cached = true;
                }
                AnimMsg::Error(err) => {
                    self.playing = false;
                    self.pending_error = Some(err);
                }
            }
        }

        if let Some(err) = self.pending_error.take() {
            return AnimationTick::Error(err);
        }

        if !self.playing {
            return AnimationTick::Idle;
        }

        let now = Instant::now();
        if self.fully_cached && !self.cached_frames.is_empty() {
            if now >= self.next_frame_at {
                self.current_index = (self.current_index + 1) % self.cached_frames.len();
                let delay = self.cached_frames[self.current_index].delay;
                self.current_delay = delay;
                self.next_frame_at = now + delay;
                ctx.request_repaint_after(delay);
                return AnimationTick::Frame(&self.cached_frames[self.current_index].image);
            }
            ctx.request_repaint_after(self.next_frame_at.saturating_duration_since(now));
            return AnimationTick::Idle;
        }

        if !self.streaming_mode {
            if self.initialized
                && now >= self.next_frame_at
                && self.current_index + 1 < self.cached_frames.len()
            {
                self.current_index += 1;
                let delay = self.cached_frames[self.current_index].delay;
                self.current_delay = delay;
                self.next_frame_at = now + delay;
                ctx.request_repaint_after(delay);
                return AnimationTick::Frame(&self.cached_frames[self.current_index].image);
            }
            if self.initialized && now < self.next_frame_at {
                ctx.request_repaint_after(self.next_frame_at.saturating_duration_since(now));
            }
            return AnimationTick::Idle;
        }

        if self.initialized && now >= self.next_frame_at {
            if let Some(next) = self.stream_queue.pop_front() {
                self.current_delay = next.delay;
                self.next_frame_at = now + next.delay;
                self.last_stream_frame = Some(next.image);
                ctx.request_repaint_after(next.delay);
                if let Some(img) = &self.last_stream_frame {
                    return AnimationTick::Frame(img);
                }
            }
        } else if self.initialized {
            ctx.request_repaint_after(self.next_frame_at.saturating_duration_since(now));
        }
        AnimationTick::Idle
    }
}

impl Drop for AnimationPlayer {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.control;
        if let Ok(mut ctrl) = lock.lock() {
            ctrl.stopped = true;
            cvar.notify_all();
        }
    }
}

fn wait_if_paused_or_stopped(control: &(Mutex<AnimControl>, Condvar)) -> bool {
    let (lock, cvar) = control;
    let Ok(mut guard) = lock.lock() else {
        return false;
    };
    while guard.paused && !guard.stopped {
        guard = match cvar.wait(guard) {
            Ok(g) => g,
            Err(_) => return false,
        };
    }
    !guard.stopped
}

fn open_animation_frames(
    path: &Path,
) -> Result<(image::Frames<'static>, Orientation), Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let format = reader.format();
    let mut buf_reader = reader.into_inner();
    buf_reader.seek(SeekFrom::Start(0))?;
    match format {
        Some(ImageFormat::Gif) => {
            let mut decoder = GifDecoder::new(buf_reader)?;
            decoder.set_limits(Limits::default())?;
            Ok((decoder.into_frames(), Orientation::NoTransforms))
        }
        Some(ImageFormat::WebP) => {
            let mut decoder = WebPDecoder::new(buf_reader)?;
            let orientation = decoder.orientation()?;
            Ok((decoder.into_frames(), orientation))
        }
        _ => Err("Formato sin soporte de animación".into()),
    }
}

fn animation_worker(
    ctx: Context,
    path: PathBuf,
    max_side: u32,
    control: Arc<(Mutex<AnimControl>, Condvar)>,
    tx: mpsc::SyncSender<AnimMsg>,
) {
    let mut streaming = false;
    let mut cached_bytes: usize = 0;
    let mut cached_count: usize = 0;

    loop {
        if !wait_if_paused_or_stopped(&control) {
            break;
        }
        let (frames, orientation) = match open_animation_frames(&path) {
            Ok(res) => res,
            Err(err) => {
                let _ = tx.send(AnimMsg::Error(format!("Error al animar · {err}")));
                ctx.request_repaint();
                break;
            }
        };

        let mut sent_any = false;
        for frame_res in frames {
            if !wait_if_paused_or_stopped(&control) {
                return;
            }
            let frame = match frame_res {
                Ok(f) => f,
                Err(err) => {
                    if !sent_any {
                        let _ = tx.send(AnimMsg::Error(format!("Error al animar · {err}")));
                        ctx.request_repaint();
                        return;
                    }
                    break;
                }
            };
            let delay = normalize_frame_delay(Duration::from(frame.delay()));
            let image = rgba_preview(frame.into_buffer(), orientation, max_side);
            let frame_bytes = image.pixels().len().saturating_mul(4);

            let cacheable = if !streaming
                && cached_count < MAX_ANIM_CACHE_FRAMES
                && cached_bytes.saturating_add(frame_bytes) <= MAX_ANIM_CACHE_BYTES
            {
                cached_bytes += frame_bytes;
                cached_count += 1;
                true
            } else {
                if !streaming {
                    streaming = true;
                    if tx.send(AnimMsg::StreamingMode).is_err() {
                        return;
                    }
                }
                false
            };

            if tx
                .send(AnimMsg::Frame {
                    frame: AnimFrame { image, delay },
                    cacheable,
                })
                .is_err()
            {
                return;
            }
            sent_any = true;
            ctx.request_repaint();
        }

        if !sent_any {
            let _ = tx.send(AnimMsg::Error(
                "La animación no tiene fotogramas".to_owned(),
            ));
            ctx.request_repaint();
            break;
        }
        if !streaming {
            let _ = tx.send(AnimMsg::EndCached);
            ctx.request_repaint();
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{
        Delay, Frame, GenericImageView, ImageEncoder, Rgba, codecs::gif::GifEncoder,
        codecs::jpeg::JpegEncoder, codecs::webp::WebPEncoder,
    };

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
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sorts_by_modified_desc_versus_natural_name_and_preserves_selection() {
        use std::fs::FileTimes;

        let dir = Fixture::new("sort-date");
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let specs = [
            ("b_old.png", base + Duration::from_secs(10)),
            ("a_mid.png", base + Duration::from_secs(20)),
            ("c_new.png", base + Duration::from_secs(30)),
        ];
        for (name, mtime) in specs {
            let path = dir.0.join(name);
            DynamicImage::new_rgb8(4, 4).save(&path).unwrap();
            let file = File::options().write(true).open(&path).unwrap();
            file.set_times(FileTimes::new().set_modified(mtime))
                .unwrap();
        }

        let mut folder = Folder::open(dir.0.join("a_mid.png"), SortMode::Name);
        let by_name: Vec<_> = folder
            .paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(by_name, vec!["a_mid.png", "b_old.png", "c_new.png"]);
        assert_eq!(folder.index, 0);

        folder.current().unwrap();
        for idx in folder.neighbors() {
            folder.prefetch(idx);
        }
        assert_eq!(folder.cache.len(), 3);

        assert!(folder.set_sort_mode(SortMode::ModifiedDesc));
        let by_date: Vec<_> = folder
            .paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(by_date, vec!["c_new.png", "a_mid.png", "b_old.png"]);
        assert_eq!(folder.index, 1);
        assert_eq!(folder.current().unwrap().meta.name, "a_mid.png");
    }

    #[test]
    fn detects_animated_gif_and_static_gif() {
        let dir = Fixture::new("anim-gif");
        let anim_path = dir.0.join("anim.gif");
        {
            let file = File::create(&anim_path).unwrap();
            let mut enc = GifEncoder::new(file);
            let f1 = Frame::from_parts(
                RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(60, 1),
            );
            let f2 = Frame::from_parts(
                RgbaImage::from_pixel(4, 4, Rgba([0, 255, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(120, 1),
            );
            enc.encode_frames([f1, f2]).unwrap();
        }
        let decoded_anim = decode(&anim_path, None).unwrap();
        assert_eq!(decoded_anim.meta.format, "GIF");
        assert!(decoded_anim.meta.is_animated);

        let static_path = dir.0.join("single.gif");
        DynamicImage::new_rgba8(4, 4).save(&static_path).unwrap();
        let decoded_static = decode(&static_path, None).unwrap();
        assert_eq!(decoded_static.meta.format, "GIF");
        assert!(!decoded_static.meta.is_animated);

        assert_eq!(
            normalize_frame_delay(Duration::ZERO),
            Duration::from_millis(100)
        );
        assert_eq!(
            normalize_frame_delay(Duration::from_millis(3)),
            Duration::from_millis(10)
        );
        assert_eq!(
            normalize_frame_delay(Duration::from_millis(60)),
            Duration::from_millis(60)
        );
    }

    fn build_two_frame_animated_webp() -> Vec<u8> {
        let mut frame1_webp = Vec::new();
        let img1 = RgbaImage::from_pixel(2, 2, Rgba([255, 0, 0, 255]));
        WebPEncoder::new_lossless(&mut frame1_webp)
            .encode(img1.as_raw(), 2, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
        let mut frame2_webp = Vec::new();
        let img2 = RgbaImage::from_pixel(2, 2, Rgba([0, 0, 255, 255]));
        WebPEncoder::new_lossless(&mut frame2_webp)
            .encode(img2.as_raw(), 2, 2, image::ExtendedColorType::Rgba8)
            .unwrap();

        // Extrae el subchunk VP8L/VP8 dentro de un WebP simple (RIFF + size + WEBP + chunk).
        let chunk1 = &frame1_webp[12..];
        let chunk2 = &frame2_webp[12..];

        let mut body = Vec::new();
        body.extend_from_slice(b"WEBP");
        // VP8X: flags=0x12 (alpha + animation), width-1=1 (3 bytes LE), height-1=1 (3 bytes LE)
        body.extend_from_slice(b"VP8X");
        body.extend_from_slice(&10u32.to_le_bytes());
        body.extend_from_slice(&[0x12, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        // ANIM: bgra(4) + loop_count(2)
        body.extend_from_slice(b"ANIM");
        body.extend_from_slice(&6u32.to_le_bytes());
        body.extend_from_slice(&[0, 0, 0, 0, 0, 0]);

        for (chunk, dur_ms) in [(chunk1, 50u32), (chunk2, 80u32)] {
            let mut anmf = Vec::new();
            anmf.extend_from_slice(&[0, 0, 0, 0, 0, 0]); // x, y
            anmf.extend_from_slice(&[1, 0, 0, 1, 0, 0]); // w-1, h-1
            anmf.extend_from_slice(&dur_ms.to_le_bytes()[..3]);
            anmf.push(0); // flags
            anmf.extend_from_slice(chunk);
            let pad = anmf.len() % 2;
            body.extend_from_slice(b"ANMF");
            body.extend_from_slice(&(anmf.len() as u32).to_le_bytes());
            body.extend_from_slice(&anmf);
            if pad == 1 {
                body.push(0);
            }
        }

        let mut riff = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(body.len() as u32).to_le_bytes());
        riff.extend_from_slice(&body);
        riff
    }

    #[test]
    fn detects_animated_webp_and_static_webp() {
        let dir = Fixture::new("anim-webp");
        let anim_path = dir.0.join("anim.webp");
        fs::write(&anim_path, build_two_frame_animated_webp()).unwrap();

        let decoded_anim = decode(&anim_path, None).unwrap();
        assert_eq!(decoded_anim.meta.format, "WebP");
        assert!(decoded_anim.meta.is_animated);
        assert_eq!(decoded_anim.meta.original_size, (2, 2));

        let static_path = dir.0.join("static.webp");
        DynamicImage::new_rgba8(4, 4).save(&static_path).unwrap();
        let decoded_static = decode(&static_path, None).unwrap();
        assert_eq!(decoded_static.meta.format, "WebP");
        assert!(!decoded_static.meta.is_animated);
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
        assert!(!decoded.meta.is_animated);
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
        let mut folder = Folder::open(dir.0.join("img2.gif"), SortMode::Name);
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
        let mut loader = ImageLoader::new(Context::default(), SortMode::Name).unwrap();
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
        let mut folder = Folder::open(dir.0.join("2.png"), SortMode::Name);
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

    #[test]
    fn animation_player_decodes_frames_and_pauses_cleanly() {
        let dir = Fixture::new("anim-player");
        let anim_path = dir.0.join("anim.gif");
        {
            let file = File::create(&anim_path).unwrap();
            let mut enc = GifEncoder::new(file);
            let f1 = Frame::from_parts(
                RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(20, 1),
            );
            let f2 = Frame::from_parts(
                RgbaImage::from_pixel(4, 4, Rgba([0, 255, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(20, 1),
            );
            enc.encode_frames([f1, f2]).unwrap();
        }
        let ctx = Context::default();
        let mut player = AnimationPlayer::start(&ctx, anim_path, 512).unwrap();
        assert!(player.is_playing());
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut saw_frame = false;
        while Instant::now() < deadline {
            match player.tick(&ctx) {
                AnimationTick::Frame(img) => {
                    assert_eq!(img.resolution(), [4, 4]);
                    saw_frame = true;
                    break;
                }
                AnimationTick::Error(e) => panic!("Error inesperado en animación: {e}"),
                AnimationTick::Idle => thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(saw_frame, "Debe entregar al menos un fotograma animado");
        player.set_playing(false, &ctx);
        assert!(!player.is_playing());
        assert!(matches!(player.tick(&ctx), AnimationTick::Idle));
    }
}
