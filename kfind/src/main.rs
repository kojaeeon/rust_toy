use eframe::egui::{self, pos2, vec2, Color32, FontId, Rect, Stroke};
use kfind::{
    cli::{desktop_index, WhereQuery},
    Entry, Index,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver},
        Arc,
    },
};

const RESULT_LIMIT: usize = 1000;
const ROW: f32 = 41.0;
const INK: Color32 = Color32::from_rgb(25, 37, 54);
const MUTED: Color32 = Color32::from_rgb(77, 98, 125);
const LINE: Color32 = Color32::from_rgb(223, 231, 242);
const BLUE: Color32 = Color32::from_rgb(9, 101, 216);
const WHITE: Color32 = Color32::WHITE;

struct Results {
    rows: Vec<usize>,
    truncated: bool,
}

struct SearchApp {
    portable: bool,
    query: String,
    index: Option<Arc<Index>>,
    load: Option<Receiver<io::Result<Index>>>,
    results: Option<Results>,
    search: Option<Receiver<Results>>,
    revision: Arc<AtomicU64>,
    selected: Option<usize>,
    error: String,
    notice: String,
    focus_on_start: bool,
    scroll_y: f32,
    list_height: f32,
    scroll_target: Option<f32>,
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    Reveal,
    CopyName,
    CopyPath,
}

impl SearchApp {
    fn new(cc: &eframe::CreationContext<'_>, portable: bool) -> Self {
        let ctx = &cc.egui_ctx;
        configure_fonts(ctx);
        let mut visuals = egui::Visuals::light();
        visuals.override_text_color = Some(INK);
        visuals.panel_fill = WHITE;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        visuals.selection.bg_fill = Color32::from_rgb(213, 232, 255);
        ctx.set_visuals(visuals);
        let mut app = Self {
            portable,
            query: String::new(),
            index: None,
            load: None,
            results: None,
            search: None,
            revision: Arc::new(AtomicU64::new(0)),
            selected: None,
            error: String::new(),
            notice: String::new(),
            focus_on_start: true,
            scroll_y: 0.0,
            list_height: 0.0,
            scroll_target: None,
        };
        app.reload(ctx);
        app
    }

    fn reload(&mut self, ctx: &egui::Context) {
        if self.load.is_some() {
            return;
        }
        self.revision.fetch_add(1, Ordering::Relaxed);
        self.search = None;
        self.results = None;
        self.index = None;
        self.selected = None;
        self.error.clear();
        self.notice.clear();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let portable = self.portable;
        std::thread::spawn(move || {
            let _ = tx.send(desktop_index(portable));
            ctx.request_repaint();
        });
        self.load = Some(rx);
    }

