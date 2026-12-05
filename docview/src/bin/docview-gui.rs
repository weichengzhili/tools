#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;

use docview::{extract, search};
use eframe::egui;
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, RichText, TextureOptions, Visuals,
};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document as LopdfDocument, Object as LopdfObject, Stream as LopdfStream};
use pdf_render::pdf_interpret::InterpreterSettings;
use pdf_render::pdf_syntax::Pdf;
use pdf_render::vello_cpu::color::palette::css::WHITE;
use pdf_render::{render, RenderSettings};

const PDF_PAGE_GAP: f32 = 24.0;
const PDF_TEXTURE_CACHE_LIMIT: usize = 4;
const PDF_TEXTURE_BUDGET: usize = 96 * 1024 * 1024;
const SINGLE_INSTANCE_ADDR: &str = "127.0.0.1:41730";

#[derive(Clone, Debug)]
struct Heading {
    level: usize,
    title: String,
    line_index: usize,
}

#[derive(Clone, Debug)]
struct HeadingNode {
    heading: Heading,
    children: Vec<HeadingNode>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Text,
    Pdf,
}

#[derive(Clone, Debug)]
struct PdfTocItem {
    id: usize,
    level: usize,
    title: String,
    page: usize,
}

#[derive(Clone, Debug)]
struct PdfTocNode {
    item: PdfTocItem,
    children: Vec<PdfTocNode>,
}

#[derive(Clone, Copy)]
enum ExportScope {
    Current(usize),
    All,
}

enum ExportMessage {
    Progress {
        current: usize,
        total: usize,
        source_page: usize,
    },
    Done {
        path: PathBuf,
        pages: usize,
    },
    Error(String),
}

struct RasterizedPage {
    width: usize,
    height: usize,
    page_width: f32,
    page_height: f32,
    rgba: Vec<u8>,
}

enum PdfWorkerCommand {
    LoadDocument {
        generation: u64,
        bytes: Vec<u8>,
    },
    RenderPage {
        generation: u64,
        page: usize,
        dpi: u32,
        max_texture_side: usize,
    },
}

struct PdfRenderResult {
    generation: u64,
    page: usize,
    dpi: u32,
    result: Result<egui::ColorImage, String>,
    width: usize,
    height: usize,
}

struct DocViewApp {
    path: Option<PathBuf>,
    lines: Vec<String>,
    outline: Vec<Heading>,
    outline_tree: Vec<HeadingNode>,
    collapsed: HashSet<usize>,
    selected_heading: Option<usize>,
    pending_scroll: Option<usize>,
    query: String,
    case_sensitive: bool,
    context: usize,
    show_line_numbers: bool,
    sidebar_font_size: f32,
    reader_font_size: f32,
    error: Option<String>,
    view_mode: ViewMode,
    pdf: Option<Pdf>,
    pdf_page: usize,
    pdf_page_count: usize,
    pdf_toc: Vec<PdfTocItem>,
    pdf_toc_tree: Vec<PdfTocNode>,
    pdf_toc_collapsed: HashSet<usize>,
    pdf_page_sizes: Vec<(f32, f32)>,
    pdf_textures: HashMap<usize, (u32, egui::TextureHandle)>,
    pdf_render_sizes: HashMap<usize, (usize, usize)>,
    pdf_scroll_offset: f32,
    pdf_scroll_target: Option<f32>,
    pdf_render_error: Option<String>,
    pdf_render_generation: u64,
    pdf_pending_pages: HashSet<usize>,
    pdf_cmd_tx: Option<Sender<PdfWorkerCommand>>,
    pdf_result_rx: Option<Receiver<PdfRenderResult>>,
    render_dpi: f32,
    display_zoom: f32,
    pdf_fit_width: f32,
    open_request_rx: Option<Receiver<PathBuf>>,
    export_rx: Option<Receiver<ExportMessage>>,
    export_running: bool,
    export_progress: Option<String>,
}

impl Default for DocViewApp {
    fn default() -> Self {
        let (pdf_cmd_tx, pdf_cmd_rx) = mpsc::channel();
        let (pdf_result_tx, pdf_result_rx) = mpsc::channel();
        thread::spawn(move || pdf_render_worker(pdf_cmd_rx, pdf_result_tx));

        Self {
            path: None,
            lines: Vec::new(),
            outline: Vec::new(),
            outline_tree: Vec::new(),
            collapsed: HashSet::new(),
            selected_heading: None,
            pending_scroll: None,
            query: String::new(),
            case_sensitive: false,
            context: 0,
            show_line_numbers: false,
            sidebar_font_size: 14.0,
            reader_font_size: 15.0,
            error: None,
            view_mode: ViewMode::Text,
            pdf: None,
            pdf_page: 0,
            pdf_page_count: 0,
            pdf_toc: Vec::new(),
            pdf_toc_tree: Vec::new(),
            pdf_toc_collapsed: HashSet::new(),
            pdf_page_sizes: Vec::new(),
            pdf_textures: HashMap::new(),
            pdf_render_sizes: HashMap::new(),
            pdf_scroll_offset: 0.0,
            pdf_scroll_target: None,
            pdf_render_error: None,
            pdf_render_generation: 0,
            pdf_pending_pages: HashSet::new(),
            pdf_cmd_tx: Some(pdf_cmd_tx),
            pdf_result_rx: Some(pdf_result_rx),
            render_dpi: 200.0,
            display_zoom: 1.0,
            pdf_fit_width: 900.0,
            open_request_rx: None,
            export_rx: None,
            export_running: false,
            export_progress: None,
        }
    }
}

impl DocViewApp {
    fn clear_document(&mut self) {
        self.path = None;
        self.lines.clear();
        self.outline.clear();
        self.outline_tree.clear();
        self.collapsed.clear();
        self.selected_heading = None;
        self.pending_scroll = None;
        self.error = None;
        self.view_mode = ViewMode::Text;
        self.pdf = None;
        self.pdf_page = 0;
        self.pdf_page_count = 0;
        self.pdf_toc.clear();
        self.pdf_toc_tree.clear();
        self.pdf_toc_collapsed.clear();
        self.pdf_page_sizes.clear();
        self.pdf_textures.clear();
        self.pdf_render_sizes.clear();
        self.pdf_scroll_offset = 0.0;
        self.pdf_scroll_target = None;
        self.pdf_render_error = None;
        self.pdf_render_generation = self.pdf_render_generation.wrapping_add(1);
        self.pdf_pending_pages.clear();
    }

