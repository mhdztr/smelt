//! Minimalist Foundry TUI state, directory loading, background melting, and
//! live localhost web UI toggle.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Instant;

use ratatui::layout::Rect;
use smelt_core::{Format, assess_fidelity, read_document, reader_for, writer_for};
use smelt_detect::detect_path;

use crate::commands::diff;
use crate::commands::ui_server::{self, BackgroundServer};
use crate::tui::art::CrucibleMood;
use crate::tui::motion::CrucibleMotion;
use crate::tui::theme::Palette;

/// Canonical target formats displayed along the minimalist rail.
pub const TARGET_FORMATS: [Format; 20] = [
    Format::Html,
    Format::Pdf,
    Format::Docx,
    Format::Odt,
    Format::Xlsx,
    Format::Ods,
    Format::Pptx,
    Format::Odp,
    Format::Epub,
    Format::Rtf,
    Format::Markdown,
    Format::Text,
    Format::Csv,
    Format::Tsv,
    Format::Json,
    Format::Latex,
    Format::Man,
    Format::Org,
    Format::Rst,
    Format::AsciiDoc,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub format: Format,
}

#[derive(Debug, Clone)]
pub struct MeltResult {
    pub name: String,
    pub out_name: String,
    pub out_bytes: usize,
    pub ms: u128,
    pub fidelity_pct: Option<u8>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Melting,
    Done,
}

/// Hit targets updated on every draw for crisp mouse interaction.
#[derive(Debug, Default, Clone)]
pub struct HitMap {
    pub web_toggle: Option<Rect>,
    pub melt_btn: Option<Rect>,
    pub rows: Vec<(usize, Rect)>,
    pub formats: Vec<(usize, Rect)>,
}

enum MeltEvent {
    ItemDone(MeltResult),
    AllDone(u128),
}

pub struct App {
    pub dir: PathBuf,
    pub entries: Vec<FileEntry>,
    pub cursor: usize,
    pub scroll: usize,
    pub selected: BTreeSet<PathBuf>,
    pub target_idx: usize,
    pub filter: String,
    pub prompt_active: bool,
    pub prompt_buf: String,
    pub show_preview: bool,
    pub preview_cache: (Option<PathBuf>, Format, Vec<String>),
    pub phase: Phase,
    pub results: Vec<MeltResult>,
    pub melt_total: usize,
    pub melt_started: Option<Instant>,
    pub total_ms: u128,
    pub last_error: Option<String>,
    pub diff_lines: Option<Vec<String>>,
    pub notice: Option<(String, Instant)>,
    pub motion: CrucibleMotion,
    pub palette: Palette,
    pub hit_map: HitMap,
    pub should_quit: bool,
    pub web_server: Option<BackgroundServer>,
    pub preferred_port: u16,
    pub effect_trigger: bool,
    melt_rx: Option<Receiver<MeltEvent>>,
}

impl App {
    pub fn new(dir: PathBuf, palette: Palette, preferred_port: u16) -> Self {
        let resolved = fs::canonicalize(&dir).unwrap_or(dir);
        let mut app = Self {
            dir: resolved,
            entries: Vec::new(),
            cursor: 0,
            scroll: 0,
            selected: BTreeSet::new(),
            target_idx: 0,
            filter: String::new(),
            prompt_active: false,
            prompt_buf: String::new(),
            show_preview: false,
            preview_cache: (None, Format::Html, Vec::new()),
            phase: Phase::Idle,
            results: Vec::new(),
            melt_total: 0,
            melt_started: None,
            total_ms: 0,
            last_error: None,
            diff_lines: None,
            notice: None,
            motion: CrucibleMotion::default(),
            palette,
            hit_map: HitMap::default(),
            should_quit: false,
            web_server: None,
            preferred_port,
            effect_trigger: false,
            melt_rx: None,
        };
        app.reload_dir();
        app
    }