    fn apply_replies(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.load {
            match rx.try_recv() {
                Ok(result) => {
                    self.load = None;
                    match result {
                        Ok(index) => {
                            self.index = Some(Arc::new(index));
                            self.search(ctx);
                        }
                        Err(e) => {
                            self.error = if e.kind() == io::ErrorKind::NotFound {
                                "사용할 수 있는 색인이 없어요. CLI에서 --index-folder 또는 --index-ntfs 실행 후 F5를 누르세요.".into()
                            } else {
                                format!("저장된 색인을 읽지 못했어요: {e}")
                            };
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.load = None;
                    self.error = "색인 읽기가 중단됐어요.".into();
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if let Some(rx) = &self.search {
            match rx.try_recv() {
                Ok(results) => {
                    self.results = Some(results);
                    self.search = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.search = None;
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
    }

    fn search(&mut self, ctx: &egui::Context) {
        let generation = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
        self.selected = None;
        self.results = None;
        self.search = None;
        self.scroll_target = Some(0.0);
        self.notice.clear();
        let Some(index) = self.index.clone() else {
            return;
        };
        let revision = Arc::clone(&self.revision);
        let query = WhereQuery::desktop(&self.query);
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut found = Results {
                rows: Vec::new(),
                truncated: false,
            };
            for (i, e) in index.entries.iter().enumerate() {
                if i % 256 == 0 && revision.load(Ordering::Relaxed) != generation {
                    return;
                }
                if query.matches_entry(e) {
                    if found.rows.len() == RESULT_LIMIT {
                        found.truncated = true;
                        break;
                    }
                    found.rows.push(i);
                }
            }
            let _ = tx.send(found);
            ctx.request_repaint();
        });
        self.search = Some(rx);
    }

    fn action(&mut self, ctx: &egui::Context, action: Action) {
        let Some(entry) = self
            .selected
            .and_then(|i| self.results.as_ref()?.rows.get(i))
            .and_then(|&i| self.index.as_ref()?.entries.get(i))
        else {
            return;
        };
        let result = match action {
            Action::Open => open_path(&entry.path).map(|_| ""),
            Action::Reveal => reveal_path(&entry.path).map(|_| ""),
            Action::CopyName => {
                ctx.copy_text(entry.name.clone());
                Ok("파일명을 복사했어요.")
            }
            Action::CopyPath => {
                ctx.copy_text(entry.path.to_string_lossy().into_owned());
                Ok("절대경로를 복사했어요.")
            }
        };
        self.notice = match result {
            Ok(text) => text.into(),
            Err(e) => format!("열 수 없어요: {e}"),
        };
    }

    fn keyboard(&mut self, ctx: &egui::Context, search_id: egui::Id) {
        let search_focused = ctx.memory(|m| m.has_focus(search_id));
        let count = self.results.as_ref().map_or(0, |r| r.rows.len());
        if count == 0 {
            return;
        }
        let movement = ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                1
            } else if !search_focused && i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                -1
            } else {
                0
            }
        });
        if movement != 0 {
            ctx.memory_mut(|m| m.surrender_focus(search_id));
            let next = self.selected.map_or(0, |row| {
                (row as isize + movement).clamp(0, count as isize - 1) as usize
            });
            let position = next as f32 * ROW;
            if position < self.scroll_y {
                self.scroll_target = Some(position);
            } else if position + ROW > self.scroll_y + self.list_height {
                self.scroll_target = Some((position + ROW - self.list_height).max(0.0));
            }
            self.selected = Some(next);
            return;
        }
        if search_focused || self.selected.is_none() {
            return;
        }
        let action = ctx.input_mut(|i| {
            // eframe translates the native Ctrl+C press into Event::Copy, including
            // Ctrl+Shift+C. A same-frame key release retains the original modifiers.
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let shift = i.modifiers.shift
                || i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key: egui::Key::C, modifiers, .. }
                    if modifiers.command && modifiers.shift)
                });
            if copy {
                i.events.retain(|e| !matches!(e, egui::Event::Copy));
                Some(if shift {
                    Action::CopyPath
                } else {
                    Action::CopyName
                })
            } else if i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter) {
                Some(Action::Reveal)
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                Some(Action::Open)
            } else {
                None
            }
        });
        if let Some(action) = action {
            self.action(ctx, action);
        }
    }

    fn search_bar(&mut self, ui: &mut egui::Ui, search_id: egui::Id, focus: bool) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 48.0), egui::Sense::hover());
        let box_rect = rect.shrink(1.0);
        ui.painter().rect_filled(box_rect, 8, WHITE);
        let field = Rect::from_min_max(rect.min + vec2(40.0, 2.0), rect.max - vec2(70.0, 2.0));
        let edit = ui.put(
            field,
            egui::TextEdit::singleline(&mut self.query)
                .id(search_id)
                .font(FontId::proportional(17.0))
                .hint_text("파일 또는 폴더 검색")
                .frame(false)
                .vertical_align(egui::Align::Center)
                .desired_width(field.width()),
        );
        if edit.changed() {
            self.search(ui.ctx());
        }
        if focus {
            edit.request_focus();
        }
        let active = edit.has_focus() || focus;
        ui.painter().rect_stroke(
            box_rect,
            8,
            Stroke::new(
                1.0_f32,
                if active {
                    Color32::from_rgb(137, 176, 225)
                } else {
                    LINE
                },
            ),
            egui::StrokeKind::Inside,
        );
        if active {
            ui.painter().line_segment(
                [
                    pos2(rect.left() + 9.0, rect.bottom() - 2.0),
                    pos2(rect.right() - 9.0, rect.bottom() - 2.0),
                ],
                Stroke::new(2.0_f32, BLUE),
            );
        }
        magnifier(
            ui.painter(),
            pos2(rect.left() + 18.0, rect.center().y - 1.0),
            MUTED,
        );
        let key =
            Rect::from_center_size(pos2(rect.right() - 36.0, rect.center().y), vec2(50.0, 24.0));
        ui.painter()
            .rect_filled(key, 5, Color32::from_rgb(242, 246, 252));
        ui.painter().text(
            key.center(),
            egui::Align2::CENTER_CENTER,
            "Ctrl+F",
            FontId::proportional(11.5),
            MUTED,
        );
    }
}