    fn refresh_outline(&mut self) {
        self.outline = build_outline(&self.lines);
        self.outline_tree = build_tree(&self.outline);
        self.collapsed.clear();
        self.selected_heading = None;
    }

    fn open(&mut self, path: PathBuf) {
        self.clear_document();
        self.path = Some(path.clone());

        let mut pdf_loaded = false;
        if is_pdf_path(&path) {
            match fs::read(&path) {
                Ok(bytes) => {
                    let pdf_toc = load_pdf_toc(&bytes);
                    if let Some(tx) = &self.pdf_cmd_tx {
                        let _ = tx.send(PdfWorkerCommand::LoadDocument {
                            generation: self.pdf_render_generation,
                            bytes: bytes.clone(),
                        });
                    }
                    match Pdf::new(bytes) {
                        Ok(doc) => {
                            self.pdf_page_count = doc.pages().len();
                            self.pdf_page_sizes = (0..self.pdf_page_count)
                                .map(|index| doc.pages()[index].render_dimensions())
                                .collect();
                            self.pdf_toc = pdf_toc
                                .into_iter()
                                .filter(|item| item.page >= 1 && item.page <= self.pdf_page_count)
                                .collect();
                            self.pdf_toc_tree = build_pdf_toc_tree(&self.pdf_toc);
                            self.pdf_toc_collapsed.clear();
                            self.pdf = Some(doc);
                            pdf_loaded = true;
                        }
                        Err(err) => self.error = Some(format!("PDF 页面渲染解析失败：{err:?}")),
                    }
                }
                Err(err) => self.error = Some(format!("读取文件失败：{err}")),
            }
        }

        match extract::extract_text(&path) {
            Ok(text) => {
                self.lines = text
                    .lines()
                    .map(|line| line.trim_end().to_string())
                    .collect();
                self.refresh_outline();
                self.pending_scroll = None;
                if pdf_loaded {
                    self.view_mode = ViewMode::Pdf;
                } else {
                    self.view_mode = ViewMode::Text;
                }
            }
            Err(err) => {
                self.lines.clear();
                self.outline.clear();
                self.outline_tree.clear();
                self.collapsed.clear();
                self.selected_heading = None;
                self.pending_scroll = None;
                if pdf_loaded {
                    self.view_mode = ViewMode::Pdf;
                    self.error = Some(format!("文本层提取失败，仍可查看 PDF 页面：{err}"));
                } else {
                    self.view_mode = ViewMode::Text;
                    self.error = Some(err.to_string());
                }
            }
        }
    }

    fn pdf_page_stride(&self, page: usize) -> f32 {
        let height = self
            .pdf_page_sizes
            .get(page)
            .map(|(_, height)| *height)
            .unwrap_or(842.0);
        height * self.display_zoom + PDF_PAGE_GAP
    }

    fn pdf_page_offset(&self, page: usize) -> f32 {
        (0..page.min(self.pdf_page_count)).map(|index| self.pdf_page_stride(index)).sum()
    }

    fn pdf_page_from_offset(&self, offset: f32) -> usize {
        if self.pdf_page_count == 0 {
            return 0;
        }
        let mut y = 0.0;
        for index in 0..self.pdf_page_count {
            let stride = self.pdf_page_stride(index);
            if offset < y + stride * 0.5 {
                return index;
            }
            y += stride;
        }
        self.pdf_page_count - 1
    }

    fn visible_pdf_pages(&self, offset: f32, viewport_height: f32) -> std::ops::Range<usize> {
        if self.pdf_page_count == 0 {
            return 0..0;
        }
        let mut start = 0;
        let mut y = 0.0;
        while start < self.pdf_page_count && y + self.pdf_page_stride(start) <= offset {
            y += self.pdf_page_stride(start);
            start += 1;
        }
        let bottom = offset + viewport_height.max(240.0);
        let mut end = start;
        while end < self.pdf_page_count && y < bottom {
            y += self.pdf_page_stride(end);
            end += 1;
        }
        start.saturating_sub(1)..(end.saturating_add(1)).min(self.pdf_page_count)
    }

    fn set_pdf_page(&mut self, page: usize) {
        if self.pdf_page_count == 0 {
            self.pdf_page = 0;
            self.pdf_scroll_target = Some(0.0);
            return;
        }
        self.pdf_page = page.min(self.pdf_page_count - 1);
        self.pdf_scroll_target = Some(self.pdf_page_offset(self.pdf_page));
    }

    fn set_display_zoom(&mut self, zoom: f32) {
        self.display_zoom = zoom.clamp(0.25, 8.0);
        self.pdf_scroll_target = Some(self.pdf_page_offset(self.pdf_page));
    }

    fn set_render_dpi(&mut self, dpi: f32) {
        let dpi = dpi.clamp(72.0, 600.0);
        if (dpi.round() as u32) == (self.render_dpi.round() as u32) {
            self.render_dpi = dpi;
            return;
        }
        self.render_dpi = dpi;
        self.pdf_render_generation = self.pdf_render_generation.wrapping_add(1);
        self.pdf_textures.clear();
        self.pdf_render_sizes.clear();
        self.pdf_pending_pages.clear();
        self.pdf_render_error = None;
    }

    fn request_pdf_textures(
        &mut self,
        pages: std::ops::Range<usize>,
        max_texture_side: usize,
    ) {
        if self.pdf.is_none() || self.pdf_page_count == 0 {
            return;
        }
        let Some(tx) = self.pdf_cmd_tx.as_ref() else {
            return;
        };
        let dpi = self.render_dpi.round().max(72.0) as u32;
        for page in pages {
            let cached = self
                .pdf_textures
                .get(&page)
                .is_some_and(|(cached_dpi, _)| *cached_dpi == dpi);
            if cached || self.pdf_pending_pages.contains(&page) {
                continue;
            }
            self.pdf_pending_pages.insert(page);
            let _ = tx.send(PdfWorkerCommand::RenderPage {
                generation: self.pdf_render_generation,
                page,
                dpi,
                max_texture_side,
            });
        }
    }