    pub fn reload_dir(&mut self) {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.dir) {
            for ent in rd.flatten() {
                let path = ent.path();
                let name = ent.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(meta) = ent.metadata() else {
                    continue;
                };
                if meta.is_dir() {
                    dirs.push(FileEntry {
                        path,
                        name,
                        is_dir: true,
                        size: 0,
                        format: Format::Unknown,
                    });
                } else if meta.is_file() {
                    let format = detect_path(&path)
                        .map(|d| d.format)
                        .unwrap_or(Format::Unknown);
                    files.push(FileEntry {
                        path,
                        name,
                        is_dir: false,
                        size: meta.len(),
                        format,
                    });
                }
            }
        }
        dirs.sort_by_key(|a| a.name.to_lowercase());
        files.sort_by_key(|a| a.name.to_lowercase());
        dirs.extend(files);
        self.entries = dirs;
        self.cursor = 0;
        self.scroll = 0;
        self.preview_cache.0 = None;
    }

    pub fn visible_indices(&self) -> Vec<usize> {
        let q = self.filter.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn current_entry(&self) -> Option<&FileEntry> {
        let visible = self.visible_indices();
        let idx = *visible.get(self.cursor)?;
        self.entries.get(idx)
    }

    pub fn target_format(&self) -> Format {
        TARGET_FORMATS[self.target_idx % TARGET_FORMATS.len()]
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let len = self.visible_indices().len();
        if len == 0 {
            self.cursor = 0;
            return;
        }
        let next = (self.cursor as isize + delta).clamp(0, len as isize - 1) as usize;
        if next != self.cursor {
            self.cursor = next;
            self.last_error = None;
            self.diff_lines = None;
        }
    }

    pub fn cycle_format(&mut self, delta: isize) {
        let len = TARGET_FORMATS.len() as isize;
        let next = (self.target_idx as isize + delta).rem_euclid(len) as usize;
        self.target_idx = next;
        self.motion.trigger_glance();
        self.last_error = None;
        self.preview_cache.0 = None;
    }

    pub fn set_format_idx(&mut self, idx: usize) {
        if idx < TARGET_FORMATS.len() {
            self.target_idx = idx;
            self.motion.trigger_glance();
            self.last_error = None;
            self.preview_cache.0 = None;
        }
    }

    pub fn toggle_select(&mut self) {
        let Some(entry) = self.current_entry().cloned() else {
            return;
        };
        if entry.is_dir {
            return;
        }
        if !self.selected.remove(&entry.path) {
            self.selected.insert(entry.path);
        }
    }

    pub fn enter_dir(&mut self) {
        let Some(entry) = self.current_entry().cloned() else {
            return;
        };
        if entry.is_dir {
            self.dir = entry.path;
            self.filter.clear();
            self.selected.clear();
            self.reload_dir();
        }
    }

    pub fn go_parent_dir(&mut self) {
        if let Some(parent) = self.dir.parent().map(Path::to_path_buf) {
            self.dir = parent;
            self.filter.clear();
            self.selected.clear();
            self.reload_dir();
        }
    }

    pub fn targets_for_melt(&self) -> Vec<FileEntry> {
        if !self.selected.is_empty() {
            return self
                .entries
                .iter()
                .filter(|e| !e.is_dir && self.selected.contains(&e.path))
                .cloned()
                .collect();
        }
        match self.current_entry() {
            Some(e) if !e.is_dir => vec![e.clone()],
            _ => Vec::new(),
        }
    }

    pub fn start_melt(&mut self) {
        if self.phase == Phase::Done {
            self.reset_to_idle();
            return;
        }
        if self.phase == Phase::Melting {
            return;
        }
        let targets = self.targets_for_melt();
        if targets.is_empty() {
            self.last_error = Some("pick a file first".to_string());
            return;
        }
        let target_fmt = self.target_format();
        self.phase = Phase::Melting;
        self.results.clear();
        self.melt_total = targets.len();
        self.melt_started = Some(Instant::now());
        self.total_ms = 0;
        self.last_error = None;
        self.diff_lines = None;

        let (tx, rx) = mpsc::channel();
        self.melt_rx = Some(rx);

        thread::spawn(move || {
            let started = Instant::now();
            for entry in targets {
                let res = convert_one(&entry, target_fmt);
                if tx.send(MeltEvent::ItemDone(res)).is_err() {
                    return;
                }
            }
            let _ = tx.send(MeltEvent::AllDone(started.elapsed().as_millis()));
        });
    }

    pub fn poll_melt(&mut self) {
        let Some(rx) = &self.melt_rx else {
            return;
        };
        let mut finished = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                MeltEvent::ItemDone(r) => {
                    if let Some(ref e) = r.error {
                        self.last_error = Some(e.clone());
                    }
                    self.results.push(r);
                }
                MeltEvent::AllDone(ms) => {
                    self.total_ms = ms;
                    self.phase = Phase::Done;
                    self.effect_trigger = true;
                    finished = true;
                }
            }
        }
        if finished {
            self.melt_rx = None;
            self.reload_dir_keeping_selection();
        }
    }

    fn reload_dir_keeping_selection(&mut self) {
        let prev = self.cursor;
        let prev_sel = self.selected.clone();
        self.reload_dir();
        let max = self.visible_indices().len().saturating_sub(1);
        self.cursor = prev.min(max);
        self.selected = prev_sel;
    }

    pub fn reset_to_idle(&mut self) {
        self.phase = Phase::Idle;
        self.results.clear();
        self.melt_total = 0;
        self.melt_rx = None;
        self.last_error = None;
        self.diff_lines = None;
    }

    pub fn cancel_melt(&mut self) {
        if self.phase == Phase::Melting {
            self.melt_rx = None;
            self.phase = Phase::Idle;
            self.set_notice("cancelled");
        } else if self.diff_lines.is_some() {
            self.diff_lines = None;
        } else if self.show_preview {
            self.show_preview = false;
        }
    }

    pub fn toggle_web(&mut self) {
        if let Some(mut srv) = self.web_server.take() {
            srv.shutdown();
            self.set_notice("web closed");
            return;
        }
        match ui_server::spawn_background(self.preferred_port) {
            Ok(srv) => {
                ui_server::open_browser(srv.url());
                self.set_notice("opened in browser");
                self.web_server = Some(srv);
            }
            Err(e) => {
                self.last_error = Some(e.message);
            }
        }
    }

    pub fn toggle_preview(&mut self) {
        self.show_preview = !self.show_preview;
        if self.show_preview {
            self.refresh_preview();
        }
    }

    pub fn refresh_preview(&mut self) {
        let Some(entry) = self.current_entry().cloned() else {
            self.preview_cache = (None, self.target_format(), Vec::new());
            return;
        };
        if entry.is_dir {
            self.preview_cache = (
                Some(entry.path),
                self.target_format(),
                vec!["directory".to_string()],
            );
            return;
        }
        let target = self.target_format();
        if self.preview_cache.0.as_deref() == Some(entry.path.as_path())
            && self.preview_cache.1 == target
        {
            return;
        }
        let lines = build_preview(&entry, target);
        self.preview_cache = (Some(entry.path), target, lines);
    }

    pub fn run_quick_diff(&mut self) {
        let files: Vec<FileEntry> = self.targets_for_melt();
        let (p1, p2) = if self.selected.len() == 2 && files.len() == 2 {
            (files[0].path.clone(), files[1].path.clone())
        } else if let Some(first) = files.first() {
            let out = output_path_for(&first.path, self.target_format());
            if !out.exists() {
                self.last_error = Some("select 2 files or melt once to diff".to_string());
                return;
            }
            (first.path.clone(), out)
        } else {
            self.last_error = Some("pick a file to diff".to_string());
            return;
        };

        let (Ok(b1), Ok(b2)) = (fs::read(&p1), fs::read(&p2)) else {
            self.last_error = Some("could not read diff files".to_string());
            return;
        };
        let f1 = detect_path(&p1).map(|d| d.format).unwrap_or(Format::Text);
        let f2 = detect_path(&p2).map(|d| d.format).unwrap_or(Format::Text);
        let r1 = if f1 == Format::Text {
            Format::Markdown
        } else {
            f1
        };
        let r2 = if f2 == Format::Text {
            Format::Markdown
        } else {
            f2
        };
        let (Ok(d1), Ok(d2)) = (read_document(r1, &b1), read_document(r2, &b2)) else {
            self.last_error = Some("diff requires readable native formats".to_string());
            return;
        };
        if d1 == d2 {
            self.diff_lines = Some(vec!["identical".to_string()]);
            return;
        }
        let mut lines = Vec::new();
        if d1.meta != d2.meta {
            lines.push(format!(
                "~ title: {:?} -> {:?}",
                d1.meta.title, d2.meta.title
            ));
        }
        for op in diff::diff_blocks(&d1.blocks, &d2.blocks)
            .into_iter()
            .take(6)
        {
            match op {
                diff::DiffOp::Remove(i, b) => {
                    lines.push(format!("- [{}] {}", i + 1, diff::summarize_block(b)));
                }
                diff::DiffOp::Add(i, b) => {
                    lines.push(format!("+ [{}] {}", i + 1, diff::summarize_block(b)));
                }
            }
        }
        if lines.is_empty() {
            lines.push("different".to_string());
        }
        self.diff_lines = Some(lines);
    }

    pub fn submit_prompt(&mut self) {
        let raw = self.prompt_buf.trim().to_string();
        self.prompt_active = false;
        self.prompt_buf.clear();

        if raw == "/diff" || raw == "diff" {
            self.run_quick_diff();
        } else if raw == "/web" || raw == "web" {
            self.toggle_web();
        } else if raw == "/clear" {
            self.filter.clear();
            self.selected.clear();
        } else if raw == "/quit" || raw == "/q" {
            self.should_quit = true;
        } else if let Some(rest) = raw.strip_prefix('/') {
            let trimmed = rest.trim();
            if let Some(fmt) = Format::from_name(trimmed)
                && let Some(idx) = TARGET_FORMATS.iter().position(|&f| f == fmt)
            {
                self.set_format_idx(idx);
                return;
            }
            self.set_notice("cmds: /diff /web /clear /<fmt>");
        } else {
            self.filter = raw;
            self.cursor = 0;
            self.scroll = 0;
        }
    }

    pub fn set_notice(&mut self, msg: &str) {
        self.notice = Some((msg.to_string(), Instant::now()));
    }

    pub fn active_notice(&self) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|(_, ts)| ts.elapsed().as_secs() < 3)
            .map(|(m, _)| m.as_str())
    }

    pub fn crucible_mood(&self) -> CrucibleMood {
        if self.last_error.is_some() && self.phase != Phase::Melting {
            return CrucibleMood::Error;
        }
        match self.phase {
            Phase::Melting => CrucibleMood::Pouring,
            Phase::Done => {
                if self.results.iter().any(|r| r.error.is_some()) {
                    CrucibleMood::Error
                } else {
                    CrucibleMood::Cast
                }
            }
            Phase::Idle => self.motion.idle_mood(self.selected.len() > 1),
        }
    }

    /// Short italic mood voice beneath the sculpted `SMELT` wordmark.
    pub fn mood_caption(&self) -> String {
        let sep = if self.palette.unicode { "·" } else { "-" };
        if let Some(msg) = self.active_notice() {
            return msg.to_string();
        }
        if let Some(ref err) = self.last_error {
            let short = err.chars().take(34).collect::<String>();
            return format!("too cold {sep} {short}");
        }
        match self.phase {
            Phase::Melting => {
                let n = self.melt_total;
                if n > 1 {
                    format!("p o u r i n g {sep} {n} files")
                } else {
                    "p o u r i n g".to_string()
                }
            }
            Phase::Done => {
                let ok_count = self.results.iter().filter(|r| r.error.is_none()).count();
                if ok_count == 1 {
                    format!("fresh out the pot {sep} {} ms", self.total_ms)
                } else {
                    format!("fresh out the pot {sep} {ok_count} cast")
                }
            }
            Phase::Idle => {
                if self.selected.len() > 1 {
                    return format!("fired up {sep} {} ready", self.selected.len());
                }
                let Some(entry) = self.current_entry() else {
                    return format!("quiet forge {sep} no files");
                };
                if entry.is_dir {
                    return format!("simmering {sep} peek inside");
                }
                if entry.format == self.target_format() {
                    return format!("re-forging {sep} tidy up?");
                }
                let vibe = match entry.format {
                    Format::Markdown => "crispy md",
                    Format::Html => "web html",
                    Format::Pdf => "dense pdf",
                    Format::Docx | Format::Odt => "polished doc",
                    Format::Xlsx | Format::Ods => "crunchy sheet",
                    Format::Pptx | Format::Odp => "slide deck",
                    Format::Epub => "cozy book",
                    Format::Csv | Format::Tsv => "tidy grid",
                    Format::Json => "clean data",
                    Format::Rtf => "classic rtf",
                    Format::Latex => "sharp tex",
                    Format::Man => "man page",
                    Format::Org => "org outline",
                    Format::Rst => "rst prose",
                    Format::AsciiDoc => "crisp adoc",
                    Format::Text => "plain text",
                    _ => "mystery ore",
                };
                format!("simmering {sep} {vibe}")
            }
        }
    }
}