impl eframe::App for SearchApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_replies(ctx);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5)) {
            self.reload(ctx);
        }
        let search_id = egui::Id::new("kfind-search");
        let focus = std::mem::take(&mut self.focus_on_start)
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
        if !focus {
            self.keyboard(ctx, search_id);
        }
        egui::TopBottomPanel::top("search")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(245, 248, 252))
                    .inner_margin(egui::Margin::symmetric(22, 15))
                    .stroke(Stroke::new(1.0_f32, LINE)),
            )
            .show(ctx, |ui| self.search_bar(ui, search_id, focus));
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(WHITE)
                    .inner_margin(egui::Margin::symmetric(18, 9))
                    .stroke(Stroke::new(1.0_f32, LINE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let message = if !self.notice.is_empty() {
                        self.notice.clone()
                    } else if self.load.is_some() {
                        "저장된 색인을 읽는 중…".into()
                    } else if self.search.is_some() {
                        "검색 중…".into()
                    } else if let Some(results) = &self.results {
                        if results.truncated {
                            format!("처음 {}개 결과 표시", RESULT_LIMIT)
                        } else {
                            format!("{}개 결과", results.rows.len())
                        }
                    } else {
                        "색인 없음".into()
                    };
                    ui.label(egui::RichText::new(message).size(12.5).color(MUTED));
                    if ui.available_width() > 330.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new("더블클릭 열기  ·  F5 색인 다시 읽기")
                                    .size(12.5)
                                    .color(MUTED),
                            );
                        });
                    }
                });
            });
        let mut action = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(WHITE))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (header, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), egui::Sense::hover());
                let division = header.left() + split(header.width());
                ui.painter()
                    .rect_filled(header, 0, Color32::from_rgb(249, 251, 254));
                ui.painter().hline(
                    header.x_range(),
                    header.bottom(),
                    Stroke::new(1.0_f32, LINE),
                );
                ui.painter().text(
                    pos2(header.left() + 43.0, header.center().y),
                    egui::Align2::LEFT_CENTER,
                    "이름",
                    FontId::proportional(13.5),
                    MUTED,
                );
                ui.painter().text(
                    pos2(division, header.center().y),
                    egui::Align2::LEFT_CENTER,
                    "위치",
                    FontId::proportional(13.5),
                    MUTED,
                );
                let (Some(results), Some(index)) = (&self.results, &self.index) else {
                    let (title, hint) = if self.error.is_empty() {
                        ("저장된 색인을 읽는 중", "")
                    } else {
                        ("색인을 열 수 없어요", self.error.as_str())
                    };
                    empty_state(ui, title, hint);
                    return;
                };
                if results.rows.is_empty() {
                    empty_state(
                        ui,
                        "검색 결과가 없어요",
                        "다른 파일명이나 확장자로 검색해 보세요.",
                    );
                    return;
                }
                let query = WhereQuery::desktop(&self.query);
                let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(offset) = self.scroll_target.take() {
                    scroll = scroll.vertical_scroll_offset(offset);
                }
                let output = scroll.show_rows(ui, ROW, results.rows.len(), |ui, rows| {
                    for row in rows {
                        let entry = &index.entries[results.rows[row]];
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(ui.available_width(), ROW),
                            egui::Sense::click(),
                        );
                        if response.clicked() || response.secondary_clicked() {
                            self.selected = Some(row);
                            ctx.memory_mut(|m| m.surrender_focus(search_id));
                        }
                        if response.double_clicked() {
                            self.selected = Some(row);
                            action = Some(Action::Open);
                        }
                        draw_row(
                            ui,
                            rect,
                            entry,
                            &query,
                            row,
                            self.selected == Some(row),
                            response.hovered(),
                            division,
                        );
                        response.clone().on_hover_text(entry.path.to_string_lossy());
                        response.context_menu(|ui| {
                            for (label, key, command) in [
                                ("열기", "Enter", Action::Open),
                                ("파일 위치 열기", "Ctrl+Enter", Action::Reveal),
                                ("파일명 복사", "Ctrl+C", Action::CopyName),
                                ("절대경로 복사", "Ctrl+Shift+C", Action::CopyPath),
                            ] {
                                if ui
                                    .add(egui::Button::new(label).shortcut_text(key))
                                    .clicked()
                                {
                                    self.selected = Some(row);
                                    action = Some(command);
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                });
                self.scroll_y = output.state.offset.y;
                self.list_height = output.inner_rect.height();
            });
        if let Some(command) = action {
            self.action(ctx, command);
        }
    }
}