    fn poll_pdf_renders(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.pdf_result_rx.take() else {
            return;
        };
        while let Ok(result) = rx.try_recv() {
            if result.generation != self.pdf_render_generation {
                continue;
            }
            self.pdf_pending_pages.remove(&result.page);
            match result.result {
                Ok(image) => {
                    if let Some((_, texture)) = self.pdf_textures.get_mut(&result.page) {
                        texture.set(image, TextureOptions::LINEAR);
                    } else {
                        let texture = ctx.load_texture(
                            format!("docview-pdf-page-{}", result.page),
                            image,
                            TextureOptions::LINEAR,
                        );
                        self.pdf_textures
                            .insert(result.page, (result.dpi, texture));
                    }
                    if let Some((cached_dpi, _)) = self.pdf_textures.get_mut(&result.page) {
                        *cached_dpi = result.dpi;
                    }
                    self.pdf_render_sizes
                        .insert(result.page, (result.width, result.height));
                    self.pdf_render_error = None;
                    ctx.request_repaint();
                }
                Err(err) => {
                    self.pdf_render_error = Some(err);
                    ctx.request_repaint();
                }
            }
        }
        self.pdf_result_rx = Some(rx);
        self.trim_pdf_texture_cache();
    }

    fn poll_open_requests(&mut self) {
        let Some(rx) = self.open_request_rx.take() else {
            return;
        };
        let mut keep_rx = true;
        loop {
            match rx.try_recv() {
                Ok(path) => {
                    if !path.as_os_str().is_empty() {
                        self.open(path);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    keep_rx = false;
                    break;
                }
            }
        }
        if keep_rx {
            self.open_request_rx = Some(rx);
        }
    }

    fn trim_pdf_texture_cache(&mut self) {
        let current_page = self.pdf_page;
        let mut pages: Vec<(usize, usize)> = self
            .pdf_textures
            .keys()
            .map(|page| {
                let bytes = self
                    .pdf_render_sizes
                    .get(page)
                    .map(|(width, height)| width.saturating_mul(*height).saturating_mul(4))
                    .unwrap_or(0);
                (*page, bytes)
            })
            .collect();
        let mut total_bytes: usize = pages.iter().map(|(_, bytes)| *bytes).sum();

        while (self.pdf_textures.len() > PDF_TEXTURE_CACHE_LIMIT
            || total_bytes > PDF_TEXTURE_BUDGET)
            && !pages.is_empty()
        {
            pages.sort_by_key(|(page, _)| page.abs_diff(current_page));
            let (page, bytes) = pages.pop().unwrap();
            self.pdf_textures.remove(&page);
            self.pdf_render_sizes.remove(&page);
            total_bytes = total_bytes.saturating_sub(bytes);
        }
    }

    fn poll_export(&mut self) {
        let Some(rx) = self.export_rx.take() else {
            return;
        };
        let mut keep_rx = true;
        loop {
            match rx.try_recv() {
                Ok(ExportMessage::Progress {
                    current,
                    total,
                    source_page,
                }) => {
                    self.export_progress =
                        Some(format!("导出中 {current}/{total} 页（原第 {source_page} 页）"));
                }
                Ok(ExportMessage::Done { path, pages }) => {
                    self.export_running = false;
                    self.export_progress =
                        Some(format!("已导出 {pages} 页：{}", path.display()));
                    keep_rx = false;
                    break;
                }
                Ok(ExportMessage::Error(err)) => {
                    self.export_running = false;
                    self.export_progress = Some(format!("导出失败：{err}"));
                    keep_rx = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.export_running {
                        self.export_running = false;
                        self.export_progress = Some("导出线程异常结束".to_string());
                    }
                    keep_rx = false;
                    break;
                }
            }
        }
        if keep_rx {
            self.export_rx = Some(rx);
        }
    }

    fn start_export(&mut self, scope: ExportScope) {
        if self.export_running {
            return;
        }
        let Some(source) = self.path.clone() else {
            return;
        };
        let dpi = self.render_dpi.round().max(72.0) as u32;
        let stem = source
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("document");
        let Some(mut output) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .set_file_name(format!("{stem}-高清-{dpi}dpi.pdf"))
            .save_file()
        else {
            return;
        };
        if output.extension().is_none() {
            output.set_extension("pdf");
        }
        self.spawn_export_thread(source, output, dpi, scope);
    }

    fn spawn_export_thread(
        &mut self,
        source: PathBuf,
        output: PathBuf,
        dpi: u32,
        scope: ExportScope,
    ) {
        let (tx, rx) = mpsc::channel();
        self.export_rx = Some(rx);
        self.export_running = true;
        self.export_progress = Some("准备导出…".to_string());

        thread::spawn(move || {
            let result = export_high_dpi_pdf(&source, &output, dpi, scope, |message| {
                let _ = tx.send(message);
            });
            if let Err(err) = result {
                let _ = tx.send(ExportMessage::Error(err));
            }
        });
    }

    fn visible_rows(&self) -> (Vec<(usize, bool)>, usize) {
        if self.query.trim().is_empty() {
            return (
                (0..self.lines.len()).map(|index| (index, false)).collect(),
                self.lines.len(),
            );
        }

        let matches = search::search(&self.lines, &self.query, self.case_sensitive);
        let match_count = matches.len();
        let mut matched = vec![false; self.lines.len()];
        let mut visible = vec![false; self.lines.len()];

        for item in &matches {
            matched[item.line_index] = true;
            let start = item.line_index.saturating_sub(self.context);
            let end = (item.line_index + self.context).min(self.lines.len().saturating_sub(1));
            for index in start..=end {
                visible[index] = true;
            }
        }

        let rows = (0..self.lines.len())
            .filter(|index| visible[*index])
            .map(|index| (index, matched[index]))
            .collect();
        (rows, match_count)
    }

    fn render_outline(&mut self, ui: &mut egui::Ui, nodes: &[HeadingNode], depth: usize) {
        for node in nodes {
            let key = node.heading.line_index;
            let has_children = !node.children.is_empty();
            ui.horizontal(|ui| {
                ui.add_space((depth * 14) as f32);
                if has_children {
                    let icon = if self.collapsed.contains(&key) { "▸" } else { "▾" };
                    if ui.button(icon).clicked() {
                        if self.collapsed.contains(&key) {
                            self.collapsed.remove(&key);
                        } else {
                            self.collapsed.insert(key);
                        }
                    }
                } else {
                    ui.add_space(18.0);
                }
                let label = RichText::new(&node.heading.title).size(self.sidebar_font_size);
                if ui
                    .selectable_label(self.selected_heading == Some(key), label)
                    .clicked()
                {
                    self.selected_heading = Some(key);
                    self.pending_scroll = Some(key);
                }
            });
            if has_children && !self.collapsed.contains(&key) {
                self.render_outline(ui, &node.children, depth + 1);
            }
        }
    }

    fn render_pdf_toc(&mut self, ui: &mut egui::Ui, nodes: &[PdfTocNode], depth: usize) {
        for node in nodes {
            let id = node.item.id;
            let page_index = node.item.page.saturating_sub(1);
            let has_children = !node.children.is_empty();
            ui.horizontal(|ui| {
                ui.add_space((depth * 14) as f32);
                if has_children {
                    let icon = if self.pdf_toc_collapsed.contains(&id) {
                        "▸"
                    } else {
                        "▾"
                    };
                    if ui.button(icon).clicked() {
                        if self.pdf_toc_collapsed.contains(&id) {
                            self.pdf_toc_collapsed.remove(&id);
                        } else {
                            self.pdf_toc_collapsed.insert(id);
                        }
                    }
                } else {
                    ui.add_space(18.0);
                }

                let label = RichText::new(&node.item.title).size(self.sidebar_font_size);
                let response = ui
                    .selectable_label(self.pdf_page == page_index, label)
                    .on_hover_text(format!("第 {} 页", node.item.page));
                if response.clicked() {
                    self.set_pdf_page(page_index);
                }
            });
            if has_children && !self.pdf_toc_collapsed.contains(&id) {
                self.render_pdf_toc(ui, &node.children, depth + 1);
            }
        }
    }

    fn render_pdf_config_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("配置", |ui| {
            ui.set_min_width(340.0);
            if self.pdf.is_none() {
                ui.label("请先打开 PDF 文档");
                return;
            }

            ui.label(RichText::new("页面").strong());
            ui.horizontal(|ui| {
                if ui.button("上一页").clicked() {
                    self.set_pdf_page(self.pdf_page.saturating_sub(1));
                }
                if ui.button("下一页").clicked() {
                    self.set_pdf_page(self.pdf_page + 1);
                }
            });
            let mut page_number = self.pdf_page + 1;
            let page_range = 1..=self.pdf_page_count.max(1);
            if ui
                .add(
                    egui::DragValue::new(&mut page_number)
                        .range(page_range)
                        .prefix("第 ")
                        .suffix(" 页"),
                )
                .changed()
            {
                self.set_pdf_page(page_number.saturating_sub(1));
            }

            ui.separator();
            ui.label(RichText::new("显示缩放").strong());
            ui.horizontal(|ui| {
                if ui.button("缩小").clicked() {
                    let zoom = self.display_zoom / 1.25;
                    self.set_display_zoom(zoom);
                }
                if ui.button("放大").clicked() {
                    let zoom = self.display_zoom * 1.25;
                    self.set_display_zoom(zoom);
                }
                if ui.button("100%").clicked() {
                    self.set_display_zoom(1.0);
                }
                if ui.button("适合宽度").clicked() {
                    if let Some((page_width, _)) = self.pdf_page_sizes.get(self.pdf_page) {
                        let zoom = self.pdf_fit_width / *page_width;
                        self.set_display_zoom(zoom);
                    }
                }
            });
            let mut zoom = self.display_zoom;
            if ui
                .add(
                    egui::DragValue::new(&mut zoom)
                        .range(0.25..=8.0)
                        .speed(0.05)
                        .prefix("缩放 ")
                        .suffix("x"),
                )
                .changed()
            {
                self.set_display_zoom(zoom);
            }

            ui.separator();
            ui.label(RichText::new("高清渲染").strong());
            let mut dpi = self.render_dpi;
            if ui
                .add(
                    egui::DragValue::new(&mut dpi)
                        .range(72.0..=600.0)
                        .speed(1.0)
                        .prefix("渲染 ")
                        .suffix(" DPI"),
                )
                .changed()
            {
                self.set_render_dpi(dpi);
            }
            ui.horizontal_wrapped(|ui| {
                for dpi in [96_u32, 150, 200, 300, 450, 600] {
                    if ui.button(format!("{dpi}")).clicked() {
                        self.set_render_dpi(dpi as f32);
                    }
                }
            });

            ui.separator();
            ui.label(RichText::new("导出").strong());
            if ui
                .add_enabled(!self.export_running, egui::Button::new("导出当前页高清 PDF…"))
                .clicked()
            {
                self.start_export(ExportScope::Current(self.pdf_page));
                ui.close();
            }
            if ui
                .add_enabled(!self.export_running, egui::Button::new("导出全部页高清 PDF…"))
                .clicked()
            {
                self.start_export(ExportScope::All);
                ui.close();
            }
            if self.export_running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    if let Some(progress) = &self.export_progress {
                        ui.label(RichText::new(progress).small());
                    }
                });
            } else if let Some(progress) = &self.export_progress {
                ui.label(RichText::new(progress).small());
            }
        });
    }

    fn render_pdf_view(&mut self, ui: &mut egui::Ui) {
        if self.pdf.is_none() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("当前文档没有可显示的 PDF 页面")
                        .color(Color32::from_rgb(148, 163, 184)),
                );
            });
            return;
        }

        let max_texture_side = ui.ctx().input(|input| input.max_texture_side);
        self.pdf_fit_width = (ui.available_width() - 48.0).max(320.0);
        let viewport_height = (ui.available_height() - 40.0).max(240.0);
        let offset = self.pdf_scroll_target.take().unwrap_or(self.pdf_scroll_offset);
        let visible_pages = self.visible_pdf_pages(offset, viewport_height);
        self.request_pdf_textures(visible_pages.clone(), max_texture_side);

        egui::Frame::default()
            .fill(Color32::WHITE)
            .stroke(egui::Stroke::new(1.0, Color32::from_rgb(219, 226, 235)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(18, 14))
            .show(ui, |ui| {
                let output = egui::ScrollArea::both()
                    .id_salt("docview-pdf-pages")
                    .auto_shrink(false)
                    .vertical_scroll_offset(offset)
                    .scroll_bar_visibility(
                        egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
                    )
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            for page_index in 0..self.pdf_page_count {
                                let (page_width, page_height) = self
                                    .pdf_page_sizes
                                    .get(page_index)
                                    .copied()
                                    .unwrap_or((595.0, 842.0));
                                let size = egui::vec2(
                                    page_width * self.display_zoom,
                                    page_height * self.display_zoom,
                                );

                                if visible_pages.contains(&page_index) {
                                    if let Some((_, texture)) = self.pdf_textures.get(&page_index) {
                                        ui.add(
                                            egui::Image::from_texture(texture)
                                                .fit_to_exact_size(size),
                                        );
                                    } else if let Some(error) = &self.pdf_render_error {
                                        ui.colored_label(Color32::from_rgb(220, 38, 38), error);
                                        ui.add_space(size.y);
                                    } else {
                                        ui.label(
                                            RichText::new(format!(
                                                "正在渲染第 {} 页…",
                                                page_index + 1
                                            ))
                                            .color(Color32::from_rgb(148, 163, 184)),
                                        );
                                        ui.add_space(size.y);
                                    }
                                } else {
                                    ui.add_space(size.y);
                                }

                                if page_index + 1 < self.pdf_page_count {
                                    ui.add_space(PDF_PAGE_GAP);
                                }
                            }
                        });
                    });
                self.pdf_scroll_offset = output.state.clamped_offset().y;
                let current_page = self.pdf_page_from_offset(self.pdf_scroll_offset);
                if current_page != self.pdf_page {
                    self.pdf_page = current_page;
                }
            });
    }
}

