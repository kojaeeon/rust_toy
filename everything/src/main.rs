use eframe::egui;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use toy_everything::{scan, Index, Query};

const RESULT_LIMIT: usize = 1000;

#[derive(Default)]
struct SearchApp {
    folder: String,
    query: String,
    index: Option<Index>,
    pending: Option<Receiver<(PathBuf, io::Result<Index>)>>,
    indexed_folder: Option<PathBuf>,
    matching: Vec<usize>,
    truncated: bool,
    message: String,
    selected: Option<usize>,
}

impl SearchApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        Self {
            folder: std::env::args_os()
                .nth(1)
                .map(PathBuf::from)
                .or_else(|| std::env::current_dir().ok())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ..Self::default()
        }
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        let path = self.folder.trim().trim_matches('"');
        if path.is_empty() || self.pending.is_some() {
            return;
        }
        let path = PathBuf::from(path);
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = scan(&path);
            let _ = sender.send((path, result));
            ctx.request_repaint();
        });
        self.pending = Some(receiver);
        self.message.clear();
    }

    fn receive_scan(&mut self) {
        let Some(pending) = &self.pending else { return };
        let reply = match pending.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        self.pending = None;
        match reply {
            Some((path, Ok(index))) => {
                self.index = Some(index);
                self.indexed_folder = Some(path);
                self.refresh_results();
            }
            Some((_, Err(error))) => self.message = format!("폴더를 색인하지 못했어요: {error}"),
            None => self.message = "폴더 색인이 중단됐어요.".into(),
        }
    }

    fn refresh_results(&mut self) {
        self.selected = None;
        self.matching.clear();
        self.truncated = false;
        let Some(index) = &self.index else { return };
        let query = Query::parse(&self.query);
        for (i, entry) in index.entries.iter().enumerate() {
            if query.matches(entry) {
                if self.matching.len() == RESULT_LIMIT {
                    self.truncated = true;
                    break;
                }
                self.matching.push(i);
            }
        }
    }

    fn open(&mut self, path: &Path) {
        self.message = match open_path(path) {
            Ok(()) => String::new(),
            Err(error) => format!("열 수 없어요: {error}"),
        };
    }
}

impl eframe::App for SearchApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive_scan();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Toy Everything");
            ui.horizontal(|ui| {
                ui.label("색인 폴더");
                let response =
                    ui.add(egui::TextEdit::singleline(&mut self.folder).desired_width(360.0));
                let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui
                    .add_enabled(
                        self.pending.is_none(),
                        egui::Button::new("폴더 색인 / 갱신"),
                    )
                    .clicked()
                    || enter
                {
                    self.start_scan(ctx);
                }
                if self.pending.is_some() {
                    ui.spinner();
                }
            });
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .desired_width(f32::INFINITY)
                    .hint_text("파일 이름, ext:sql, folder:, path:\"work project\""),
            );
            if search.changed() {
                self.refresh_results();
            }
            if let (Some(index), Some(folder)) = (&self.index, &self.indexed_folder) {
                ui.small(format!(
                    "{} · 색인 {}개 · 결과 {}{}개 · 접근 불가/링크 제외 {}개",
                    folder.display(),
                    index.entries.len(),
                    self.matching.len(),
                    if self.truncated { "+" } else { "" },
                    index.skipped
                ));
            } else {
                ui.small("폴더 경로를 입력하고 색인 버튼을 누르세요. 파일 내용은 읽지 않습니다.");
            }
            if !self.message.is_empty() {
                ui.label(egui::RichText::new(&self.message).color(ui.visuals().error_fg_color));
            }
            ui.separator();

            let mut open = None;
            let Some(index) = &self.index else { return };
            if let Some(i) = self.selected {
                let entry = &index.entries[i];
                ui.horizontal(|ui| {
                    if ui.button("열기").clicked() {
                        open = Some(entry.path.clone());
                    }
                    if ui.button("상위 폴더").clicked() {
                        open = entry.path.parent().map(Path::to_path_buf);
                    }
                    if ui.button("경로 복사").clicked() {
                        ctx.copy_text(entry.path.to_string_lossy().into_owned());
                    }
                });
            }
            egui::ScrollArea::both().show_rows(ui, 22.0, self.matching.len(), |ui, rows| {
                for row in rows {
                    let i = self.matching[row];
                    let entry = &index.entries[i];
                    ui.horizontal(|ui| {
                        let kind = if entry.directory { "폴더" } else { "파일" };
                        let title = format!("{kind}  {}", entry.name);
                        let response = ui.selectable_label(self.selected == Some(i), title);
                        if response.clicked() {
                            self.selected = Some(i);
                        }
                        if response.double_clicked() {
                            open = Some(entry.path.clone());
                        }
                        if let Some(bytes) = entry.size {
                            ui.small(format!("{bytes} B"));
                        }
                        if let Some(parent) = entry.path.parent() {
                            ui.weak(parent.to_string_lossy());
                        }
                    });
                }
            });
            if let Some(path) = open {
                self.open(&path);
            }
        });
    }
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
    if let Some(bytes) = candidates
        .into_iter()
        .flatten()
        .find_map(|path| std::fs::read(path).ok())
    {
        let mut fonts = egui::FontDefinitions::default();
        fonts
            .font_data
            .insert("cjk".to_owned(), egui::FontData::from_owned(bytes).into());
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("cjk".to_owned());
        ctx.set_fonts(fonts);
    }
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

fn main() -> eframe::Result {
    if let Some(status) = toy_everything::cli::run_command() {
        std::process::exit(status);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1000.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Toy Everything",
        options,
        Box::new(|cc| Ok(Box::new(SearchApp::new(cc)))),
    )
}