fn split(width: f32) -> f32 {
    (width * 0.47).clamp(195.0, width - 98.0)
}

fn magnifier(p: &egui::Painter, center: egui::Pos2, color: Color32) {
    p.circle_stroke(center, 5.6, Stroke::new(1.7_f32, color));
    p.line_segment(
        [center + vec2(4.2, 4.2), center + vec2(9.1, 9.1)],
        Stroke::new(1.8_f32, color),
    );
}

fn empty_state(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.add_space(49.0);
    ui.vertical_centered(|ui| {
        let (icon, _) = ui.allocate_exact_size(vec2(38.0, 42.0), egui::Sense::hover());
        magnifier(ui.painter(), icon.center(), BLUE);
        ui.label(egui::RichText::new(title).size(17.0).strong());
        ui.add_space(7.0);
        if !hint.is_empty() {
            ui.label(egui::RichText::new(hint).size(13.0).color(MUTED));
        }
    });
}

fn draw_row(
    ui: &egui::Ui,
    rect: Rect,
    entry: &Entry,
    query: &WhereQuery,
    row: usize,
    selected: bool,
    hovered: bool,
    division: f32,
) {
    let p = ui.painter();
    if row % 2 == 0 {
        p.rect_filled(rect, 0, Color32::from_rgb(248, 250, 253));
    }
    let inset = rect.shrink2(vec2(5.0, 1.5));
    if selected {
        p.rect_filled(inset, 5, Color32::from_rgb(232, 242, 255));
        p.rect_stroke(
            inset,
            5,
            Stroke::new(1.0_f32, Color32::from_rgb(184, 213, 251)),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        p.rect_filled(inset, 5, Color32::from_rgb(239, 246, 255));
    }
    draw_icon(p, pos2(rect.left() + 17.0, rect.center().y - 10.0), entry);
    let name_left = rect.left() + 43.0;
    let font = FontId::proportional(15.5);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = (division - 12.0 - name_left).max(10.0);
    job.wrap.max_rows = 1;
    let mut cursor = 0;
    let normal = egui::TextFormat::simple(font.clone(), INK);
    let highlight = egui::TextFormat {
        background: Color32::from_rgb(190, 220, 255),
        color: Color32::from_rgb(18, 57, 110),
        font_id: font,
        ..Default::default()
    };
    for hit in query.highlights(&entry.name) {
        job.append(&entry.name[cursor..hit.start], 0.0, normal.clone());
        job.append(&entry.name[hit.clone()], 0.0, highlight.clone());
        cursor = hit.end;
    }
    job.append(&entry.name[cursor..], 0.0, normal);
    paint_job(p, name_left, rect.center().y, job);
    let parent = entry.path.parent().unwrap_or(&entry.path).to_string_lossy();
    let mut job = egui::text::LayoutJob::simple_singleline(
        parent.into_owned(),
        FontId::proportional(13.5),
        MUTED,
    );
    job.wrap.max_width = (rect.right() - 12.0 - division).max(10.0);
    job.wrap.max_rows = 1;
    paint_job(p, division, rect.center().y, job);
}

fn paint_job(p: &egui::Painter, x: f32, center_y: f32, job: egui::text::LayoutJob) {
    let galley = p.layout_job(job);
    p.galley(pos2(x, center_y - galley.size().y / 2.0), galley, INK);
}

fn draw_icon(p: &egui::Painter, origin: egui::Pos2, entry: &Entry) {
    let at = |x, y| origin + vec2(x, y);
    if entry.directory {
        p.rect_filled(
            Rect::from_min_max(at(1.0, 2.0), at(10.0, 9.0)),
            2,
            Color32::from_rgb(239, 172, 43),
        );
        p.rect_filled(
            Rect::from_min_max(at(0.0, 6.0), at(20.0, 19.0)),
            3,
            Color32::from_rgb(255, 207, 100),
        );
        p.rect_stroke(
            Rect::from_min_max(at(0.0, 6.0), at(20.0, 19.0)),
            3,
            Stroke::new(1.0_f32, Color32::from_rgb(219, 157, 38)),
            egui::StrokeKind::Inside,
        );
        return;
    }
    let accent = match entry
        .path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("sql" | "db" | "sqlite" | "sqlite3") => Color32::from_rgb(83, 108, 226),
        Some("xls" | "xlsx" | "csv" | "ods") => Color32::from_rgb(36, 132, 95),
        Some("md" | "rs" | "java" | "py" | "js" | "ts" | "html" | "xml" | "json" | "xfdl") => {
            Color32::from_rgb(122, 79, 201)
        }
        Some("pdf" | "ppt" | "pptx") => Color32::from_rgb(201, 69, 73),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg") => Color32::from_rgb(0, 127, 146),
        Some("zip" | "7z" | "gz" | "rar") => Color32::from_rgb(181, 112, 31),
        Some("doc" | "docx" | "odt" | "exe" | "msi") => BLUE,
        _ => Color32::from_rgb(101, 124, 151),
    };
    let edge = Stroke::new(1.0_f32, Color32::from_rgb(154, 171, 194));
    p.add(egui::Shape::convex_polygon(
        vec![
            at(2.0, 1.0),
            at(12.0, 1.0),
            at(18.0, 7.0),
            at(18.0, 20.0),
            at(2.0, 20.0),
        ],
        WHITE,
        edge,
    ));
    p.line_segment([at(12.0, 1.0), at(12.0, 7.0)], edge);
    p.line_segment([at(12.0, 7.0), at(18.0, 7.0)], edge);
    p.rect_filled(Rect::from_min_max(at(4.0, 10.0), at(16.0, 15.0)), 2, accent);
    p.line_segment([at(5.0, 17.0), at(15.0, 17.0)], edge);
}
fn configure_fonts(ctx: &egui::Context) {
    let candidates = [
        std::env::var_os("WINDIR").map(|dir| PathBuf::from(dir).join("Fonts").join("malgun.ttf")),
        Some(PathBuf::from(
            "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
        )),
        Some(PathBuf::from(
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        )),
    ];
    let mut fonts = egui::FontDefinitions::default();
    let proportional = fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default();
    if let Some(bytes) = std::env::var_os("WINDIR")
        .and_then(|dir| std::fs::read(PathBuf::from(dir).join("Fonts").join("segoeui.ttf")).ok())
    {
        fonts
            .font_data
            .insert("segoe".into(), egui::FontData::from_owned(bytes).into());
        proportional.insert(0, "segoe".into());
    }
    if let Some(bytes) = candidates
        .into_iter()
        .flatten()
        .find_map(|p| std::fs::read(p).ok())
    {
        fonts
            .font_data
            .insert("cjk".into(), egui::FontData::from_owned(bytes).into());
        proportional.push("cjk".into());
    }
    ctx.set_fonts(fonts);
}