fn is_pdf_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

fn load_pdf_toc(bytes: &[u8]) -> Vec<PdfTocItem> {
    let Ok(doc) = LopdfDocument::load_mem(bytes) else {
        return Vec::new();
    };
    let Ok(toc) = doc.get_toc() else {
        return Vec::new();
    };

    toc.toc
        .into_iter()
        .enumerate()
        .filter_map(|(id, item)| {
            let title = item.title.trim().to_string();
            if title.is_empty() || item.page == 0 {
                return None;
            }
            Some(PdfTocItem {
                id,
                level: item.level.max(1),
                title,
                page: item.page,
            })
        })
        .collect()
}

fn build_pdf_toc_tree(items: &[PdfTocItem]) -> Vec<PdfTocNode> {
    let mut roots = Vec::new();
    for item in items {
        insert_pdf_toc_node(
            &mut roots,
            PdfTocNode {
                item: item.clone(),
                children: Vec::new(),
            },
        );
    }
    roots
}

fn insert_pdf_toc_node(nodes: &mut Vec<PdfTocNode>, node: PdfTocNode) {
    if let Some(last) = nodes.last_mut() {
        if node.item.level > last.item.level {
            insert_pdf_toc_node(&mut last.children, node);
            return;
        }
    }
    nodes.push(node);
}