pub fn output_path_for(input: &Path, target: Format) -> PathBuf {
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("out");
    let mut candidate = parent.join(format!("{stem}.{}", target.ext()));
    if candidate == input {
        candidate = parent.join(format!("{stem}.smelt.{}", target.ext()));
    }
    candidate
}

fn convert_one(entry: &FileEntry, target: Format) -> MeltResult {
    let out_path = output_path_for(&entry.path, target);
    let out_name = out_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("out")
        .to_string();

    let started = Instant::now();
    let bytes = match fs::read(&entry.path) {
        Ok(b) => b,
        Err(e) => {
            return MeltResult {
                name: entry.name.clone(),
                out_name,
                out_bytes: 0,
                ms: 0,
                fidelity_pct: None,
                error: Some(format!("read failed: {e}")),
            };
        }
    };

    let src_fmt = if entry.format == Format::Text {
        Format::Markdown
    } else {
        entry.format
    };

    if reader_for(src_fmt).is_none() || writer_for(target).is_none() {
        return MeltResult {
            name: entry.name.clone(),
            out_name,
            out_bytes: 0,
            ms: 0,
            fidelity_pct: None,
            error: Some(format!(
                "needs engine for {} -> {}",
                src_fmt.ext(),
                target.ext()
            )),
        };
    }

    let doc = match read_document(src_fmt, &bytes) {
        Ok(d) => d,
        Err(e) => {
            return MeltResult {
                name: entry.name.clone(),
                out_name,
                out_bytes: 0,
                ms: 0,
                fidelity_pct: None,
                error: Some(format!("{e}")),
            };
        }
    };

    let Some(writer) = writer_for(target) else {
        return MeltResult {
            name: entry.name.clone(),
            out_name,
            out_bytes: 0,
            ms: 0,
            fidelity_pct: None,
            error: Some(format!("no writer for {}", target.ext())),
        };
    };

    let out = match writer.write(&doc, target) {
        Ok(b) => b,
        Err(e) => {
            return MeltResult {
                name: entry.name.clone(),
                out_name,
                out_bytes: 0,
                ms: 0,
                fidelity_pct: None,
                error: Some(format!("{e}")),
            };
        }
    };

    if let Err(e) = fs::write(&out_path, &out) {
        return MeltResult {
            name: entry.name.clone(),
            out_name,
            out_bytes: 0,
            ms: 0,
            fidelity_pct: None,
            error: Some(format!("write failed: {e}")),
        };
    }

    let fidelity_pct = if reader_for(target).is_some() {
        read_document(target, &out)
            .ok()
            .map(|rt| assess_fidelity(&doc, &rt).score_pct)
    } else {
        None
    };

    MeltResult {
        name: entry.name.clone(),
        out_name,
        out_bytes: out.len(),
        ms: started.elapsed().as_millis(),
        fidelity_pct,
        error: None,
    }
}