#[cfg(windows)]
fn open_path(path: &Path) -> io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            window: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let file: Vec<_> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let null = std::ptr::null();
    // Passing no verb uses the Windows default action for this exact path.
    let code = unsafe { ShellExecuteW(std::ptr::null_mut(), null, file.as_ptr(), null, null, 1) };
    if code > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!("Windows Shell: {code}")))
    }
}

#[cfg(not(windows))]
fn open_path(path: &Path) -> io::Result<()> {
    let command = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(command).arg(path).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
fn reveal_path(path: &Path) -> io::Result<()> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoTaskMemFree(memory: *mut c_void);
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHParseDisplayName(
            name: *const u16,
            bind: *mut c_void,
            item: *mut *mut c_void,
            mask: u32,
            attrs: *mut u32,
        ) -> i32;
        fn SHOpenFolderAndSelectItems(
            folder: *const c_void,
            count: u32,
            children: *const *const c_void,
            flags: u32,
        ) -> i32;
    }
    let as_error = |hr: i32| io::Error::other(format!("Windows Explorer: 0x{:08X}", hr as u32));
    let path: Vec<_> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // CoInitializeEx belongs to this thread. With zero children, Explorer treats the
    // absolute PIDL as the item to select inside its parent.
    unsafe {
        let initialized = CoInitializeEx(ptr::null_mut(), 2);
        if initialized < 0 && initialized != 0x80010106_u32 as i32 {
            return Err(as_error(initialized));
        }
        let mut item = ptr::null_mut();
        let parsed = SHParseDisplayName(
            path.as_ptr(),
            ptr::null_mut(),
            &mut item,
            0,
            ptr::null_mut(),
        );
        let result = if parsed < 0 {
            Err(as_error(parsed))
        } else if item.is_null() {
            Err(io::Error::other("Windows Explorer returned no item"))
        } else {
            let hr = SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0);
            if hr < 0 {
                Err(as_error(hr))
            } else {
                Ok(())
            }
        };
        CoTaskMemFree(item);
        if initialized >= 0 {
            CoUninitialize();
        }
        result
    }
}