fn rasterize_pdf_page(
    doc: &Pdf,
    page_index: usize,
    dpi: u32,
    max_texture_side: usize,
) -> Result<RasterizedPage, String> {
    let pages = doc.pages();
    if page_index >= pages.len() {
        return Err("当前 PDF 没有可显示的页面".to_string());
    }
    let page = &pages[page_index];
    let (page_width, page_height) = page.render_dimensions();
    if !page_width.is_finite() || !page_height.is_finite() || page_width <= 0.0 || page_height <= 0.0 {
        return Err("PDF 页面尺寸无效，无法渲染".to_string());
    }

    let max_side = max_texture_side.min(4096).max(1) as f32;
    let max_pixels = 16_000_000.0f32;
    let mut scale = dpi as f32 / 72.0;
    scale = scale.min(max_side / page_width.max(page_height));
    scale = scale.min((max_pixels / (page_width * page_height)).sqrt());
    if !scale.is_finite() || scale <= 0.0 {
        return Err("PDF 页面缩放参数无效，无法渲染".to_string());
    }

    let settings = RenderSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
        ..Default::default()
    };
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let rendered = panic::catch_unwind(AssertUnwindSafe(|| {
        render(page, &InterpreterSettings::default(), &settings)
    }));
    panic::set_hook(hook);

    let pixmap = rendered.map_err(|_| {
        "PDF 内部结构不受支持，已阻止渲染崩溃；可尝试降低 DPI 或另存为简化 PDF".to_string()
    })?;
    let width = pixmap.width() as usize;
    let height = pixmap.height() as usize;
    let pixels = pixmap.take_unpremultiplied();
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for pixel in pixels {
        rgba.push(pixel.r);
        rgba.push(pixel.g);
        rgba.push(pixel.b);
        rgba.push(pixel.a);
    }

    Ok(RasterizedPage {
        width,
        height,
        page_width,
        page_height,
        rgba,
    })
}

fn pdf_render_worker(
    command_rx: Receiver<PdfWorkerCommand>,
    result_tx: Sender<PdfRenderResult>,
) {
    let mut pdf: Option<Pdf> = None;
    while let Ok(command) = command_rx.recv() {
        match command {
            PdfWorkerCommand::LoadDocument { generation, bytes } => {
                pdf = match Pdf::new(bytes) {
                    Ok(doc) => Some(doc),
                    Err(err) => {
                        let _ = result_tx.send(PdfRenderResult {
                            generation,
                            page: 0,
                            dpi: 0,
                            result: Err(format!("后台 PDF 解析失败：{err:?}")),
                            width: 0,
                            height: 0,
                        });
                        None
                    }
                };
            }
            PdfWorkerCommand::RenderPage {
                generation,
                page,
                dpi,
                max_texture_side,
            } => {
                let (result, width, height) =
                    match pdf.as_ref().ok_or_else(|| "PDF 渲染引擎尚未就绪".to_string()) {
                        Ok(doc) => match rasterize_pdf_page(doc, page, dpi, max_texture_side) {
                            Ok(rendered) => {
                                let width = rendered.width;
                                let height = rendered.height;
                                let image = egui::ColorImage::from_rgba_unmultiplied(
                                    [width, height],
                                    &rendered.rgba,
                                );
                                (Ok(image), width, height)
                            }
                            Err(err) => (Err(err), 0, 0),
                        },
                        Err(err) => (Err(err), 0, 0),
                    };
                let _ = result_tx.send(PdfRenderResult {
                    generation,
                    page,
                    dpi,
                    result,
                    width,
                    height,
                });
            }
        }
    }
}

