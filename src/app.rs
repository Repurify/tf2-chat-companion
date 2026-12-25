//! Minimal egui desktop UI for the TF2 Universal Chat Translator.
//!
//! Four pages: Translator (live feed + compose), Commands, Encryption, Settings.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align, Color32, Frame, Layout, RichText, ScrollArea, Stroke, TextEdit, Vec2};

use crate::config::{self, provider_label, AppConfig};
use crate::crypto;
use crate::engine::{self, EngineHandle, EngineMsg, SharedState, UiCmd};
use crate::history::{HistoryEntry, HistoryStore};
use crate::lang;
use crate::theme::{self, *};
use crate::updater;

// ---------------------------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Translator,
    Commands,
    Server,
    Encryption,
    Settings,
}

impl Page {
    const ALL: [Page; 5] = [Page::Translator, Page::Commands, Page::Server, Page::Encryption, Page::Settings];

    fn label(self) -> &'static str {
        match self {
            Page::Translator => "Translator",
            Page::Commands => "Commands",
            Page::Server => "Server",
            Page::Encryption => "Encryption",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Default, Clone, PartialEq)]
struct SecretsDraft {
    rcon_password: String,
    deepl_key: String,
    libretranslate_key: String,
    encryption_key: String,
}

pub fn run() -> eframe::Result<()> {
    // Keep the companion app a background citizen so TF2 (foreground game) keeps its CPU/GPU
    // scheduling priority: below-normal process class + Windows EcoQoS.
    crate::sys::tune_process_for_background();
    let cfg = AppConfig::load();
    let mut vb = egui::ViewportBuilder::default()
        .with_title("TF2 Chat Companion")
        .with_min_inner_size([760.0, 520.0])
        .with_icon(theme::app_icon());
    match (cfg.window_w, cfg.window_h) {
        (Some(w), Some(h)) => vb = vb.with_inner_size([w.max(760.0), h.max(520.0)]),
        _ => vb = vb.with_inner_size([960.0, 640.0]),
    }
    let options = eframe::NativeOptions { viewport: vb, ..Default::default() };
    eframe::run_native(
        "TF2 Chat Companion",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc, cfg)))),
    )
}