#[cfg(not(windows))]
fn reveal_path(path: &Path) -> io::Result<()> {
    open_path(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(path),
    )
}

#[cfg(windows)]
fn detach_own_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(processes: *mut u32, count: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut pids = [0; 2];
    // Leave an existing PowerShell/CMD session attached. Only hide a console
    // allocated exclusively for a GUI launch from Explorer.
    unsafe {
        if GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) == 1 {
            FreeConsole();
        }
    }
}

fn window_icon() -> egui::IconData {
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let xd = x as f32 + 0.5;
            let yd = y as f32 + 0.5;
            let r = ((xd - 13.0).powi(2) + (yd - 13.0).powi(2)).sqrt();
            let handle =
                (17.0..=24.0).contains(&xd) && (17.0..=24.0).contains(&yd) && (xd - yd).abs() < 1.7;
            let corner = ((xd - xd.clamp(6.0, 26.0)).powi(2) + (yd - yd.clamp(6.0, 26.0)).powi(2))
                .sqrt()
                > 6.0;
            rgba.extend_from_slice(if corner {
                &[0, 0, 0, 0]
            } else if (5.6..=7.4).contains(&r) || handle {
                &[255, 255, 255, 255]
            } else {
                &[9, 101, 216, 255]
            });
        }
    }
    egui::IconData {
        rgba,
        width: 32,
        height: 32,
    }
}

fn main() -> eframe::Result {
    if let Some(status) = kfind::cli::run_command() {
        std::process::exit(status);
    }
    #[cfg(windows)]
    detach_own_console();
    let portable = std::env::args_os().skip(1).any(|a| a == "--portable");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([944.0, 542.0])
            .with_min_inner_size([470.0, 285.0])
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "kfind",
        options,
        Box::new(move |cc| Ok(Box::new(SearchApp::new(cc, portable)))),
    )
}