fn encode_rgb_jpeg(page: &RasterizedPage) -> Result<Vec<u8>, String> {
    if page.width == 0 || page.height == 0 {
        return Err("页面位图尺寸为空，无法编码".to_string());
    }

    let mut rgb = Vec::with_capacity(page.width * page.height * 3);
    for pixel in page.rgba.chunks_exact(4) {
        rgb.extend_from_slice(&pixel[..3]);
    }

    let mut jpeg = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95);
    encoder
        .encode(
            &rgb,
            page.width as u32,
            page.height as u32,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|err| format!("JPEG 编码失败：{err}"))?;
    Ok(jpeg)
}

fn export_high_dpi_pdf(
    source: &Path,
    output: &Path,
    dpi: u32,
    scope: ExportScope,
    on_progress: impl Fn(ExportMessage),
) -> Result<(), String> {
    let bytes = fs::read(source).map_err(|err| format!("读取源文件失败：{err}"))?;
    let pdf = Pdf::new(bytes).map_err(|err| format!("PDF 解析失败：{err:?}"))?;
    let page_indices: Vec<usize> = match scope {
        ExportScope::Current(index) => vec![index],
        ExportScope::All => (0..pdf.pages().len()).collect(),
    };
    if page_indices.is_empty() {
        return Err("当前 PDF 没有可导出的页面".to_string());
    }

    let mut doc = LopdfDocument::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut page_ids = Vec::new();
    let total = page_indices.len();

    for (position, page_index) in page_indices.into_iter().enumerate() {
        on_progress(ExportMessage::Progress {
            current: position + 1,
            total,
            source_page: page_index + 1,
        });

        let raster = rasterize_pdf_page(&pdf, page_index, dpi, 8192)?;
        let jpeg = encode_rgb_jpeg(&raster)?;
        let image_stream = lopdf::xobject::image_from(jpeg)
            .map_err(|err| format!("嵌入高清页面图像失败：{err}"))?;
        let image_id = doc.add_object(image_stream);

        let content = Content {
            operations: vec![
                Operation::new("q", vec![]),
                Operation::new(
                    "cm",
                    vec![
                        LopdfObject::Real(raster.page_width),
                        0.into(),
                        0.into(),
                        LopdfObject::Real(raster.page_height),
                        0.into(),
                        0.into(),
                    ],
                ),
                Operation::new("Do", vec!["Im0".into()]),
                Operation::new("Q", vec![]),
            ],
        };
        let content_bytes = content
            .encode()
            .map_err(|err| format!("生成页面内容失败：{err}"))?;
        let content_id = doc.add_object(LopdfStream::new(dictionary! {}, content_bytes));

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                0.into(),
                0.into(),
                LopdfObject::Real(raster.page_width),
                LopdfObject::Real(raster.page_height),
            ],
            "Resources" => dictionary! {
                "XObject" => dictionary! {
                    "Im0" => image_id,
                },
            },
            "Contents" => content_id,
        });
        page_ids.push(page_id);
    }

    let page_count = page_ids.len() as i64;
    doc.objects.insert(
        pages_id,
        LopdfObject::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => page_ids.into_iter().map(LopdfObject::Reference).collect::<Vec<_>>(),
            "Count" => page_count,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(output)
        .map_err(|err| format!("写入导出 PDF 失败：{err}"))?;

    on_progress(ExportMessage::Done {
        path: output.to_path_buf(),
        pages: page_count as usize,
    });
    Ok(())
}

fn build_outline(lines: &[String]) -> Vec<Heading> {
    let mut outline: Vec<Heading> = lines
        .iter()
        .enumerate()
        .filter_map(|(line_index, line)| heading_from_line(line, line_index))
        .collect();

    if outline.is_empty() {
        for (line_index, line) in lines.iter().enumerate() {
            let text = line.trim();
            if text.is_empty() || text.chars().count() > 40 {
                continue;
            }
            if text.ends_with('。')
                || text.ends_with('，')
                || text.ends_with('；')
                || text.ends_with('：')
                || text.starts_with("http")
                || text.contains("://")
            {
                continue;
            }
            outline.push(Heading {
                level: 2,
                title: text.to_string(),
                line_index,
            });
            if outline.len() >= 40 {
                break;
            }
        }
    }

    outline
}

fn build_tree(outline: &[Heading]) -> Vec<HeadingNode> {
    let mut roots = Vec::new();
    for heading in outline {
        insert_node(
            &mut roots,
            HeadingNode {
                heading: heading.clone(),
                children: Vec::new(),
            },
        );
    }
    roots
}

fn insert_node(nodes: &mut Vec<HeadingNode>, node: HeadingNode) {
    if let Some(last) = nodes.last_mut() {
        if node.heading.level > last.heading.level {
            insert_node(&mut last.children, node);
            return;
        }
    }
    nodes.push(node);
}

fn heading_from_line(line: &str, line_index: usize) -> Option<Heading> {
    let text = line.trim();
    if text.is_empty() {
        return None;
    }

    let hashes = text.chars().take_while(|ch| *ch == '#').count();
    if (1..=6).contains(&hashes) && text.as_bytes().get(hashes) == Some(&b' ') {
        let title = text[hashes..].trim();
        if !title.is_empty() {
            return Some(Heading {
                level: hashes,
                title: title.to_string(),
                line_index,
            });
        }
    }

    if text.starts_with('第') {
        if let Some(position) = text.find(|ch| matches!(ch, '章' | '节' | '篇' | '部')) {
            let width = text[position..].chars().next().map(char::len_utf8).unwrap_or(0);
            let title = text[position + width..].trim();
            if !title.is_empty() {
                return Some(Heading {
                    level: 1,
                    title: title.to_string(),
                    line_index,
                });
            }
        }
    }

    let mut parts = text.splitn(2, char::is_whitespace);
    let number = parts
        .next()?
        .trim_end_matches(|ch| matches!(ch, '.' | '、'));
    let rest = parts.next()?.trim();
    if !number.is_empty()
        && number
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.')
        && !rest.is_empty()
    {
        let level = number.split('.').count();
        if level <= 5 {
            return Some(Heading {
                level,
                title: rest.to_string(),
                line_index,
            });
        }
    }

    None
}