pub struct App {
    saved: AppConfig,
    draft: AppConfig,
    saved_secrets: SecretsDraft,
    secrets: SecretsDraft,
    show_pw: bool,
    page: Page,
    engine: EngineHandle,
    history: Vec<HistoryEntry>,
    hist_index: HashMap<u64, usize>,
    // translator page
    filter_channel: String,
    search: String,
    selected: Option<u64>,
    compose: String,
    // feedback
    flash: Option<(String, bool, Instant)>,
    rcon_test_rx: Option<Receiver<Result<String, String>>>,
    // updater
    upd: updater::UpdState,
    upd_rx: Option<Receiver<updater::UpdMsg>>,
    // window size persistence
    last_size: Vec2,
    last_size_save: Instant,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, cfg: AppConfig) -> Self {
        theme::install(&cc.egui_ctx);
        let engine = engine::spawn(cfg.clone()); // also clears history.jsonl for a fresh feed
        let store = HistoryStore::load(&config::history_path(), cfg.history_max.max(50));
        let history: Vec<HistoryEntry> = store.entries().to_vec();
        let mut hist_index = HashMap::new();
        for (i, e) in history.iter().enumerate() {
            hist_index.insert(e.id, i);
        }
        let saved_secrets = SecretsDraft {
            rcon_password: cfg.connection().password,
            deepl_key: cfg.deepl_key(),
            libretranslate_key: cfg.libretranslate_key(),
            encryption_key: cfg.encryption_key(),
        };
        let mut app = Self {
            saved: cfg.clone(),
            draft: cfg,
            secrets: saved_secrets.clone(),
            saved_secrets,
            show_pw: false,
            page: Page::Translator,
            engine,
            history,
            hist_index,
            filter_channel: "All".into(),
            search: String::new(),
            selected: None,
            compose: String::new(),
            flash: None,
            rcon_test_rx: None,
            upd: updater::UpdState::Idle,
            upd_rx: None,
            last_size: Vec2::new(960.0, 640.0),
            last_size_save: Instant::now(),
        };
        // Self-update: drop the previous exe left by an update, then check the latest release.
        if let Ok(cur) = std::env::current_exe() {
            let _ = std::fs::remove_file(cur.with_extension("exe.old"));
        }
        app.start_update_check(&cc.egui_ctx);
        app
    }

    // ---- settings ----------------------------------------------------------------------

    fn candidate_config(&self) -> AppConfig {
        let mut cfg = self.draft.clone();
        let _ = cfg.set_rcon_password(&self.secrets.rcon_password);
        let _ = cfg.set_deepl_key(&self.secrets.deepl_key);
        let _ = cfg.set_libretranslate_key(&self.secrets.libretranslate_key);
        let _ = cfg.set_encryption_key(&self.secrets.encryption_key);
        cfg
    }

    fn is_dirty(&self) -> bool {
        // DPAPI ciphertext changes on every encryption, so compare the plaintext drafts.
        let mut a = self.candidate_config();
        let mut b = self.saved.clone();
        a.rcon_password_dpapi = None;
        b.rcon_password_dpapi = None;
        a.deepl_key_dpapi = None;
        b.deepl_key_dpapi = None;
        a.libretranslate_key_dpapi = None;
        b.libretranslate_key_dpapi = None;
        a.encryption_key_dpapi = None;
        b.encryption_key_dpapi = None;
        a != b || self.secrets != self.saved_secrets
    }

    fn apply_settings(&mut self) {
        let cfg = self.candidate_config();
        match cfg.save() {
            Ok(()) => {
                self.saved = cfg.clone();
                self.draft = cfg.clone();
                self.saved_secrets = self.secrets.clone();
                let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::ApplyConfig(Box::new(cfg))));
                self.flash = Some(("Settings saved".into(), false, Instant::now()));
            }
            Err(e) => self.flash = Some((format!("Could not save settings: {e}"), true, Instant::now())),
        }
    }

    // ---- engine drain ------------------------------------------------------------------

    fn drain_engine(&mut self) {
        while let Ok(entry) = self.engine.entries.try_recv() {
            if let Some(&i) = self.hist_index.get(&entry.id) {
                self.history[i] = entry;
            } else {
                self.hist_index.insert(entry.id, self.history.len());
                self.history.push(entry);
            }
        }
        let max = self.saved.history_max.max(50);
        if self.history.len() > max + 500 {
            let drop_n = self.history.len() - max;
            self.history.drain(0..drop_n);
            self.hist_index.clear();
            for (i, e) in self.history.iter().enumerate() {
                self.hist_index.insert(e.id, i);
            }
        }
    }

    fn poll_rcon_test(&mut self) {
        if let Some(rx) = &self.rcon_test_rx {
            if let Ok(res) = rx.try_recv() {
                match res {
                    Ok(s) => self.flash = Some((s, false, Instant::now())),
                    Err(e) => self.flash = Some((e, true, Instant::now())),
                }
                self.rcon_test_rx = None;
            }
        }
    }

    fn start_rcon_test(&mut self) {
        let cfg = self.candidate_config();
        let conn = cfg.connection();
        let (tx, rx) = std::sync::mpsc::channel();
        self.rcon_test_rx = Some(rx);
        std::thread::spawn(move || {
            use crate::rcon::{RconClient, RconEvent};
            if !conn.has_password() {
                let _ = tx.send(Err("No RCON password entered".to_string()));
                return;
            }
            let (etx, erx) = std::sync::mpsc::channel();
            let mut client = RconClient::new();
            let started = Instant::now();
            match client.connect(&conn.addr(), &conn.password, config::CONNECT_TIMEOUT, etx) {
                Ok(()) => {
                    let ms = started.elapsed().as_millis();
                    let mut echo_ok: Option<bool> = None;
                    if let Ok(id) = client.send("echo TF2CT_TEST") {
                        let deadline = Instant::now() + Duration::from_secs(2);
                        while Instant::now() < deadline {
                            if let Ok(RconEvent::Reply { id: rid, body, .. }) =
                                erx.recv_timeout(Duration::from_millis(150))
                            {
                                if rid == id {
                                    echo_ok = Some(body.contains("TF2CT_TEST"));
                                    break;
                                }
                            }
                        }
                    }
                    client.disconnect();
                    match echo_ok {
                        Some(true) => {
                            let _ = tx.send(Ok(format!("RCON OK - {} answered in {ms} ms (echo test passed)", conn.addr())));
                        }
                        _ => {
                            let _ = tx.send(Err("Authenticated but no echo reply - check the RCON port/password and that TF2 is in a map".into()));
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        });
    }

    // ---- updater -----------------------------------------------------------------------

    fn start_update_check(&mut self, ctx: &egui::Context) {
        self.upd = updater::UpdState::Checking;
        let (tx, rx) = std::sync::mpsc::channel();
        self.upd_rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let msg = match updater::check_latest() {
                Ok(v) => updater::UpdMsg::Checked(v),
                Err(e) => updater::UpdMsg::CheckFailed(e),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn poll_updater(&mut self, _ctx: &egui::Context) {
        let mut msgs = Vec::new();
        if let Some(rx) = &self.upd_rx {
            while let Ok(m) = rx.try_recv() {
                msgs.push(m);
            }
        }
        for m in msgs {
            match m {
                updater::UpdMsg::Checked(Some((version, url))) => {
                    self.upd_rx = None;
                    if updater::is_newer(&version, env!("CARGO_PKG_VERSION")) {
                        self.upd = updater::UpdState::Available { version, url };
                    } else {
                        self.upd = updater::UpdState::UpToDate(version);
                    }
                }
                updater::UpdMsg::Checked(None) => {
                    self.upd_rx = None;
                    self.upd = updater::UpdState::NoRelease;
                }
                updater::UpdMsg::CheckFailed(e) => {
                    self.upd_rx = None;
                    self.upd = updater::UpdState::Failed(e);
                }
                updater::UpdMsg::Downloaded(Ok(bytes)) => {
                    self.upd_rx = None;
                    match self.install_update_bytes(bytes) {
                        Ok(()) => self.upd = updater::UpdState::Ready,
                        Err(e) => self.upd = updater::UpdState::Failed(e),
                    }
                }
                updater::UpdMsg::Downloaded(Err(e)) => {
                    self.upd_rx = None;
                    self.upd = updater::UpdState::Failed(format!("download failed: {e}"));
                }
            }
        }
    }

    fn install_update_bytes(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        if bytes.len() < 512 * 1024 || bytes.get(0..2) != Some(&b"MZ"[..]) {
            return Err("download is not a valid executable".into());
        }
        let cur = std::env::current_exe().map_err(|e| e.to_string())?;
        let old = cur.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&cur, &old).map_err(|e| format!("cannot replace running exe: {e}"))?;
        if let Err(e) = std::fs::write(&cur, &bytes) {
            let _ = std::fs::rename(&old, &cur);
            return Err(format!("write failed: {}", e));
        }
        let _ = std::process::Command::new(&cur).spawn();
        std::process::exit(0);
    }

    fn start_update_download(&mut self, version: String, url: String, ctx: egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.upd_rx = Some(rx);
        self.upd = updater::UpdState::Downloading { version };
        std::thread::spawn(move || {
            let res = updater::download(&url);
            let _ = tx.send(updater::UpdMsg::Downloaded(res));
            ctx.request_repaint();
        });
    }

    fn update_status_text(&self) -> String {
        match &self.upd {
            updater::UpdState::Idle => "not checked".into(),
            updater::UpdState::Checking => "checking…".into(),
            updater::UpdState::Available { version, .. } => format!("update v{version} available"),
            updater::UpdState::Downloading { version } => format!("downloading v{version}…"),
            updater::UpdState::Ready => "update installed - restarting".into(),
            updater::UpdState::UpToDate(_) => format!("up to date (v{})", env!("CARGO_PKG_VERSION")),
            updater::UpdState::NoRelease => "no release found".into(),
            updater::UpdState::Failed(e) => format!("check failed: {}", truncate(e, 60)),
        }
    }

    // ---- main loop ---------------------------------------------------------------------

    fn update_impl(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_engine();
        self.poll_rcon_test();
        self.poll_updater(ctx);
        // Minimized: skip drawing entirely and barely wake up (the engine keeps running in its
        // own threads) - no GPU frames behind the game.
        let (minimized, focused) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.minimized.unwrap_or(false), vp.focused.unwrap_or(true))
        });
        if minimized {
            ctx.request_repaint_after(Duration::from_millis(1500));
            return;
        }
        let panel_fill = PANEL;
        let page_fill = BG;
        let bar_fill = Color32::from_rgb(0x14, 0x16, 0x1A);
        let shared = match self.engine.shared.lock() {
            Ok(s) => s.clone(),
            Err(_) => SharedState::default(),
        };

        // Load CJK / Hangul / Thai / Indic fallback fonts only when something shown needs them.
        crate::theme::ensure_fonts(ctx, &shared.notice);
        for e in &self.history {
            crate::theme::ensure_fonts(ctx, &e.original);
            if let Some(t) = &e.translated {
                crate::theme::ensure_fonts(ctx, t);
            }
        }

        // ---- top bar ----
        egui::TopBottomPanel::top("top")
            .frame(Frame::new().fill(panel_fill).inner_margin(egui::Margin::symmetric(12, 8)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("TF2 Chat Companion").size(14.0).strong().color(TEXT));
                    if !shared.sticky.is_empty() {
                        ui.add_space(10.0);
                        ui.label(RichText::new(format!("STICKY {}", shared.sticky)).size(12.0).strong().color(WARN))
                            .on_hover_text("Sticky mode: every message you type is sent this way. Type the matching - command in chat to stop.");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.is_dirty() {
                            if accent_button(ui, "Apply").clicked() {
                                self.apply_settings();
                            }
                        }
                        ui.add_space(8.0);
                        let prov = provider_label(&self.saved.provider_primary).to_string();
                        ui.label(faint(format!("Provider: {prov}")));
                        ui.add_space(6.0);
                        status_dot(ui, shared.rcon_connected, "RCON", if shared.rcon_connecting { "connecting" } else if shared.rcon_connected { "connected" } else { "offline" });
                        status_dot(ui, shared.tf2_running, "TF2", if shared.tf2_running { "running" } else { "not found" });
                        status_dot(ui, shared.monitor.running && shared.monitor.exists, "Log", if shared.monitor.running { "monitoring" } else { "idle" });
                    });
                });
            });

        // ---- left nav ----
        egui::SidePanel::left("nav")
            .exact_width(148.0)
            .resizable(false)
            .frame(Frame::new().fill(panel_fill).inner_margin(egui::Margin::symmetric(8, 10)))
            .show(ctx, |ui| {
                for page in Page::ALL {
                    let selected = self.page == page;
                    let text = RichText::new(page.label()).size(13.0).color(if selected { TEXT } else { TEXT_DIM });
                    let fill = if selected { Color32::from_rgb(0x23, 0x27, 0x2E) } else { Color32::TRANSPARENT };
                    let resp = ui.add_sized(
                        [ui.available_width(), 26.0],
                        egui::Button::new(text).fill(fill).stroke(Stroke::NONE),
                    );
                    if resp.clicked() {
                        self.page = page;
                    }
                    if page == Page::Settings && matches!(self.upd, updater::UpdState::Available { .. }) {
                        // update ping dot on the right edge of the Settings row
                        let r = resp.rect;
                        let c = r.right_center() - egui::vec2(10.0, 0.0);
                        ui.painter().circle_filled(c, 3.5, ACCENT);
                    }
                }
                // bottom of sidebar
                let upd = self.upd.clone();
                let mut upd_action: Option<(String, String)> = None;
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(faint(format!("v{}", env!("CARGO_PKG_VERSION"))));
                    ui.add_space(2.0);
                    match &upd {
                        updater::UpdState::Available { version, url } => {
                            if accent_button(ui, "Update & restart").clicked() {
                                upd_action = Some((version.clone(), url.clone()));
                            }
                            ui.label(faint(format!("v{version} available")));
                        }
                        updater::UpdState::Downloading { version } => {
                            ui.label(faint(format!("Downloading v{version}…")));
                        }
                        _ => {}
                    }
                });
                if let Some((version, url)) = upd_action {
                    let ctx2 = ctx.clone();
                    self.start_update_download(version, url, ctx2);
                }
            });

        // ---- bottom status bar ----
        egui::TopBottomPanel::bottom("statusbar")
            .frame(Frame::new().fill(bar_fill).inner_margin(egui::Margin::symmetric(12, 4)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mon = &shared.monitor;
                    let log = if mon.running {
                        format!("Console log: {} lines read", mon.lines_read)
                    } else {
                        "Console log: not monitored".to_string()
                    };
                    ui.label(faint(log));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let c = &shared.counters;
                        ui.label(faint(format!("Queue {} · Translated {} · Sent {}", shared.queue.len(), c.translated, c.sent_messages)));
                    });
                });
            });

        // ---- page ----
        egui::CentralPanel::default()
            .frame(Frame::new().fill(page_fill).inner_margin(egui::Margin::symmetric(14, 10)))
            .show(ctx, |ui| match self.page {
                Page::Translator => self.page_translator(ui, &shared),
                Page::Commands => self.page_commands(ui),
                Page::Server => self.page_server(ui, &shared),
                Page::Encryption => self.page_encryption(ui),
                Page::Settings => self.page_settings(ui, &shared),
            });

        // window size persistence + steady repaint for status updates
        let now = Instant::now();
        if let Some(sz) = ctx.input(|i| i.viewport().inner_rect).map(|r| r.size()) {
            if (sz - self.last_size).length() > 1.0 {
                self.last_size = sz;
            }
        }
        if now.duration_since(self.last_size_save) > Duration::from_secs(2) {
            self.last_size_save = now;
            if (self.last_size.x - self.saved.window_w.unwrap_or(0.0)).abs() > 0.5
                || (self.last_size.y - self.saved.window_h.unwrap_or(0.0)).abs() > 0.5
            {
                if let Ok(mut cfg) = std::panic::catch_unwind(|| AppConfig::load()) {
                    cfg.window_w = Some(self.last_size.x);
                    cfg.window_h = Some(self.last_size.y);
                    let _ = cfg.save();
                }
            }
        }
        // Repaint pacing: fast while the window is in the foreground; slow when it is unfocused
        // in the background so it does not steal GPU time / frame pacing from TF2. The Server
        // tab polls live speed/roster values, so it gets a slightly faster pace while focused.
        let fast = self.page == Page::Server && focused;
        ctx.request_repaint_after(Duration::from_millis(if fast { 100 } else if focused { 150 } else { 750 }));
    }

    // =========================================================================================
    // Translator
    // =========================================================================================

    fn page_translator(&mut self, ui: &mut egui::Ui, shared: &SharedState) {
        // queue strip
        if !shared.queue.is_empty() {
            ui.horizontal(|ui| {
                let q = &shared.queue[0];
                ui.label(RichText::new(format!("Queue: {} group(s) · {} {}/{} · {}", shared.queue.len(), truncate(&q.player, 16), q.submitted, q.total, q.status)).size(12.0).color(WARN));
                if shared.paused {
                    if ghost_button(ui, "Resume").clicked() {
                        let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::ResumeQueue));
                    }
                } else if ghost_button(ui, "Pause").clicked() {
                    let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::PauseQueue));
                }
                if ghost_button(ui, "Clear").clicked() {
                    let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::ClearQueue));
                }
            });
            ui.add_space(2.0);
        }

        // filters
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.search).desired_width(220.0).hint_text("Search…"));
            combo(
                ui,
                "filter_channel",
                &mut self.filter_channel,
                &[("All", "All channels"), ("public", "Public"), ("team", "Team"), ("party", "Party")],
                110.0,
            );
            if ghost_button(ui, "Clear feed").clicked() {
                self.history.clear();
                self.hist_index.clear();
                self.selected = None;
                let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::ClearHistory));
            }
        });
        ui.add_space(4.0);

        // entry list (newest first)
        let search = self.search.trim().to_lowercase();
        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .max_height((ui.available_height() - 64.0).max(120.0))
            .show(ui, |ui| {
                let mut clicked: Option<u64> = None;
                let mut retry: Option<u64> = None;
                for e in self.history.iter().rev() {
                    if self.filter_channel != "All" && e.channel != self.filter_channel {
                        continue;
                    }
                    if !search.is_empty() {
                        let hay = format!(
                            "{} {} {}",
                            e.player,
                            e.original,
                            e.translated.clone().unwrap_or_default()
                        )
                        .to_lowercase();
                        if !hay.contains(&search) {
                            continue;
                        }
                    }
                    let selected = self.selected == Some(e.id);
                    let fill = if selected { Color32::from_rgb(0x1D, 0x21, 0x28) } else { Color32::TRANSPARENT };
                    Frame::new()
                        .fill(fill)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .corner_radius(4)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                // lang tag / direction
                                let tag = if e.direction == "out" {
                                    "OUT".to_string()
                                } else {
                                    e.src_lang.clone().unwrap_or_else(|| "?".into()).to_uppercase()
                                };
                                ui.label(RichText::new(tag).size(11.0).strong().color(lang_color(&e.channel)));
                                ui.label(RichText::new(truncate(&e.player, 20)).size(12.5).strong().color(TEXT));
                                ui.label(faint(format!("· {} · {}", e.channel, short_time(&e.ts))));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(status_label(&e.status)).size(11.0).color(status_color(&e.status)));
                                    if ui.small_button(if selected { "Hide" } else { "Details" }).clicked() {
                                        clicked = Some(e.id);
                                    }
                                });
                            });
                            // original
                            let orig = truncate_body(&e.original, if selected { 600 } else { 160 });
                            ui.add(egui::Label::new(RichText::new(orig).size(13.0).color(TEXT)).wrap());
                            // translation
                            if let Some(t) = &e.translated {
                                if t != &e.original {
                                    let tt = truncate_body(t, if selected { 600 } else { 160 });
                                    ui.add(egui::Label::new(RichText::new(format!("→ {tt}")).size(13.0).color(Color32::from_rgb(0xC8, 0xD8, 0xE6))).wrap());
                                }
                            }
                            if selected {
                                if !e.segments.is_empty() {
                                    for (i, s) in e.segments.iter().enumerate() {
                                        ui.label(theme::mono(format!("{}/{}: {}", i + 1, e.segments.len(), s)));
                                    }
                                }
                                if let Some(d) = &e.detail {
                                    ui.label(faint(truncate(d, 300)));
                                }
                                if e.is_failed() {
                                    if ghost_button(ui, "Retry").clicked() {
                                        retry = Some(e.id);
                                    }
                                }
                            }
                        });
                }
                if let Some(id) = clicked {
                    self.selected = if self.selected == Some(id) { None } else { Some(id) };
                }
                if let Some(id) = retry {
                    let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::RetryEntry(id)));
                }
                if self.history.is_empty() {
                    ui.add_space(20.0);
                    ui.add(egui::Label::new(faint("No messages yet. Incoming foreign-language chat and your own /commands will appear here (type /help for the list: /ru … /morse … /encrypt …).")).wrap());
                }
            });

        ui.add_space(4.0);
        // compose bar
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 66.0).max(160.0);
            let hint = if shared.sticky.is_empty() {
                "Message or /command…  e.g. /ru Hello, how are you?".to_string()
            } else {
                format!("{} is ON — type your message (stays on for every message)", shared.sticky)
            };
            let resp = ui.add(
                TextEdit::singleline(&mut self.compose)
                    .desired_width(w)
                    .hint_text(hint),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let send = accent_button(ui, "Send").clicked();
            if (send || enter) && !self.compose.trim().is_empty() {
                let t = self.compose.trim().to_string();
                self.compose.clear();
                let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::UserInput(t)));
                resp.request_focus();
            }
        });
        // last notice / flash
        let line = if let Some((msg, err, t)) = &self.flash {
            if t.elapsed() < Duration::from_secs(6) {
                Some((msg.clone(), *err))
            } else {
                None
            }
        } else if !shared.notice.is_empty() {
            Some((shared.notice.clone(), shared.notice_error))
        } else {
            None
        };
        if let Some((msg, err)) = line {
            let text = msg.lines().take(2).collect::<Vec<_>>().join(" ");
            ui.add(egui::Label::new(RichText::new(truncate(&text, 150)).size(12.0).color(if err { ERR } else { TEXT_DIM })).wrap());
        }
    }

    // =========================================================================================
    // Commands
    // =========================================================================================

    fn page_commands(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            // Never let a row widen the page past the window - everything wraps or stacks instead.
            let width = ui.available_width();
            ui.set_max_width(width);

            section_heading(ui, "LANGUAGE COMMANDS");
            ref_row(ui, "/<code> <message>", "Translate <message> INTO that language and send it to public chat. The code is the target language, not the source - use /en to translate something into English.");
            ui.add_space(2.0);
            ui.add(egui::Label::new(faint("Every language code you can use (with / for one message, or + to make it sticky):")).wrap());
            ui.add_space(2.0);
            // code → language table, as many columns as fit the window
            let col_w = 158.0_f32;
            let avail = ui.available_width();
            let cols = ((avail / col_w).floor() as usize).clamp(1, 6);
            egui::Grid::new("cmd_lang_codes")
                .num_columns(cols * 2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    for (i, l) in lang::LANGUAGES.iter().enumerate() {
                        ui.label(theme::mono(l.code));
                        ui.label(faint(l.name));
                        if (i + 1) % cols == 0 {
                            ui.end_row();
                        }
                    }
                });
            ui.add_space(3.0);
            ui.add(egui::Label::new(faint("e.g. /ru Hello, how are you? → sends Russian · /ja Good morning → sends Japanese · /en Привет, как дела? → sends Hello, how are you?")).wrap());
            ui.add(egui::Label::new(faint("Whatever language you type after the command, the output is the target language shown by the code.")).wrap());
            ui.add_space(8.0);

            section_heading(ui, "OTHER COMMANDS");
            for (cmd, desc) in [
                ("/detect <message>", "Show the detected language (nothing is sent)"),
                ("/morse <message>", "Convert to International Morse code and send it publicly"),
                ("/advance <message>", "Rewrite the message in absurdly advanced, pseudo-intellectual wording (offline rewriter, no AI) and send it publicly - e.g. /advance gg → a consummate manifestation of sportsmanlike conduct"),
                ("/oldeng <message>", "Rewrite the message in medieval English (thou, art, doth, prithee, gramercy) and send it publicly - e.g. /oldeng hello friend → good morrow, good fellow"),
                ("/trashtalk", "Auto trash talk: after each kill you get (read from the TF2 killfeed), a trash-talk line is sent to public chat. Quick bursts are grouped: 4+ kills in a row → one group line naming the victims (e.g. \"4 in a row: A, B, C, D. sit down, all of you.\"), 3+ kills with a crit or one-shot in the mix → a crit group line; otherwise one line per kill. Lines are flushed 3 s after your last kill and queued, so a chat rate limit only delays them (never drops). /trashtalk toggles it, /trashtalk on | off sets it explicitly; add -team or -party to pick the channel (e.g. /trashtalk-team, /trashtalk-party off)"),
                ("/deathsay", "Auto death excuses: when the TF2 killfeed shows YOU died, a creative excuse is posted to public chat — {name} is the killer, {weapon} is what got you (e.g. \"{name}, y-y-you're hacking!\", \"CAN YOU PLEASE KICK {name} HES CHEATING\", \"lag. definitely lag.\"). /deathsay toggles it, /deathsay on | off sets it explicitly; add -team or -party for the channel. 182 built-in lines; custom lines in Settings → Death say → My lines"),
                ("/decode <morse>", "Decode Morse code and show the text (nothing is sent)"),
                ("/encrypt <message>", "Encrypt with your shared key and send an ENC1 token. If the token is too long for one TF2 chat line it is split into two or more ENC1 tokens (one chat message each) — every token decrypts on its own"),
                ("/encrypt-<code> <msg>", "Translate <msg> into that language FIRST, then encrypt the translation and send the ENC1 token. e.g. /encrypt-ru hello → token of «привет». Channel suffix works too: /encrypt-fr-team …"),
                ("/decrypt <ENC1…>", "Decrypt an ENC1 token and post the text to party chat as [DEC] text (…-team / …-public override)"),
                ("/languages", "List available language codes"),
                ("/help", "Show this command reference"),
            ] {
                ref_row(ui, cmd, desc);
            }
            ui.add_space(8.0);

            section_heading(ui, "CHANNEL SUFFIXES");
            ui.add(egui::Label::new(faint("Add -team, -party or -public to any sending command to choose where the result goes (default: public chat):")).wrap());
            ui.add_space(2.0);
            for (cmd, desc) in [
                ("/ru-team Hello", "Russian translation to team chat"),
                ("/fr-party bonjour", "French translation to party chat"),
                ("/morse-party sos", "Morse code to party chat"),
                ("/advance-party gg", "Advanced wording to party chat"),
                ("/oldeng-party hello", "Medieval English to party chat"),
                ("/encrypt-team meet at spawn", "Encrypted token to team chat"),
                ("/encrypt-ru-team hello", "Translate to Russian, encrypt the translation, token to team chat (translate + encrypt + channel)"),
                ("/encrypt-de-party hallo", "Same for German → party chat"),
            ] {
                ref_row(ui, cmd, desc);
            }
            ui.add(egui::Label::new(faint("One channel suffix per command: -team, -party or -public (public/pub/global). /encrypt-<code> combines translate + encrypt, then the channel suffix goes at the very end: /encrypt-<code>-team …")).wrap());
            ui.add_space(8.0);

            section_heading(ui, "STICKY MODE ( + … / - … )");
            ui.add(egui::Label::new(faint(
                "Type a + command once, then every message you type (in TF2 chat or in the feed box) is sent that way until you type the matching - command. Slash commands still work while sticky mode is on.",
            )).wrap());
            ui.add_space(2.0);
            for (cmd, desc) in [
                ("+ru  /  -ru", "ON: every message you type is translated into Russian and sent to public chat"),
                ("+ru-team  /  -ru-team", "Same, sent to team chat"),
                ("+ru-party  /  -ru-party", "Same, sent to party chat"),
                ("+<code> …", "Any language code: +en, +ja, +de, +es-party, …"),
                ("+morse  /  -morse", "Every message you type is sent as Morse code to public chat"),
                ("+morse-team  /  +morse-party", "Morse to team / party chat"),
                ("+advance  /  -advance", "Every message you type is rewritten into absurdly advanced, pseudo-intellectual wording (public chat)"),
                ("+advance-team  /  +advance-party", "Advanced wording to team / party chat"),
                ("+oldeng  /  -oldeng", "Every message you type is rewritten into medieval English (public chat)"),
                ("+oldeng-team  /  +oldeng-party", "Medieval English to team / party chat"),
                ("+encrypt  /  -encrypt", "Every message you type is sent encrypted as an ENC1 token (public chat); long messages are split into several ENC1 tokens"),
                ("+encrypt-team  /  +encrypt-party", "Encrypted token to team / party chat"),
                ("-<anything above>", "Stops the active sticky mode (e.g. -ru, -ru-team, -morse, -encrypt)"),
            ] {
                ref_row(ui, cmd, desc);
            }
            ui.add(egui::Label::new(faint(
                "Only ONE sticky mode at a time: turning on +ru replaces an active +encrypt (last one wins, they do not stack). Type the matching - command to stop. Every toggle posts a confirmation line in party chat so you can see it in game: +ru → [Auto Translating To Russian], -ru → [Auto Translating Off], +morse → [Auto Morse On], +oldeng → [Auto Medieval English On], /trashtalk on → [Auto Trash Talk On], and so on (add -team or -public to a command to send its confirmation to that channel instead).",
            )).wrap());
            ui.add(egui::Label::new(faint(
                "Sticky modes are exclusive: turning one on replaces the active one (last one wins). Type the matching - command to stop.",
            )).wrap());
            ui.add_space(2.0);
            ui.add(egui::Label::new(faint("Typing +ru in TF2 chat leaves the literal “+ru” line in that chat; toggles reset when the app closes. Ordinary chat like “+rep” or “+1” is not treated as a toggle.")).wrap());
            ui.add_space(8.0);

            section_heading(ui, "WHERE TO TYPE THEM");
            ui.add(egui::Label::new(faint(
                "• In TF2 chat (public, team or party): the app reads your own chat line and runs the command. The literal /command text is visible in that chat channel before the result is posted.\n\
                 • In the box under the Translator feed: the command is not echoed into chat at all.\n\
                 • Plain text without a slash is sent as-is to the outgoing channel (public chat by default).\n\
                 Only the commands listed above exist - /exec, /rcon_password or any other /… text is ignored and never executed.",
            )).wrap());
        });
    }

    // =========================================================================================
    // Server
    // =========================================================================================

    fn page_server(&mut self, ui: &mut egui::Ui, shared: &SharedState) {
        let live = &shared.live;
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let width = ui.available_width();
            ui.set_max_width(width);

            // ---- server header -------------------------------------------------------------
            section_heading(ui, "SERVER");
            let s = &live.server;
            if s.hostname.is_empty() && live.players.is_empty() {
                ui.add(egui::Label::new(faint(
                    "Waiting for a server… join a map in TF2 - the roster (tf_lobby_debug + status), killfeed and your own speed appear here automatically.",
                )).wrap());
            } else {
                let host = if s.hostname.is_empty() { "(server name unknown)" } else { s.hostname.as_str() };
                ui.add(egui::Label::new(RichText::new(host).size(14.0).strong().color(TEXT)).wrap());
                ui.horizontal_wrapped(|ui| {
                    if !s.map.is_empty() {
                        ui.label(faint("Map "));
                        ui.label(RichText::new(&s.map).color(MONO));
                        ui.add_space(8.0);
                    }
                    if !s.players.is_empty() {
                        ui.label(faint(&s.players));
                        ui.add_space(8.0);
                    }
                    if !s.tags.is_empty() {
                        ui.label(faint(format!("tags: {}", s.tags)));
                    }
                });
                let mut extra = String::new();
                if live.lobby_known || !live.lobby_id.is_empty() {
                    extra.push_str(&format!("Lobby {} · {} players", short_lobby(&live.lobby_id), live.players.len()));
                    if live.lobby_pending > 0 {
                        extra.push_str(&format!(" · {} pending", live.lobby_pending));
                    }
                }
                if !extra.is_empty() {
                    ui.label(faint(extra));
                }
            }
            ui.add_space(6.0);

            // ---- YOU -----------------------------------------------------------------------
            section_heading(ui, "YOU");
            let me = &live.me;
            let sp = &live.speed;
            egui::Grid::new("server_me")
                .num_columns(4)
                .spacing([14.0, 4.0])
                .show(ui, |ui| {
                    ui.label(faint("Speed"));
                    if sp.ready {
                        ui.label(RichText::new(format!("{:.0} u/s", sp.speed2d)).size(18.0).strong().color(ACCENT));
                    } else {
                        ui.label(faint("waiting for getpos…"));
                    }
                    ui.label(faint("Vertical"));
                    if sp.ready {
                        ui.label(
                            RichText::new(format!("{:+.0} u/s (3D {:.0})", sp.vz, sp.speed3d))
                                .color(if sp.vz.abs() > 30.0 { WARN } else { TEXT_DIM }),
                        );
                    } else {
                        ui.label(faint("—"));
                    }
                    ui.end_row();

                    ui.label(faint("Class"));
                    let cls_txt = match &me.class_guess {
                        Some(c) => format!(
                            "{}  (inferred from {})",
                            capitalize(c),
                            crate::match_info::weapon_label(&me.class_weapon)
                        ),
                        None => "unknown yet - get a kill with a class weapon".to_string(),
                    };
                    ui.label(RichText::new(cls_txt).color(if me.class_guess.is_some() { TEXT } else { TEXT_DIM }));
                    ui.label(faint("K / D / streak"));
                    ui.label(
                        RichText::new(format!(
                            "{} / {} / {} (best {})",
                            me.kills, me.deaths, me.streak, me.best_streak
                        ))
                        .color(TEXT),
                    );
                    ui.end_row();

                    ui.label(faint("Position"));
                    if let Some(p) = sp.pos {
                        ui.label(theme::mono(format!("{:.0}  {:.0}  {:.0}", p[0], p[1], p[2])));
                    } else {
                        ui.label(faint("—"));
                    }
                    ui.label(faint("Yaw / pitch"));
                    if let Some(a) = sp.angles {
                        ui.label(theme::mono(format!("{:.0}° / {:.0}°", a[1], a[0])));
                    } else {
                        ui.label(faint("—"));
                    }
                    ui.end_row();
                });
            ui.add_space(3.0);
            if !me.weapons.is_empty() {
                ui.add(egui::Label::new(faint(format!("Weapons used this session: {}", me.weapons.join(", ")))).wrap());
            }
            if !me.dominating.is_empty() {
                ui.add(egui::Label::new(RichText::new(format!("Dominating: {}", me.dominating.join(", "))).color(ACCENT)).wrap());
            }
            if !me.dominated_by.is_empty() {
                ui.add(egui::Label::new(RichText::new(format!("Dominated by: {}", me.dominated_by.join(", "))).color(ERR)).wrap());
            }
            if me.dominating.is_empty() && me.dominated_by.is_empty() && !live.players.is_empty() {
                ui.add(egui::Label::new(faint(
                    "No dominations for you yet - tracked from the killfeed with TF2's own rule: 4 unanswered kills on the same victim; killing your dominator is revenge and clears it.",
                )).wrap());
            }
            ui.add_space(6.0);

            // ---- players --------------------------------------------------------------------
            section_heading(ui, &format!("PLAYERS ({})", live.players.len()));
            if live.players.is_empty() {
                ui.label(faint("No players yet (waiting for the next status poll)."));
            } else {
                let mut teams: Vec<String> = Vec::new();
                for p in &live.players {
                    let t = if p.team.is_empty() { "Unassigned".to_string() } else { p.team.clone() };
                    if !teams.contains(&t) {
                        teams.push(t);
                    }
                }
                teams.sort();
                for team in teams {
                    let members: Vec<&crate::match_info::PlayerView> = live
                        .players
                        .iter()
                        .filter(|p| {
                            let t = if p.team.is_empty() { "Unassigned".to_string() } else { p.team.clone() };
                            t == team
                        })
                        .collect();
                    let team_col = if team == "Invaders" {
                        BLUE
                    } else if team == "Defenders" {
                        TEAM_RED
                    } else {
                        TEXT_DIM
                    };
                    ui.add_space(2.0);
                    ui.label(RichText::new(format!("{}  ({})", team, members.len())).size(12.0).strong().color(team_col));
                    egui::Grid::new(format!("players_{team}"))
                        .num_columns(6)
                        .spacing([10.0, 2.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for h in ["Name", "Class", "K", "D", "Ping", "Time"] {
                                ui.label(faint(h));
                            }
                            ui.end_row();
                            for p in members {
                                let name_col = if p.is_me { ACCENT } else { TEXT };
                                let mut name = p.name.clone();
                                if p.is_me {
                                    name.push_str("  (you)");
                                }
                                let name_resp = ui.label(RichText::new(name).color(name_col));
                                if !p.dominates.is_empty() || !p.dominated_by.is_empty() {
                                    let mut tip = String::new();
                                    if !p.dominates.is_empty() {
                                        tip.push_str(&format!("Dominating: {}", p.dominates.join(", ")));
                                    }
                                    if !p.dominated_by.is_empty() {
                                        if !tip.is_empty() {
                                            tip.push('\n');
                                        }
                                        tip.push_str(&format!("Dominated by: {}", p.dominated_by.join(", ")));
                                    }
                                    name_resp.on_hover_text(tip);
                                }
                                ui.label(faint(if p.class_guess.is_empty() {
                                    "—".to_string()
                                } else {
                                    capitalize(&p.class_guess)
                                }));
                                ui.label(RichText::new(p.kills.to_string()).color(TEXT));
                                ui.label(RichText::new(p.deaths.to_string()).color(TEXT));
                                ui.label(theme::mono(if p.ping.is_empty() { "—".into() } else { p.ping.clone() }));
                                ui.label(theme::mono(if p.connected.is_empty() { "—".into() } else { p.connected.clone() }));
                                ui.end_row();
                            }
                        });
                }
                ui.add(egui::Label::new(faint(
                    "Class is inferred from the last weapon a player got a kill with; K/D and dominations are tracked from the console killfeed (TF2 logs every kill). Teams come from the matchmaking lobby.",
                )).wrap());
            }
            ui.add_space(6.0);

            // ---- killfeed -------------------------------------------------------------------
            section_heading(ui, "KILLFEED");
            if live.kills.is_empty() {
                ui.label(faint("No kills seen yet."));
            } else {
                for k in live.kills.iter().rev().take(14) {
                    let ago = k.at.elapsed().as_secs();
                    let col = if k.own_kill {
                        OK
                    } else if k.own_death {
                        ERR
                    } else {
                        TEXT_DIM
                    };
                    let line = format!(
                        "{:>3}s  {}  →  {}   [{}]{}",
                        ago,
                        k.killer,
                        k.victim,
                        k.weapon,
                        if k.crit { "  CRIT" } else { "" }
                    );
                    ui.add(egui::Label::new(RichText::new(line).size(12.0).color(col)).wrap());
                }
            }
            ui.add_space(6.0);

            // ---- events ---------------------------------------------------------------------
            section_heading(ui, "EVENTS + DOMINATIONS");
            if live.events.is_empty() {
                ui.label(faint("No events yet (objective captures, auto-balance and dominations appear here)."));
            } else {
                for e in live.events.iter().rev().take(14) {
                    let col = if e.starts_with("DOMINATION") || e.starts_with("REVENGE") {
                        ACCENT
                    } else if e.contains("dominating you") || e.contains("got revenge on you") {
                        WARN
                    } else {
                        TEXT_DIM
                    };
                    ui.add(egui::Label::new(RichText::new(e).size(12.0).color(col)).wrap());
                }
            }
        });
    }

    // =========================================================================================
    // Encryption
    // =========================================================================================

    fn page_encryption(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let key_now = self.secrets.encryption_key.trim().to_string();
            label_row(ui, "Shared key", |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.secrets.encryption_key)
                        .password(!self.show_pw)
                        .desired_width(260.0)
                        .hint_text("type a shared key or generate one"),
                );
                ui.checkbox(&mut self.show_pw, "show");
                if ghost_button(ui, "Generate").clicked() {
                    let k = crypto::generate_key();
                    if !k.is_empty() {
                        self.secrets.encryption_key = k;
                    }
                }
                if ghost_button(ui, "Copy").clicked() {
                    ui.ctx().copy_text(self.secrets.encryption_key.trim().to_string());
                    self.flash = Some(("Key copied".into(), false, Instant::now()));
                }
            });
            if key_now.is_empty() {
                ui.label(RichText::new("No key set - /encrypt is disabled.").color(WARN).size(12.0));
            } else {
                ui.label(faint(format!("Fingerprint: {}", crypto::key_fingerprint(&key_now))));
            }
            ui.add_space(6.0);
            ui.checkbox(&mut self.draft.encrypt_relay, "Relay decrypted incoming messages to the relay channel");
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new("HOW IT WORKS").size(11.0).strong().color(TEXT_DIM));
            ui.label(theme::mono("/encrypt meet at spawn"));
            ui.add(egui::Label::new(faint("encrypts with the shared key and sends an ENC1 token (·-team / -party suffixes work)")).wrap());
            ui.label(theme::mono("/decrypt ENC1.…"));
            ui.add(egui::Label::new(faint("decrypts a token you paste and posts [DEC] text to party chat so you see it in-game (…-team / …-public override)")).wrap());
            ui.add_space(4.0);
            ui.add(egui::Label::new(faint("Both people set the same shared key (compare the fingerprint). Encrypted with ChaCha20-Poly1305, key = SHA-256 of the shared key. A token fits one TF2 chat message (about 60 characters). Incoming ENC1 messages with your key are decrypted and shown as [ENC] Name: text.")).wrap());
            ui.add_space(6.0);
            ui.add(egui::Label::new(faint("Press Apply (top-right) to save. The key is stored DPAPI-encrypted.")).wrap());
        });
    }

    // =========================================================================================
    // Settings
    // =========================================================================================

    fn page_settings(&mut self, ui: &mut egui::Ui, shared: &SharedState) {
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            // ---------- RCON ----------
            section_heading(ui, "TEAM FORTRESS 2 · CLIENT RCON");
            label_row(ui, "RCON address", |ui| {
                ui.add(TextEdit::singleline(&mut self.draft.rcon_host).desired_width(120.0).hint_text("0.0.0.0"));
                ui.label(faint("port"));
                ui.add(egui::DragValue::new(&mut self.draft.rcon_port).range(1..=65535).speed(1));
                ui.label(faint("0.0.0.0 or 127.0.0.1 = this PC"));
            });
            label_row(ui, "RCON password", |ui| {
                let hint = if self.secrets.rcon_password.is_empty() && self.saved.connection().password_saved { "saved - type to replace" } else { "rcon_password from autoexec.cfg" };
                ui.add(TextEdit::singleline(&mut self.secrets.rcon_password).password(!self.show_pw).desired_width(200.0).hint_text(hint));
                ui.checkbox(&mut self.show_pw, "show");
                if ghost_button(ui, "Test").clicked() {
                    self.start_rcon_test();
                }
                if ghost_button(ui, "Reconnect").clicked() {
                    let _ = self.engine.tx.send(EngineMsg::Ui(UiCmd::ReconnectRcon));
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(LABEL_W + 8.0);
                let (col, txt) = if shared.rcon_connected { (OK, format!("connected · {}", shared.rcon_detail)) } else if shared.rcon_connecting { (WARN, "connecting…".to_string()) } else { (ERR, shared.rcon_error.clone().unwrap_or_else(|| "offline".into())) };
                theme::dot(ui, col, 3.5);
                ui.label(faint(truncate(&txt, 90)));
            });
            ui.add_space(4.0);
            label_row(ui, "TF2 folder", |ui| {
                ui.add(TextEdit::singleline(&mut self.draft.tf2_dir).desired_width(260.0));
                if ghost_button(ui, "Auto-detect").clicked() {
                    if let Some(dir) = config::detect_tf2_dir() {
                        self.draft.tf2_dir = dir.to_string_lossy().to_string();
                        self.draft.console_log = dir.join("tf").join("console.log").to_string_lossy().to_string();
                    } else {
                        self.flash = Some(("TF2 not found - enter the folder".into(), true, Instant::now()));
                    }
                }
            });
            label_row(ui, "console.log", |ui| {
                ui.add(TextEdit::singleline(&mut self.draft.console_log).desired_width(300.0));
                if ghost_button(ui, "Default").clicked() && !self.draft.tf2_dir.trim().is_empty() {
                    self.draft.console_log = std::path::PathBuf::from(self.draft.tf2_dir.trim()).join("tf").join("console.log").to_string_lossy().to_string();
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(LABEL_W + 8.0);
                let mon = &shared.monitor;
                theme::dot(ui, if mon.exists { OK } else { ERR }, 3.5);
                ui.label(faint(if mon.exists { format!("{} lines read · {:.0} KiB", mon.lines_read, mon.file_size as f64 / 1024.0) } else { "file not found".to_string() }));
            });
            ui.checkbox(&mut self.draft.ensure_console_logging, "Keep console logging + party-chat log enabled for this session (sends con_logfile + tf_mm_partyclient_debug over RCON)");

            ui.add_space(8.0);
            ui.separator();
            // ---------- Translation ----------
            section_heading(ui, "TRANSLATION");
            label_row(ui, "Provider", |ui| {
                let cur = provider_label(&self.draft.provider_primary).to_string();
                egui::ComboBox::from_id_salt("provider")
                    .width(220.0)
                    .selected_text(cur)
                    .show_ui(ui, |ui| {
                        for (id, label) in [("google", "Google Translate (free)"), ("deepl", "DeepL"), ("libretranslate", "LibreTranslate")] {
                            ui.selectable_value(&mut self.draft.provider_primary, id.to_string(), label);
                        }
                    });
            });
            match self.draft.provider_primary.as_str() {
                "deepl" => {
                    label_row(ui, "API key", |ui| {
                        let hint = if self.secrets.deepl_key.is_empty() && self.saved.deepl_key_dpapi.is_some() { "saved - type to replace" } else { "paste your DeepL API key" };
                        ui.add(TextEdit::singleline(&mut self.secrets.deepl_key).password(true).desired_width(260.0).hint_text(hint));
                    });
                    ui.add(egui::Label::new(faint("Free keys end with :fx (api-free host); Pro keys use api.deepl.com")).wrap());
                }
                "libretranslate" => {
                    label_row(ui, "API key", |ui| {
                        ui.add(TextEdit::singleline(&mut self.secrets.libretranslate_key).password(true).desired_width(260.0).hint_text("optional API key (local server usually needs none)"));
                    });
                }
                _ => {}
            }
            label_row(ui, "Translate into", |ui| {
                let cur = format!("{} ({})", lang::language_name(&self.draft.target_lang), self.draft.target_lang);
                egui::ComboBox::from_id_salt("target_lang")
                    .width(220.0)
                    .selected_text(cur)
                    .show_ui(ui, |ui| {
                        for l in lang::LANGUAGES {
                            ui.selectable_value(&mut self.draft.target_lang, l.code.to_string(), format!("{} ({})", l.name, l.code));
                        }
                    });
            });
            ui.add(egui::Label::new(faint("Your language. Messages in every other language (English included) are translated into this one; lines already in it are skipped.")).wrap());
            label_row(ui, "Incoming chat", |ui| {
                ui.checkbox(&mut self.draft.translate_public, "Public");
                ui.checkbox(&mut self.draft.translate_team, "Team");
                ui.checkbox(&mut self.draft.translate_party, "Party");
                ui.checkbox(&mut self.draft.auto_translate, "Translate automatically");
            });
            label_row(ui, "Relay to", |ui| {
                let mut relay_mode = if !self.draft.relay_enabled { "off".to_string() } else { self.draft.relay_channel.clone() };
                egui::ComboBox::from_id_salt("relay_channel")
                    .width(130.0)
                    .selected_text(match relay_mode.as_str() { "off" => "Off", "party" => "Party chat", "team" => "Team chat", "public" => "Public chat", other => other })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut relay_mode, "off".to_string(), "Off");
                        ui.selectable_value(&mut relay_mode, "party".to_string(), "Party chat");
                        ui.selectable_value(&mut relay_mode, "team".to_string(), "Team chat");
                        ui.selectable_value(&mut relay_mode, "public".to_string(), "Public chat");
                    });
                if relay_mode != self.draft.relay_channel || (relay_mode == "off") == self.draft.relay_enabled {
                    if relay_mode == "off" {
                        self.draft.relay_enabled = false;
                    } else {
                        self.draft.relay_enabled = true;
                        self.draft.relay_channel = relay_mode;
                    }
                }
                ui.label(faint("translations of foreign chat go here"));
            });
            label_row(ui, "Morse", |ui| {
                ui.checkbox(&mut self.draft.morse_auto, "Decode incoming Morse");
                ui.checkbox(&mut self.draft.morse_relay, "Relay decoded Morse");
            });
            label_row(ui, "Trash talk", |ui| {
                ui.checkbox(&mut self.draft.trash_talk, "Auto trash talk after my kills");
                egui::ComboBox::from_id_salt("trash_channel")
                    .width(110.0)
                    .selected_text(self.draft.trash_talk_channel.clone())
                    .show_ui(ui, |ui| {
                        for c in ["public", "team", "party"] {
                            ui.selectable_value(&mut self.draft.trash_talk_channel, c.to_string(), c);
                        }
                    });
            });
            label_row(ui, "My lines", |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.draft.trash_talk_custom)
                        .desired_rows(2)
                        .desired_width(380.0)
                        .hint_text("optional: your own lines, one per line ({name} = victim) e.g. get clapped {name}"),
                );
            });
            ui.add(
                egui::Label::new(faint(
                    "When the killfeed shows you got a kill, posts a trash-talk line (588 single-kill lines + 20 group lines). Even kills pick the pool by what happened: headshot lines for real crit-headshots, crit lines for other crits, weapon-specific pools (market gardener, sentry, sticky/pipe, rocket, arrows, backstab knives, pan, sword, scattergun, FaN, flare, ubersaw, ...), then class pools. 4+ quick kills → one group line naming everyone; 3+ with a crit or one-shot → crit group line; otherwise one line per kill. Group thresholds post immediately; single lines flush 0.9 s after your last kill, queued so chat rate limits only delay them. Names are ASCII-folded ('...' instead of ellipsis, other unicode dropped) so non-ASCII chat filters never block the line. Custom lines above replace the pools ({name} = victim). Toggle in game: /trashtalk on | off (add -team / -party for the channel).",
                ))
                .wrap(),
            );
            label_row(ui, "Death say", |ui| {
                ui.checkbox(&mut self.draft.death_say, "Auto death excuses when I die");
                egui::ComboBox::from_id_salt("death_say_channel")
                    .width(110.0)
                    .selected_text(self.draft.death_say_channel.clone())
                    .show_ui(ui, |ui| {
                        for c in ["public", "team", "party"] {
                            ui.selectable_value(&mut self.draft.death_say_channel, c.to_string(), c);
                        }
                    });
            });
            label_row(ui, "My lines", |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.draft.death_say_custom)
                        .desired_rows(2)
                        .desired_width(380.0)
                        .hint_text("optional: your own excuses, one per line ({name} = killer, {weapon})"),
                );
            });
            ui.add(
                egui::Label::new(faint(
                    "When the killfeed shows you died, posts a creative excuse (182 built-in lines) naming the killer as {name}, with the killing weapon as {weapon}. Toggle in game: /deathsay on | off (add -team / -party for the channel).",
                ))
                .wrap(),
            );

            ui.add_space(8.0);
            ui.separator();
            // ---------- Commands ----------
            section_heading(ui, "COMMANDS");
            ui.checkbox(&mut self.draft.allow_chat_commands, "Run /commands typed in TF2 chat (public, team or party)");
            ui.add(egui::Label::new(faint("Or type /commands (e.g. /ru Hello) in the box under the Translator feed - nothing is echoed into chat that way.")).wrap());
            label_row(ui, "Min gap", |ui| {
                ui.add(egui::DragValue::new(&mut self.draft.min_interval_ms).range(300..=10_000).speed(50));
                ui.label(faint("ms between outgoing messages"));
            });
            ui.add(egui::Label::new(faint("Milliseconds between outgoing messages in public/team chat - TF2 drops messages sent less than ~1 s apart. Party chat has no rate limit: party sends (command confirmations, trash talk, party relays) go out immediately. Anything that does hit the limit waits in the queue and is retried, never dropped.")).wrap());

            ui.add_space(8.0);
            ui.separator();
            // ---------- About / updates ----------
            section_heading(ui, "ABOUT & UPDATES");
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(TEXT));
                ui.label(faint(format!("· {}", self.update_status_text())));
                if matches!(self.upd, updater::UpdState::Available { .. }) {
                    if let updater::UpdState::Available { version, url } = self.upd.clone() {
                        if accent_button(ui, "Update & restart").clicked() {
                            let ctx2 = ui.ctx().clone();
                            self.start_update_download(version, url, ctx2);
                        }
                    }
                }
                if ghost_button(ui, "Check for updates").clicked() {
                    let ctx2 = ui.ctx().clone();
                    self.start_update_check(&ctx2);
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.draft.debug_log, "Write debug log (app.log)");
                if ghost_button(ui, "Open data folder").clicked() {
                    let _ = std::process::Command::new("explorer").arg(config::data_dir()).spawn();
                }
                ui.label(faint("%APPDATA%\\TF2ChatCompanion"));
            });
            ui.add_space(4.0);
            if let Some((msg, err, _)) = &self.flash {
                ui.label(RichText::new(truncate(msg, 140)).size(12.0).color(if *err { ERR } else { OK }));
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Small shared widgets
// ---------------------------------------------------------------------------------------------

const LABEL_W: f32 = 110.0;

fn section_heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(text).size(11.0).strong().color(TEXT_DIM));
    ui.add_space(2.0);
}