fn build_preview(entry: &FileEntry, target: Format) -> Vec<String> {
    let src_fmt = if entry.format == Format::Text {
        Format::Markdown
    } else {
        entry.format
    };
    let Ok(bytes) = fs::read(&entry.path) else {
        return vec!["unreadable".to_string()];
    };
    if reader_for(src_fmt).is_none() {
        return vec![format!("{} ({} bytes)", entry.format.name(), entry.size)];
    }
    let Ok(doc) = read_document(src_fmt, &bytes) else {
        return vec!["could not parse preview".to_string()];
    };
    if let Some(writer) = writer_for(target)
        && let Ok(out) = writer.write(&doc, target)
    {
        if matches!(
            target,
            Format::Html
                | Format::Markdown
                | Format::Text
                | Format::Csv
                | Format::Tsv
                | Format::Rtf
        ) {
            return String::from_utf8_lossy(&out)
                .lines()
                .take(5)
                .map(|l| l.chars().take(72).collect())
                .collect();
        }
        return vec![format!(
            "{} blocks -> {} ({} bytes)",
            doc.blocks.len(),
            target.ext().to_uppercase(),
            out.len()
        )];
    }
    vec![format!("{} blocks", doc.blocks.len())]
}

pub fn human_size(bytes: u64) -> String {
    if bytes < 1000 {
        format!("{bytes} B")
    } else if bytes < 1_000_000 {
        format!("{:.1} KB", bytes as f64 / 1000.0)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    }
}