impl eframe::App for DocViewApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_open_requests();
        self.poll_pdf_renders(ui.ctx());
        self.poll_export();
        if self.export_running {
            ui.ctx().request_repaint();
        }

        let dropped = ui.ctx().input(|input| {
            input
                .raw
                .dropped_files
                .first()
                .map(|file| file.path().to_path_buf())
        });
        if let Some(path) = dropped {
            if path.is_file() {
                self.open(path);
            }
        }

        egui::Panel::top("toolbar")
            .frame(toolbar_frame())
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.menu_button("文档", |ui| {
                        if ui.button("打开文件…").clicked() {
                            ui.close();
                            let picked = rfd::FileDialog::new()
                                .add_filter("文档", &["pdf", "docx", "txt", "md"])
                                .pick_file();
                            if let Some(path) = picked {
                                self.open(path);
                            }
                        }
                        ui.separator();
                        if ui.button("重新识别目录").clicked() {
                            ui.close();
                            self.refresh_outline();
                        }
                    });

                    if self.pdf.is_some() {
                        self.render_pdf_config_menu(ui);
                    }

                    ui.separator();

                    ui.label(RichText::new("查找").strong());
                    ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text("输入关键词")
                            .desired_width(220.0),
                    );
                    ui.checkbox(&mut self.case_sensitive, "区分大小写");

                    ui.separator();

                    ui.label(RichText::new("视图").strong());
                    if ui
                        .selectable_label(self.view_mode == ViewMode::Text, "文本")
                        .clicked()
                    {
                        self.view_mode = ViewMode::Text;
                    }
                    if self.pdf.is_some()
                        && ui
                            .selectable_label(self.view_mode == ViewMode::Pdf, "PDF 页面")
                            .clicked()
                    {
                        self.view_mode = ViewMode::Pdf;
                    }
                    ui.separator();
                    ui.checkbox(&mut self.show_line_numbers, "行号");
                    ui.add(
                        egui::Slider::new(&mut self.context, 0usize..=5usize).text("上下文"),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.sidebar_font_size)
                            .range(10.0..=28.0)
                            .speed(0.5)
                            .prefix("目录字号 "),
                    );
                    if self.view_mode == ViewMode::Pdf {
                        let mut zoom_percent = self.display_zoom * 100.0;
                        if ui
                            .add(
                                egui::DragValue::new(&mut zoom_percent)
                                    .range(25.0..=800.0)
                                    .speed(5.0)
                                    .prefix("页面缩放 ")
                                    .suffix("%"),
                            )
                            .changed()
                        {
                            self.set_display_zoom(zoom_percent / 100.0);
                        }
                    } else {
                        ui.add(
                            egui::DragValue::new(&mut self.reader_font_size)
                                .range(10.0..=32.0)
                                .speed(0.5)
                                .prefix("正文字号 "),
                        );
                    }
                });

                if let Some(path) = &self.path {
                    ui.label(
                        RichText::new(path.display().to_string())
                            .small()
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                }
            });

        egui::Panel::left("sidebar")
            .default_size(260.0)
            .min_size(200.0)
            .max_size(420.0)
            .resizable(true)
            .frame(
                egui::Frame::default()
                    .fill(Color32::from_rgb(243, 246, 250))
                    .stroke(egui::Stroke::new(1.0, Color32::from_rgb(226, 232, 240)))
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ui, |ui| {
                if self.view_mode == ViewMode::Pdf && self.pdf.is_some() {
                    if !self.pdf_toc_tree.is_empty() {
                        ui.label(RichText::new("文档标题").strong());
                        ui.add_space(4.0);
                        let tree = self.pdf_toc_tree.clone();
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            self.render_pdf_toc(ui, &tree, 0);
                        });
                        return;
                    }

                    ui.label(RichText::new("页面列表").strong());
                    ui.add_space(4.0);

                    let page_count = self.pdf_page_count;
                    let mut current = self.pdf_page;
                    let font_size = self.sidebar_font_size;
                    if page_count == 0 {
                        ui.label(
                            RichText::new("当前 PDF 没有页面")
                                .small()
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                        return;
                    }

                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for page in 0..page_count {
                            let label = RichText::new(format!("第 {} 页", page + 1)).size(font_size);
                            let response = ui.selectable_label(current == page, label);
                            if response.clicked() {
                                self.set_pdf_page(page);
                                current = page;
                                response.scroll_to_me(Some(egui::Align::TOP));
                            }
                        }
                    });
                    return;
                }

                ui.label(RichText::new("文档目录").strong());
                ui.add_space(4.0);

                if self.outline.is_empty() {
                    ui.label(
                        RichText::new("打开文档后显示章节目录；也可从“文档”菜单重新识别")
                            .small()
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                    return;
                }

                let tree = self.outline_tree.clone();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.render_outline(ui, &tree, 0);
                });
            });

        let (rows, match_count) = self.visible_rows();
        let scroll_target = self.pending_scroll.take();

        egui::Panel::bottom("status")
            .frame(toolbar_frame())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let sidebar_status = if self.view_mode == ViewMode::Pdf && self.pdf.is_some() {
                        if self.pdf_toc.is_empty() {
                            format!("页面 {} 页", self.pdf_page_count)
                        } else {
                            format!("标题 {} 项", self.pdf_toc.len())
                        }
                    } else {
                        format!("目录 {} 项", self.outline.len())
                    };
                    ui.label(
                        RichText::new(sidebar_status)
                            .small()
                            .color(Color32::from_rgb(100, 116, 139)),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!("共 {} 行", self.lines.len()))
                            .small()
                            .color(Color32::from_rgb(100, 116, 139)),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!("命中 {match_count} 行"))
                            .small()
                            .color(Color32::from_rgb(100, 116, 139)),
                    );
                    if self.pdf.is_some() {
                        ui.separator();
                        ui.label(
                            RichText::new(format!(
                                "PDF {}/{} 页 · {} DPI · 缩放 {:.0}%",
                                self.pdf_page + 1,
                                self.pdf_page_count,
                                self.render_dpi.round() as u32,
                                self.display_zoom * 100.0
                            ))
                            .small()
                            .color(Color32::from_rgb(100, 116, 139)),
                        );
                        if let Some((width, height)) = self.pdf_render_sizes.get(&self.pdf_page) {
                            ui.separator();
                            ui.label(
                                RichText::new(format!("位图 {width}×{height}"))
                                    .small()
                                    .color(Color32::from_rgb(100, 116, 139)),
                            );
                        }
                        if let Some(error) = &self.pdf_render_error {
                            ui.separator();
                            ui.colored_label(Color32::from_rgb(220, 38, 38), error);
                        }
                    }
                    if let Some(error) = &self.error {
                        ui.separator();
                        ui.colored_label(Color32::from_rgb(220, 38, 38), error);
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(Color32::from_rgb(235, 239, 245))
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ui, |ui| {
                if self.view_mode == ViewMode::Pdf {
                    self.render_pdf_view(ui);
                    return;
                }

                egui::Frame::default()
                    .fill(Color32::WHITE)
                    .stroke(egui::Stroke::new(1.0, Color32::from_rgb(219, 226, 235)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(28, 22))
                    .show(ui, |ui| {
                        if rows.is_empty() {
                            let message = if self.lines.is_empty() {
                                "从顶部“文档”菜单打开文件"
                            } else {
                                "没有匹配的行，试试其他关键词"
                            };
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    RichText::new(message)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            });
                            return;
                        }

                        let title = self
                            .path
                            .as_ref()
                            .and_then(|path| path.file_name())
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        ui.label(
                            RichText::new(title)
                                .size(self.reader_font_size + 5.0)
                                .strong(),
                        );
                        ui.separator();
                        ui.add_space(6.0);

                        egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(ui, |ui| {
                                for (index, is_match) in rows {
                                    let Some(line) = self.lines.get(index) else {
                                        continue;
                                    };
                                    let is_selected = self.selected_heading == Some(index);
                                    let response = if self.show_line_numbers {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("{:>4}", index + 1))
                                                    .size(self.reader_font_size - 1.0)
                                                    .monospace()
                                                    .color(Color32::from_rgb(180, 190, 203)),
                                            );
                                            ui.separator();
                                            render_line(
                                                ui,
                                                line,
                                                is_match,
                                                is_selected,
                                                self.reader_font_size,
                                            )
                                        })
                                        .inner
                                    } else {
                                        render_line(
                                            ui,
                                            line,
                                            is_match,
                                            is_selected,
                                            self.reader_font_size,
                                        )
                                    };
                                    if scroll_target == Some(index) {
                                        response.scroll_to_me(Some(egui::Align::TOP));
                                    }
                                    ui.add_space(6.0);
                                }
                            });
                    });
            });
    }
}

