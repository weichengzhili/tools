use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use docview::{extract, search};
use eframe::egui;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, RichText, Visuals};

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
}

impl Default for DocViewApp {
    fn default() -> Self {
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
        }
    }
}

impl DocViewApp {
    fn refresh_outline(&mut self) {
        self.outline = build_outline(&self.lines);
        self.outline_tree = build_tree(&self.outline);
        self.collapsed.clear();
        self.selected_heading = None;
    }

    fn open(&mut self, path: PathBuf) {
        match extract::extract_text(&path) {
            Ok(text) => {
                self.path = Some(path);
                self.lines = text
                    .lines()
                    .map(|line| line.trim_end().to_string())
                    .collect();
                self.refresh_outline();
                self.pending_scroll = None;
                self.error = None;
            }
            Err(err) => {
                self.path = None;
                self.lines.clear();
                self.outline.clear();
                self.outline_tree.clear();
                self.collapsed.clear();
                self.selected_heading = None;
                self.pending_scroll = None;
                self.error = Some(err.to_string());
            }
        }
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
                    ui.add(
                        egui::DragValue::new(&mut self.reader_font_size)
                            .range(10.0..=32.0)
                            .speed(0.5)
                            .prefix("正文字号 "),
                    );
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
                    ui.label(
                        RichText::new(format!("目录 {} 项", self.outline.len()))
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

fn main() -> eframe::Result<()> {
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);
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
            if let Some(path) = initial_path {
                app.open(path);
            }
            Ok(Box::new(app))
        }),
    )
}