/// One row of the Commands reference: monospaced command, then its description wrapped to the
/// window width on the next line. Stacking never depends on the window being wide, so text can
/// never be clipped at the right edge.
fn ref_row(ui: &mut egui::Ui, cmd: &str, desc: &str) {
    ui.add(egui::Label::new(theme::mono(cmd)).wrap());
    ui.add(egui::Label::new(faint(desc)).wrap());
    ui.add_space(6.0);
}

fn label_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized([LABEL_W, 22.0], egui::Label::new(faint(label)).halign(Align::LEFT));
        add(ui);
    });
}

fn combo(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[(&str, &str)], width: f32) {
    let cur = options.iter().find(|(v, _)| v == value).map(|(_, l)| *l).unwrap_or(value.as_str());
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(cur)
        .show_ui(ui, |ui| {
            for (v, l) in options {
                ui.selectable_value(value, (*v).to_string(), *l);
            }
        });
}

fn status_dot(ui: &mut egui::Ui, ok: bool, name: &str, status: &str) {
    let col = if ok { OK } else if status == "connecting" { WARN } else { ERR };
    ui.horizontal(|ui| {
        // The top bar is laid out right-to-left and egui's `horizontal` inherits that
        // direction: the first element lands on the right. Label first, dot second, so the
        // dot sits on the LEFT of its label like a normal status indicator.
        ui.label(RichText::new(format!("{name} {status}")).size(12.0).color(TEXT_DIM));
        ui.add_space(4.0);
        theme::dot(ui, col, 3.5);
    });
}

fn lang_color(channel: &str) -> Color32 {
    theme::channel_color(channel)
}

/// "scout" -> "Scout"
fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

/// Shortens a hex lobby id for display (last 8 chars).
fn short_lobby(id: &str) -> String {
    if id.len() > 8 {
        format!("…{}", &id[id.len() - 8..])
    } else {
        id.to_string()
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn truncate_body(s: &str, max_chars: usize) -> String {
    let s = s.replace('\n', " ");
    truncate(&s, max_chars)
}

/// `2026-12-17T13:22:39+00:00` → `13:22:39`
fn short_time(ts: &str) -> String {
    ts.split('T').nth(1).map(|t| t.chars().take(8).collect()).unwrap_or_else(|| ts.to_string())
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.update_impl(ctx, frame);
    }
}