fn render_line(
    ui: &mut egui::Ui,
    line: &str,
    is_match: bool,
    is_selected: bool,
    font_size: f32,
) -> egui::Response {
    let text = RichText::new(line)
        .size(font_size)
        .color(Color32::from_rgb(30, 41, 59));
    let text = if is_selected {
        text.background_color(Color32::from_rgb(219, 234, 254))
    } else if is_match {
        text.background_color(Color32::from_rgb(255, 237, 186))
    } else {
        text
    };
    ui.label(text)
}

fn toolbar_frame() -> egui::Frame {
    egui::Frame::default()
        .fill(Color32::from_rgb(247, 249, 252))
        .stroke(egui::Stroke::new(1.0, Color32::from_rgb(226, 232, 240)))
        .inner_margin(egui::Margin::symmetric(16, 10))
}

fn configure_style(ctx: &egui::Context) {
    ctx.set_zoom_factor(1.08);

    let mut visuals = Visuals::light();
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.selection.bg_fill = Color32::from_rgb(191, 219, 254);
    ctx.set_visuals(visuals);

    let mut fonts = FontDefinitions::default();
    if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/msyh.ttc") {
        fonts.font_data.insert(
            "yahei".to_string(),
            Arc::new(FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "yahei".to_string());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("yahei".to_string());
    }
    ctx.set_fonts(fonts);
}

fn send_to_running_instance(path: Option<&Path>) -> bool {
    let Ok(mut stream) = TcpStream::connect(SINGLE_INSTANCE_ADDR) else {
        return false;
    };
    let text = path
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let _ = stream.write_all(text.as_bytes());
    let _ = stream.flush();
    true
}

fn spawn_single_instance_listener(tx: Sender<PathBuf>) -> bool {
    let Ok(listener) = TcpListener::bind(SINGLE_INSTANCE_ADDR) else {
        return false;
    };
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut buffer = Vec::new();
            let _ = stream.read_to_end(&mut buffer);
            let text = String::from_utf8_lossy(&buffer).trim().to_string();
            if !text.is_empty() {
                let _ = tx.send(PathBuf::from(text));
            }
        }
    });
    true
}

fn main() -> eframe::Result<()> {
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);
    let (open_tx, open_rx) = mpsc::channel();
    if !spawn_single_instance_listener(open_tx)
        && send_to_running_instance(initial_path.as_deref())
    {
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(egui::vec2(1240.0, 760.0))
            .with_min_inner_size(egui::vec2(860.0, 520.0)),
        ..Default::default()
    };

    eframe::run_native(
        "docview - 只读文档查看",
        options,
        Box::new(move |cc| {
            configure_style(&cc.egui_ctx);
            let mut app = DocViewApp::default();
            app.open_request_rx = Some(open_rx);
            if let Some(path) = initial_path {
                app.open(path);
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterizes_pdf_page_to_rgba() {
        let pdf = Pdf::new(minimal_pdf("Hello PDF page")).expect("load pdf");
        let page = rasterize_pdf_page(&pdf, 0, 72, 2048).expect("render pdf page");

        assert!(page.width > 0);
        assert!(page.height > 0);
        assert_eq!(page.rgba.len(), page.width * page.height * 4);
    }

    #[test]
    fn exports_high_dpi_pdf() {
        let dir = std::env::temp_dir();
        let source = dir.join(format!("docview-source-{}.pdf", std::process::id()));
        let output = dir.join(format!("docview-export-{}.pdf", std::process::id()));
        fs::write(&source, minimal_pdf("Hello export")).expect("write source pdf");

        let result = export_high_dpi_pdf(&source, &output, 72, ExportScope::All, |_| {});
        let exported = fs::read(&output).expect("read exported pdf");

        assert!(result.is_ok());
        assert!(exported.starts_with(b"%PDF"));

        let _ = fs::remove_file(source);
        let _ = fs::remove_file(output);
    }

    fn minimal_pdf(content: &str) -> Vec<u8> {
        let escaped = content
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        let stream = format!("BT /F1 12 Tf 72 720 Td ({escaped}) Tj ET\n");
        let objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
                .to_string()
                + "/Resources << /Font << /F1 5 0 R >> >> >>",
            format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];

        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{}\nendobj\n", index + 1, object));
        }

        let xref_offset = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
        pdf.push_str("0000000000 65535 f \n");
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_offset
        ));
        pdf.into_bytes()
    }
}
