//! Minimal egui desktop UI for the TF2 Universal Chat Translator.
//!
//! Pages: Translator, Killfeed (optional), Players (optional), Auto-Message, Commands, Encryption, Settings.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align, Color32, Frame, Layout, RichText, ScrollArea, Stroke, TextEdit, Vec2};

use crate::config::{self, provider_label, AppConfig, AutoMessage};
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
    Killfeed,
    Players,
    AutoMessage,
    Commands,
    Encryption,
    Settings,
}

impl Page {
    const ALL: [Page; 7] = [
        Page::Translator,
        Page::Killfeed,
        Page::Players,
        Page::AutoMessage,
        Page::Commands,
        Page::Encryption,
        Page::Settings,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Translator => "Translator",
            Page::Killfeed => "Killfeed",
            Page::Players => "Players",
            Page::AutoMessage => "Auto-Message",
            Page::Commands => "Commands",
            Page::Encryption => "Encryption",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Clone)]
struct AliasEditor {
    steam_id: String,
    player_name: String,
    text: String,
}

#[derive(Default, Clone, PartialEq)]
struct SecretsDraft {
    rcon_password: String,
    deepl_key: String,
    libretranslate_key: String,
    encryption_key: String,
}

pub fn run() -> eframe::Result<()> {
    // Only one companion per Windows session: a second launch exits and focuses the first.
    if !crate::instance::acquire() {
        crate::instance::focus_existing();
        return Ok(());
    }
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
    /// Players tab: show the manual ignore-list editor (hidden by default; right-click menu works).
    show_manual_ignore: bool,
    /// Open custom-alias editor for one player (Players tab right-click menu).
    alias_editor: Option<AliasEditor>,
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
            show_manual_ignore: false,
            alias_editor: None,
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
        if self.page == Page::Killfeed && !self.draft.killfeed_tab {
            self.page = Page::Translator;
        }
        if self.page == Page::Players && !self.draft.ignore_tab {
            self.page = Page::Translator;
        }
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
                    if page == Page::Killfeed && !self.draft.killfeed_tab {
                        continue;
                    }
                    if page == Page::Players && !self.draft.ignore_tab {
                        continue;
                    }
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
                Page::Killfeed => self.page_killfeed(ui, &shared),
                Page::Players => self.page_players(ui, &shared),
                Page::AutoMessage => self.page_auto_message(ui),
                Page::Commands => self.page_commands(ui),
                Page::Encryption => self.page_encryption(ui),
                Page::Settings => self.page_settings(ui, &shared),
            });
        self.alias_editor_window(ctx);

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
        // in the background so it does not steal GPU time / frame pacing from TF2.
        ctx.request_repaint_after(Duration::from_millis(if focused { 150 } else { 750 }));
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
            dim_edit(ui, TextEdit::singleline(&mut self.search).desired_width(220.0).hint_text("Search…"));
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
            let resp = dim_edit(
                ui,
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
    // Killfeed (live demo)
    // =========================================================================================

    fn page_killfeed(&mut self, ui: &mut egui::Ui, shared: &SharedState) {
        use crate::livefeed::{
            class_name, clock, crit_badges, flag_badges, pending_console_kills, FeedStatus,
        };
        let feed = &shared.live_feed;
        let console = &shared.console_kills;
        let pending = pending_console_kills(&feed.kills, console);

        for k in &feed.kills {
            crate::theme::ensure_fonts(ui.ctx(), &k.killer);
            crate::theme::ensure_fonts(ui.ctx(), &k.victim);
            if let Some(a) = &k.assister {
                crate::theme::ensure_fonts(ui.ctx(), a);
            }
        }
        for c in console.iter().take(pending) {
            crate::theme::ensure_fonts(ui.ctx(), &c.killer);
            crate::theme::ensure_fonts(ui.ctx(), &c.victim);
        }

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("LIVE KILLFEED").size(11.0).strong().color(TEXT_DIM));
            let (col, txt) = match feed.status {
                FeedStatus::Live => (OK, "LIVE"),
                FeedStatus::Finished => (TEXT_DIM, "RECORDING FINISHED"),
                FeedStatus::Waiting => (WARN, "WAITING FOR DEMO"),
                FeedStatus::Error => (ERR, "ERROR"),
            };
            theme::dot(ui, col, 4.0);
            ui.label(RichText::new(txt).size(11.5).strong().color(col));
            if !feed.demo_name.is_empty() {
                ui.label(faint(format!("· {}", truncate(&feed.demo_name, 46))));
            }
            if !feed.map.is_empty() {
                ui.label(faint(format!("· {}", feed.map)));
            }
        });
        if feed.status != FeedStatus::Waiting && feed.status != FeedStatus::Error {
            let age = feed
                .updated_at
                .map(|t| format!("{:.1}s ago", t.elapsed().as_secs_f32()))
                .unwrap_or_else(|| "—".into());
            let live_note = if pending > 0 {
                format!(" · +{} live above demo (assists/flags show after the demo flush)", pending)
            } else {
                String::new()
            };
            ui.label(faint(format!(
                "{} kills · {} assists · {} dom/revenge{} · demo flushed {} · parsed {} KB in {} ms{}",
                feed.total_kills,
                feed.assists,
                feed.dom_events,
                if feed.preround_skipped > 0 {
                    format!(" · {} pre-round skipped", feed.preround_skipped)
                } else {
                    String::new()
                },
                age,
                feed.bytes / 1024,
                feed.parse_ms,
                live_note
            )));
        }
        if !feed.error.is_empty() {
            ui.add(egui::Label::new(RichText::new(truncate(&feed.error, 160)).size(11.5).color(WARN)).wrap());
        }
        ui.add_space(4.0);

        let nothing = feed.kills.is_empty() && pending == 0;
        if nothing {
            ui.add_space(24.0);
            if feed.status == FeedStatus::Waiting {
                ui.add(egui::Label::new(faint(
                    "No demo recording found yet. Start a TF2 match with Demo Support recording on (TF2 writes highlight_*.dem into tf\\demos). Console-log kills still show up here instantly while a demo starts recording.",
                )).wrap());
            } else {
                ui.add(egui::Label::new(faint("Recording found — waiting for the first kill…")).wrap());
            }
            if !feed.dir.is_empty() {
                ui.add_space(4.0);
                ui.label(faint(format!("Watching: {}", feed.dir)));
            }
            return;
        }
        if feed.status == FeedStatus::Waiting && pending > 0 {
            ui.label(faint(format!(
                "Instant console killfeed · {} live rows · demo recording not found yet",
                pending
            )));
        }

        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let width = ui.available_width();
            ui.set_max_width(width);
            // Live rows seen in console.log ahead of the demo buffer flush (instant).
            for (i, c) in console.iter().take(pending).enumerate() {
                let fill = if i % 2 == 0 {
                    Color32::from_rgb(0x13, 0x1A, 0x15)
                } else {
                    Color32::from_rgb(0x16, 0x1E, 0x18)
                };
                Frame::new()
                    .fill(fill)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .corner_radius(3)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("[{}]", c.at))
                                    .size(11.0)
                                    .color(TEXT_FAINT)
                                    .monospace(),
                            );
                            badge(ui, "LIVE", OK);
                            ui.label(RichText::new(&c.killer).size(13.0).strong().color(TEXT));
                            if !c.killer_class.is_empty() {
                                ui.label(RichText::new(c.killer_class).size(10.5).color(TEXT_FAINT));
                            }
                            if c.crit {
                                badge(ui, "CRIT", WARN);
                            }
                            if c.headshot {
                                badge(ui, "HEADSHOT", Color32::from_rgb(0xF0, 0x8A, 0x4B));
                            }
                            ui.label(RichText::new(format!("[{}]", c.weapon)).size(11.5).color(TEXT_DIM));
                            ui.label(faint("->"));
                            ui.label(RichText::new(&c.victim).size(13.0).strong().color(TEXT));
                            if c.teamkill {
                                ui.label(faint("teamkill"));
                            }
                            if c.est_flags & crate::livefeed::FLAG_DOMINATION != 0 {
                                badge(ui, "DOMINATION", ACCENT).on_hover_text(
                                    "Live estimate: 4 unanswered kills by this player on the victim (killfeed rule, exact game flags arrive with the demo rows).",
                                );
                            }
                            if c.est_flags & crate::livefeed::FLAG_REVENGE != 0 {
                                badge(ui, "REVENGE", OK).on_hover_text(
                                    "Live estimate: killed their dominator (killfeed rule, exact game flags arrive with the demo rows).",
                                );
                            }
                        });
                    });
            }
            for (i, k) in feed.kills.iter().enumerate() {
                let fill = if i % 2 == 0 { Color32::TRANSPARENT } else { Color32::from_rgb(0x15, 0x17, 0x1C) };
                Frame::new()
                    .fill(fill)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .corner_radius(3)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("[{}]", clock(k.secs)))
                                    .size(11.0)
                                    .color(TEXT_FAINT)
                                    .monospace(),
                            );
                            let kcol = if k.killer == "World" { TEXT_DIM } else { team_color(k.killer_team) };
                            ui.label(RichText::new(&k.killer).size(13.0).strong().color(kcol));
                            let kc = class_name(k.killer_class);
                            if !kc.is_empty() {
                                ui.label(RichText::new(kc).size(10.5).color(TEXT_FAINT));
                            }
                            // In-game killfeed order: Killer + Assister [weapon] Victim.
                            if let Some(a) = &k.assister {
                                ui.label(RichText::new("+").size(13.0).strong().color(ACCENT));
                                let at = if k.assister_team == 0 { k.killer_team } else { k.assister_team };
                                ui.label(RichText::new(a).size(12.5).strong().color(team_color(at)));
                            }
                            for b in crit_badges(k.crit, k.custom) {
                                badge(ui, b, crit_color(b));
                            }
                            ui.label(RichText::new(format!("[{}]", k.weapon)).size(11.5).color(TEXT_DIM));
                            ui.label(faint("->"));
                            ui.label(RichText::new(&k.victim).size(13.0).strong().color(team_color(k.victim_team)));
                            let vc = class_name(k.victim_class);
                            if !vc.is_empty() {
                                ui.label(RichText::new(vc).size(10.5).color(TEXT_FAINT));
                            }
                            for b in flag_badges(k.flags) {
                                badge(ui, b, flag_color(b));
                            }
                            if k.silent {
                                ui.label(faint("silent"));
                            }
                        });
                    });
            }
        });
    }

    // =========================================================================================
    // Commands
    // =========================================================================================

    fn page_auto_message(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let width = ui.available_width();
            ui.set_max_width(width);

            section_heading(ui, "AUTO-MESSAGE");
            ui.add(
                egui::Label::new(faint(
                    "Saved messages that are sent automatically every N seconds. For each entry: type the message, tick On, set the interval in seconds (60 = 1 minute), pick the channel, then press Save & apply. Timers start with a full interval after saving and only send while RCON is connected. Add as many entries as you like; each one has its own on/off tick, timer and channel.",
                ))
                .wrap(),
            );
            ui.add_space(8.0);

            let active = self
                .draft
                .auto_messages
                .iter()
                .filter(|m| m.enabled && !m.text.trim().is_empty())
                .count();
            ui.horizontal(|ui| {
                if accent_button(ui, "+ Add message").clicked() {
                    let next_id = self
                        .draft
                        .auto_messages
                        .iter()
                        .map(|m| m.id)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1);
                    self.draft.auto_messages.push(AutoMessage {
                        id: next_id,
                        enabled: false,
                        text: String::new(),
                        interval_secs: 60,
                        channel: "public".to_string(),
                    });
                }
                if self.is_dirty() {
                    if accent_button(ui, "Save & apply").clicked() {
                        self.apply_settings();
                    }
                    ui.label(faint("Unsaved changes"));
                } else {
                    ui.label(faint("Saved"));
                }
                ui.add_space(8.0);
                ui.label(faint(format!(
                    "{} {} · {} active",
                    self.draft.auto_messages.len(),
                    if self.draft.auto_messages.len() == 1 { "message" } else { "messages" },
                    active
                )));
            });
            ui.add_space(8.0);

            if self.draft.auto_messages.is_empty() {
                ui.add(
                    egui::Label::new(faint(
                        "No Auto-Messages yet. Click + Add message, type what to send, tick On, set the seconds and channel, then Save & apply.",
                    ))
                    .wrap(),
                );
            }

            let stripe = Color32::from_rgb(0x18, 0x1C, 0x22);
            let stripe_alt = Color32::from_rgb(0x13, 0x16, 0x1B);
            let mut remove: Option<usize> = None;
            for (i, m) in self.draft.auto_messages.iter_mut().enumerate() {
                let frame = egui::Frame::new()
                    .fill(if i % 2 == 0 { stripe } else { stripe_alt })
                    .inner_margin(egui::Margin::symmetric(8, 6));
                frame.show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let is_on = m.enabled;
                        ui.checkbox(
                            &mut m.enabled,
                            RichText::new(if is_on { "On" } else { "Off" })
                                .strong()
                                .color(if is_on { OK } else { TEXT_DIM }),
                        )
                        .on_hover_text("Tick to send this message on its timer; untick to pause it.");
                        ui.label(faint("every"));
                        ui.add(
                            egui::DragValue::new(&mut m.interval_secs)
                                .range(1..=86_400)
                                .speed(1.0)
                                .suffix(" s"),
                        )
                        .on_hover_text("Interval in seconds (e.g. 60 = every 1 minute).");
                        if m.interval_secs >= 60 {
                            let mins = m.interval_secs / 60;
                            let secs = m.interval_secs % 60;
                            let human = if secs == 0 {
                                format!("{mins}m")
                            } else {
                                format!("{mins}m {secs}s")
                            };
                            ui.label(faint(format!("({human})")));
                        }
                        egui::ComboBox::from_id_salt(("auto_msg_channel", i, m.id))
                            .width(96.0)
                            .selected_text(m.channel.clone())
                            .show_ui(ui, |ui| {
                                for c in ["public", "team", "party"] {
                                    ui.selectable_value(&mut m.channel, c.to_string(), c);
                                }
                            });
                        if ghost_button(ui, "Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                    ui.add_space(4.0);
                    dim_edit(
                        ui,
                        egui::TextEdit::singleline(&mut m.text)
                            .desired_width(ui.available_width())
                            .hint_text("Message to send, e.g. join our community server - 1v1 me"),
                    );
                });
                ui.add_space(4.0);
            }
            if let Some(i) = remove {
                self.draft.auto_messages.remove(i);
            }
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(faint(
                    "Messages longer than one TF2 chat line are split into plain consecutive chunks (never numbered). Public/team messages use the same rate limiter as every other outgoing line, so very short intervals may queue; party chat is unthrottled. Turn an entry off (or untick On) and Save & apply to pause it — its text and settings stay saved.",
                ))
                .wrap(),
            );
        });
    }

    fn page_players(&mut self, ui: &mut egui::Ui, shared: &SharedState) {
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let width = ui.available_width();
            ui.set_max_width(width);

            section_heading(ui, "PLAYERS");
            ui.add(
                egui::Label::new(faint(
                    "Everyone in this match. Score, kills, deaths and class come from the live demo's tf_player_manager entity - the same numbers the in-game scoreboard shows (up to ~30 s behind). Ping and connected time come from TF2 status. Click a name for the Steam profile; right-click a player for the menu (Steam links, set custom alias, ignore). The Alias column only shows custom aliases you set yourself - never name history.",
                ))
                .wrap(),
            );
            ui.add_space(8.0);

            section_heading(ui, &format!("SCOREBOARD ({})", shared.player_rows.len()));
            if shared.player_rows.is_empty() {
                ui.add(
                    egui::Label::new(faint(
                        "Waiting for the match roster. It fills in from TF2 status and the live demo as soon as you are on a map.",
                    ))
                    .wrap(),
                );
            } else {
                // Fluid table: the columns span the full panel width and grow with the window.
                let gap = 10.0_f32;
                let pad = 6.0_f32;
                let show_sid = width >= 1040.0;
                let n_cols = if show_sid { 9.0 } else { 8.0 };
                let cells_avail = (width - pad * 2.0).max(380.0);
                let usable = (cells_avail - gap * (n_cols - 1.0)).max(360.0);
                let (player_w, alias_w, sid_w, class_w, score_w, kd_w, ping_w, time_w) = if show_sid {
                    (
                        usable * 0.28,
                        usable * 0.14,
                        usable * 0.14,
                        usable * 0.09,
                        usable * 0.08,
                        usable * 0.06,
                        usable * 0.065,
                        usable * 0.085,
                    )
                } else {
                    (
                        usable * 0.30,
                        usable * 0.16,
                        0.0,
                        usable * 0.11,
                        usable * 0.10,
                        usable * 0.07,
                        usable * 0.09,
                        usable * 0.10,
                    )
                };
                let head_bg = Color32::from_rgb(0x22, 0x27, 0x30);
                let stripe = Color32::from_rgb(0x18, 0x1C, 0x22);
                let stripe_alt = Color32::from_rgb(0x13, 0x16, 0x1B);

                let mut teams: Vec<String> = Vec::new();
                for row in &shared.player_rows {
                    if !teams.contains(&row.team) {
                        teams.push(row.team.clone());
                    }
                }
                for team in teams {
                    let members: Vec<&crate::engine::PlayerRow> = shared
                        .player_rows
                        .iter()
                        .filter(|r| r.team == team)
                        .collect();
                    let (label, col) = match team.as_str() {
                        "BLU" => ("BLU", TEAM_BLUE),
                        "RED" => ("RED", TEAM_RED),
                        "Spectator" => ("SPECTATOR", TEXT_DIM),
                        _ => ("UNASSIGNED", TEXT_DIM),
                    };
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("{}  ({})", label, members.len()))
                            .size(15.0)
                            .strong()
                            .color(col),
                    );
                    ui.add_space(1.0);

                    // Header row
                    egui::Frame::new()
                        .fill(head_bg)
                        .inner_margin(egui::Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.set_min_width(cells_avail);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                fixed_cell(ui, player_w, 22.0, |ui| ui.label(RichText::new("Player").size(13.0).strong().color(TEXT)));
                                fixed_cell(ui, alias_w, 22.0, |ui| ui.label(RichText::new("Alias").size(13.0).strong().color(TEXT)));
                                if show_sid {
                                    fixed_cell(ui, sid_w, 22.0, |ui| ui.label(RichText::new("SteamID").size(13.0).strong().color(TEXT)));
                                }
                                fixed_cell(ui, class_w, 22.0, |ui| ui.label(RichText::new("Class").size(13.0).strong().color(TEXT)));
                                fixed_cell(ui, score_w, 22.0, |ui| ui.label(RichText::new("Score").size(13.0).strong().color(TEXT)));
                                fixed_cell(ui, kd_w, 22.0, |ui| ui.label(RichText::new("K").size(13.0).strong().color(TEXT)));
                                fixed_cell(ui, kd_w, 22.0, |ui| ui.label(RichText::new("D").size(13.0).strong().color(TEXT)));
                                fixed_cell(ui, ping_w, 22.0, |ui| ui.label(RichText::new("Ping").size(13.0).strong().color(TEXT)));
                                fixed_cell(ui, time_w, 22.0, |ui| ui.label(RichText::new("Time").size(13.0).strong().color(TEXT)));
                            });
                        });

                    for (ri, row) in members.iter().enumerate() {
                        let ignored = ignore_list_has(&self.draft.ignore_list, row);
                        let custom_alias = self
                            .draft
                            .player_aliases
                            .get(&row.steam_id)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        let has_custom = custom_alias.is_some();
                        // Player is always their current in-game name. The Alias column is ONLY
                        // the user-set custom alias (right-click -> Set alias), never automatic
                        // name history / Steam persona names.
                        let shown_name = row.name.clone();
                        let alias_cell = custom_alias.clone();
                        let mut full_tip = format!("{}  ({})", row.name, row.steam_id);
                        if let Some(ca) = &custom_alias {
                            full_tip.push_str(&format!("\ncustom alias: {ca}"));
                        }

                        let mut action: Option<PlayerAction> = None;
                        let frame = egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .fill(if ri % 2 == 0 { stripe } else { stripe_alt });
                        let row_resp = frame
                            .show(ui, |ui| {
                                ui.set_min_width(cells_avail);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    fixed_cell(ui, player_w, 20.0, |ui| {
                                        let mut name = shown_name.clone();
                                        if row.is_me {
                                            name.push_str(" (you)");
                                        }
                                        let resp = player_link(ui, &name, if row.is_me { ACCENT } else { TEXT })
                                            .on_hover_text(format!(
                                                "Click: Steam profile · Right-click: menu\n{full_tip}"
                                            ));
                                        if resp.clicked() {
                                            if let Some(s64) = crate::engine::steam64_from_steamid3(&row.steam_id) {
                                                ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
                                                    "https://steamcommunity.com/profiles/{s64}"
                                                )));
                                            }
                                        }
                                        resp.context_menu(|ui| {
                                            if let Some(a) = player_menu(ui, row, ignored, has_custom) {
                                                action = Some(a);
                                            }
                                        });
                                    });
                                    fixed_cell(ui, alias_w, 20.0, |ui| {
                                        if let Some(ca) = &alias_cell {
                                            let mut shown = ca.clone();
                                            let maxc = ((alias_w / 7.5) as usize).clamp(8, 30);
                                            if shown.chars().count() > maxc {
                                                shown = shown.chars().take(maxc.saturating_sub(1)).collect::<String>() + "...";
                                            }
                                            ui.label(RichText::new(shown).color(ACCENT))
                                                .on_hover_text(ca);
                                        } else {
                                            ui.label(faint("—"));
                                        }
                                    });
                                    if show_sid {
                                        fixed_cell(ui, sid_w, 20.0, |ui| {
                                            ui.label(theme::mono(row.steam_id.as_str()));
                                        });
                                    }
                                    fixed_cell(ui, class_w, 20.0, |ui| {
                                        ui.label(if row.class_name.is_empty() {
                                            faint("—")
                                        } else {
                                            RichText::new(&row.class_name).color(TEXT)
                                        });
                                    });
                                    fixed_cell(ui, score_w, 20.0, |ui| {
                                        ui.label(RichText::new(row.score.to_string()).color(TEXT));
                                    });
                                    fixed_cell(ui, kd_w, 20.0, |ui| {
                                        ui.label(RichText::new(row.kills.to_string()).color(TEXT));
                                    });
                                    fixed_cell(ui, kd_w, 20.0, |ui| {
                                        ui.label(RichText::new(row.deaths.to_string()).color(TEXT));
                                    });
                                    fixed_cell(ui, ping_w, 20.0, |ui| {
                                        ui.label(theme::mono(if row.ping.is_empty() {
                                            "—".into()
                                        } else {
                                            row.ping.clone()
                                        }));
                                    });
                                    fixed_cell(ui, time_w, 20.0, |ui| {
                                        ui.label(theme::mono(if row.connected.is_empty() {
                                            "—".into()
                                        } else {
                                            row.connected.clone()
                                        }));
                                    });
                                });
                            })
                            .response
                            .interact(egui::Sense::click());
                        if row_resp.hovered() {
                            // Row hover highlight: light overlay + thin border so the row under the
                            // pointer stands out from the alternating row bands.
                            let r = row_resp.rect;
                            ui.painter().rect_filled(
                                r,
                                egui::CornerRadius::same(2),
                                Color32::from_rgba_unmultiplied(0x5A, 0x66, 0x7A, 38),
                            );
                            ui.painter().rect_stroke(
                                r,
                                egui::CornerRadius::same(2),
                                Stroke::new(1.0, Color32::from_rgb(0x3E, 0x48, 0x58)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        row_resp.context_menu(|ui| {
                            if let Some(a) = player_menu(ui, row, ignored, has_custom) {
                                action = Some(a);
                            }
                        });
                        if let Some(a) = action {
                            self.handle_player_action(a, row, ui.ctx());
                        }
                    }
                }
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(faint(
                        "Score/K/D are read from the demo's tf_player_manager entity and match the in-game scoreboard. Assists are not networked per player in TF2, so there is no A column. Ping and Time are live from status.",
                    ))
                    .wrap(),
                );
            }
            ui.add_space(8.0);
            ui.checkbox(&mut self.show_manual_ignore, "Show manual ignore list");
            ui.add(
                egui::Label::new(faint(
                    "Right-click a player to ignore/unignore them, set a custom alias, or open their Steam profile / SteamHistory. Custom aliases are the only thing shown in the Alias column. Tick the box above to edit the ignore list as names or SteamIDs by hand.",
                ))
                .wrap(),
            );
            if self.show_manual_ignore {
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);
                section_heading(ui, "IGNORE LIST");
                ui.add(
                    egui::Label::new(faint(
                        "Applies to auto trash talk (killsay, domination, revenge, group lines) and auto death excuses. One entry per line: player name, or SteamID in U:1:... / SteamID64 / STEAM_0:... form. Matching ignores case, colours and invisible decoration. Lines starting with # are comments; SteamID entries use the names learned from TF2 status.",
                    ))
                    .wrap(),
                );
                ui.add_space(6.0);
                dim_edit(
                    ui,
                    egui::TextEdit::multiline(&mut self.draft.ignore_list)
                        .desired_rows(6)
                        .desired_width(width)
                        .hint_text("One player name or SteamID per line"),
                );
                ui.add_space(4.0);
                let entries = self
                    .draft
                    .ignore_list
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .count();
                ui.horizontal(|ui| {
                    ui.label(faint(format!(
                        "{} {} in the list.",
                        entries,
                        if entries == 1 { "entry" } else { "entries" }
                    )));
                    if self.is_dirty() {
                        ui.label(faint("Press Apply to save and activate changes."));
                    }
                });
            }
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(faint(
                    "The Players tab and its ignore list are only active while Settings → PLAYERS TAB → Show the Players tab is ticked (untick to hide this tab and stop ignoring everyone; the list is kept).",
                ))
                .wrap(),
            );
        });
    }

    fn handle_player_action(&mut self, action: PlayerAction, row: &crate::engine::PlayerRow, ctx: &egui::Context) {
        match action {
            PlayerAction::Steam(id) => {
                if let Some(s64) = crate::engine::steam64_from_steamid3(&id) {
                    ctx.open_url(egui::OpenUrl::new_tab(format!(
                        "https://steamcommunity.com/profiles/{s64}"
                    )));
                }
            }
            PlayerAction::History(id) => {
                if let Some(s64) = crate::engine::steam64_from_steamid3(&id) {
                    ctx.open_url(egui::OpenUrl::new_tab(format!(
                        "https://steamhistory.net/id/{s64}"
                    )));
                }
            }
            PlayerAction::SetAlias(id) => {
                self.alias_editor = Some(AliasEditor {
                    steam_id: id,
                    player_name: row.name.clone(),
                    text: self
                        .draft
                        .player_aliases
                        .get(&row.steam_id)
                        .cloned()
                        .unwrap_or_default(),
                });
            }
            PlayerAction::ClearAlias(id) => {
                self.draft.player_aliases.remove(&id);
                self.apply_settings();
                self.flash = Some((format!("Cleared custom alias for {}", row.name), false, Instant::now()));
            }
            PlayerAction::ToggleIgnore(id) => {
                if ignore_list_has(&self.draft.ignore_list, row) {
                    self.draft.ignore_list = remove_ignore_entries(&self.draft.ignore_list, row);
                    self.apply_settings();
                    self.flash = Some((format!("Unignored {}", row.name), false, Instant::now()));
                } else {
                    if !self.draft.ignore_list.is_empty() && !self.draft.ignore_list.ends_with('\n') {
                        self.draft.ignore_list.push('\n');
                    }
                    self.draft.ignore_list.push_str(&id);
                    self.draft.ignore_list.push('\n');
                    self.apply_settings();
                    self.flash = Some((format!("Ignored {} - auto lines skipped", row.name), false, Instant::now()));
                }
            }
        }
    }

    fn alias_editor_window(&mut self, ctx: &egui::Context) {
        let Some(mut ed) = self.alias_editor.take() else { return };
        let mut save = false;
        let mut clear = false;
        let mut cancel = false;
        egui::Window::new("Set alias")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(280.0);
                ui.add(
                    egui::Label::new(faint(format!(
                        "Custom alias for {} ({}). Shown in the Alias column; their in-game name stays in the Player column.",
                        ed.player_name, ed.steam_id
                    )))
                    .wrap(),
                );
                ui.add_space(6.0);
                let resp = dim_edit(
                    ui,
                    egui::TextEdit::singleline(&mut ed.text)
                        .desired_width(280.0)
                        .hint_text("custom alias (empty clears it)"),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if accent_button(ui, "Save").clicked() {
                        save = true;
                    }
                    if ghost_button(ui, "Clear").clicked() {
                        clear = true;
                    }
                    if ghost_button(ui, "Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            let v = ed.text.trim().to_string();
            if v.is_empty() {
                self.draft.player_aliases.remove(&ed.steam_id);
                self.flash = Some((format!("Cleared custom alias for {}", ed.player_name), false, Instant::now()));
            } else {
                self.draft.player_aliases.insert(ed.steam_id.clone(), v.clone());
                self.flash = Some((format!("Alias set for {}: {v}", ed.player_name), false, Instant::now()));
            }
            self.apply_settings();
            self.alias_editor = None;
        } else if clear {
            self.draft.player_aliases.remove(&ed.steam_id);
            self.apply_settings();
            self.flash = Some((format!("Cleared custom alias for {}", ed.player_name), false, Instant::now()));
            self.alias_editor = None;
        } else if !cancel {
            self.alias_editor = Some(ed);
        }
    }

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
                ("/trashtalk", "Auto trash talk: after each kill you get (read from the TF2 killfeed), a trash-talk line is sent to public chat. Quick bursts are grouped: 4+ kills in a row → one group line naming the victims (e.g. \"4 in a row: A, B, C, D. sit down, all of you.\"), 3+ kills with a crit or one-shot in the mix → a crit group line; otherwise one line per kill. DOMINATION: the 4th unanswered kill on the same victim (TF2's own domination rule) posts a domination line instead of the normal one (71 lines, e.g. \"domination on X. that's 4. sit down.\"); killing someone who was dominating you is REVENGE and posts a revenge line (24 lines). Lines are sent on the next engine tick (instant, same as death say) and queued, so a chat rate limit only delays them (never drops). /trashtalk toggles it, /trashtalk on | off sets it explicitly; add -team or -party to pick the channel (e.g. /trashtalk-team, /trashtalk-party off)"),
                ("/trashtalk-faces [on|off]", "Face flag for /trashtalk: after each kill/domination/revenge it sends ONLY a kaomoji face + action word — e.g. \"(⌐■_■) clapped\", \"ಠ_ಠ dominated\", \"(¬‿¬) avenged\" — no victim name, no sentence. ~140 face+word pairs shuffled across kill / headshot / crit / domination / revenge / multikill pools. Enabling it turns plain /trashtalk off, and /trashtalk on turns the faces flag off (confirmations: [Auto Trash Talk Off] / [Auto Trash Talk Faces On]). Channel suffixes work in either order: /trashtalk-faces-party, /trashtalk-party-faces, -team, -public."),
                ("/deathsay-faces [on|off]", "Face flag for /deathsay: when you die it sends ONLY a kaomoji face + death word — e.g. \"(T_T) died\", \"(x_x) folded\", \"(°ロ°) deleted\" — no killer name, no excuse sentence. Enabling it disables plain /deathsay and vice versa ([Auto Death Excuses Faces On] / [Auto Death Excuses Off]). /deathsay-faces-party etc. work too."),
                ("/deathsay", "Auto death excuses: when the TF2 killfeed shows YOU died, a creative excuse is posted to public chat — {name} is the killer, {weapon} is what got you (e.g. \"{name}, y-y-you're hacking!\", \"CAN YOU PLEASE KICK {name} HES CHEATING\", \"lag. definitely lag.\"). /deathsay toggles it, /deathsay on | off sets it explicitly; add -team or -party for the channel. 182 built-in lines; custom lines in Settings → Death say → My lines"),
                ("/decode <morse>", "Decode Morse code and show the text (nothing is sent)"),
                ("/encrypt <message>", "Encrypt with your shared key and send an ENC1 token. If the token is too long for one TF2 chat line it is split into two or more ENC1 tokens (one chat message each) — every token decrypts on its own"),
                ("/encrypt-<code> <msg>", "Translate <msg> into that language FIRST, then encrypt the translation and send the ENC1 token. e.g. /encrypt-ru hello → token of «привет». Channel suffix works too: /encrypt-fr-team …"),
                ("/decrypt <ENC1…>", "Decrypt an ENC1 token and post the text to party chat as [DEC] text (…-team / …-public override)"),
                ("/languages", "List available language codes"),
                ("/aliases", "List the custom aliases you set in the Players tab (right-click → Set alias) in party chat"),
                ("/help", "Show this command reference: a compact command list in party chat, plus the full text in the app"),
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
    // Encryption
    // =========================================================================================

    fn page_encryption(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let key_now = self.secrets.encryption_key.trim().to_string();
            label_row(ui, "Shared key", |ui| {
                dim_edit(
                    ui,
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
                dim_edit(ui, TextEdit::singleline(&mut self.draft.rcon_host).desired_width(120.0).hint_text("0.0.0.0"));
                ui.label(faint("port"));
                ui.add(egui::DragValue::new(&mut self.draft.rcon_port).range(1..=65535).speed(1));
                ui.label(faint("0.0.0.0 or 127.0.0.1 = this PC"));
            });
            label_row(ui, "RCON password", |ui| {
                let hint = if self.secrets.rcon_password.is_empty() && self.saved.connection().password_saved { "saved - type to replace" } else { "rcon_password from autoexec.cfg" };
                dim_edit(ui, TextEdit::singleline(&mut self.secrets.rcon_password).password(!self.show_pw).desired_width(200.0).hint_text(hint));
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
                dim_edit(ui, TextEdit::singleline(&mut self.draft.tf2_dir).desired_width(260.0));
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
                dim_edit(ui, TextEdit::singleline(&mut self.draft.console_log).desired_width(300.0));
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
            // ---------- Killfeed tab ----------
            section_heading(ui, "LIVE KILLFEED");
            ui.checkbox(&mut self.draft.killfeed_tab, "Show the Killfeed tab");
            ui.add(egui::Label::new(faint("The tab shows up in the left menu as soon as you tick this box (press Apply to keep it after a restart).")).wrap());
            ui.add(egui::Label::new(faint("Needs TF2 Demo Support auto-recording into tf\\demos (ds_enable 1 or 2, the default 2 = all matches; writes highlight_*.dem) — a manual record file in tf\\ also works — plus console logging monitored above. Kills are instant from console.log; assists, domination/revenge flags, classes and scores arrive when TF2 flushes the demo buffer (about 6-30 s behind). Without a demo recording only the instant console killfeed rows show.")).wrap());

            ui.add_space(8.0);
            ui.separator();
            // ---------- Players tab ----------
            section_heading(ui, "PLAYERS TAB");
            ui.checkbox(&mut self.draft.ignore_tab, "Show the Players tab");
            ui.add(egui::Label::new(faint("Tick to show the Players tab in the left menu and enable its ignore list. Unticking hides the tab and stops ignoring everyone (the list text is kept). Press Apply to keep it after a restart.")).wrap());
            ui.add(egui::Label::new(faint("The tab holds the ignore list and the live alias list for this match. Auto trash talk (killsay, domination, revenge, group lines) and auto death excuses are skipped for anyone on the ignore list.")).wrap());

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
                        dim_edit(ui, TextEdit::singleline(&mut self.secrets.deepl_key).password(true).desired_width(260.0).hint_text(hint));
                    });
                    ui.add(egui::Label::new(faint("Free keys end with :fx (api-free host); Pro keys use api.deepl.com")).wrap());
                }
                "libretranslate" => {
                    label_row(ui, "API key", |ui| {
                        dim_edit(ui, TextEdit::singleline(&mut self.secrets.libretranslate_key).password(true).desired_width(260.0).hint_text("optional API key (local server usually needs none)"));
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
                let tt = ui.checkbox(&mut self.draft.trash_talk, "Auto trash talk after my kills");
                if tt.changed() && self.draft.trash_talk {
                    self.draft.faces = false;
                }
                let kz = ui.checkbox(&mut self.draft.faces, "Trash talk faces: face + word instead of lines (turns line trash talk off)");
                if kz.changed() && self.draft.faces {
                    self.draft.trash_talk = false;
                }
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
                dim_edit(
                    ui,
                    egui::TextEdit::multiline(&mut self.draft.trash_talk_custom)
                        .desired_rows(2)
                        .desired_width(380.0)
                        .hint_text("optional: your own lines, one per line ({name} = victim) e.g. get clapped {name}"),
                );
            });
            ui.add(
                egui::Label::new(faint(
                    "When the killfeed shows you got a kill, posts a trash-talk line (905 single-kill + 71 domination + 24 revenge lines + 20 group lines). Mutually exclusive with the faces tick (/trashtalk-faces): ticking that sends ONLY a kaomoji face + action word (e.g. (⌐■_■) clapped) instead, and unticks trash talk. Headshots and crits use their specific pools; other kills are shuffled between weapon/class pools, the short classic pool (ez, ez kid, ez noob, ur bad, cry noob, pleb, scrub, bad kid, rekt, pwned, L2P, QQ, gg no re, ...) and the big generic pool - no fixed order. The 4th unanswered kill on the same victim is a domination (TF2's rule) and posts a domination line instead; killing someone who was dominating you is revenge and posts a revenge line. 4+ quick kills → one group line naming everyone; 3+ with a crit or one-shot → crit group line; otherwise one line per kill. Group thresholds post immediately; single lines are sent on the next engine tick (instant, same as death say), queued so chat rate limits only delay them. Names are ASCII-folded ('...' instead of ellipsis, other unicode dropped) so non-ASCII chat filters never block the line. Custom lines above replace the pools ({name} = victim). Toggle in game: /trashtalk on | off, /trashtalk-faces on | off; /deathsay on | off, /deathsay-faces on | off. Enabling a faces flag disables its plain mode and vice versa. Add -team / -party for the channel.",
                ))
                .wrap(),
            );
            label_row(ui, "Death say", |ui| {
                let ds = ui.checkbox(&mut self.draft.death_say, "Auto death excuses when I die");
                if ds.changed() && self.draft.death_say {
                    self.draft.death_say_faces = false;
                }
                let dsf = ui.checkbox(&mut self.draft.death_say_faces, "Death say faces: face + word instead of excuses (turns excuses off)");
                if dsf.changed() && self.draft.death_say_faces {
                    self.draft.death_say = false;
                }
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
                dim_edit(
                    ui,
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

/// Small colored pill used by the killfeed page for crit / flag badges.
fn badge(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36);
    let edge = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 130);
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(3)
        .inner_margin(egui::Margin::symmetric(4, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.0).strong().color(color));
        })
        .response
}

fn team_color(team: u8) -> Color32 {
    match team {
        2 => TEAM_RED,
        3 => TEAM_BLUE,
        _ => TEXT,
    }
}

fn flag_color(b: &str) -> Color32 {
    match b {
        "DOMINATION" | "ASSIST DOM" => ACCENT,
        "REVENGE" | "ASSIST REV" => OK,
        "FIRST BLOOD" => WARN,
        "FEIGN" => TEXT_FAINT,
        "AUS" => Color32::from_rgb(0xE8, 0xC8, 0x4A),
        "PURG" => BLUE,
        _ => TEXT_DIM,
    }
}

fn crit_color(b: &str) -> Color32 {
    match b {
        "HEADSHOT" => Color32::from_rgb(0xF0, 0x8A, 0x4B),
        "BACKSTAB" => Color32::from_rgb(0xB0, 0x86, 0xE0),
        "DECAP" => ACCENT,
        "CRIT" => WARN,
        "MINI-CRIT" => Color32::from_rgb(0xC8, 0xB4, 0x7A),
        _ => TEXT_DIM,
    }
}

const LABEL_W: f32 = 110.0;

/// Whether a roster row is already covered by the ignore-list draft (SteamID in any form or
/// the current/alias name), used to show IGNORED instead of an Ignore button.
fn ignore_list_has(list: &str, row: &crate::engine::PlayerRow) -> bool {
    list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).any(|entry| {
        if crate::aliases::canonical_steam_id(entry).as_deref() == Some(row.steam_id.as_str()) {
            return true;
        }
        entry.eq_ignore_ascii_case(&row.name)
            || row.aliases.iter().any(|a| entry.eq_ignore_ascii_case(a))
    })
}

#[derive(Clone)]
enum PlayerAction {
    Steam(String),
    History(String),
    SetAlias(String),
    ClearAlias(String),
    ToggleIgnore(String),
}


/// Right-click player menu: Steam links, custom alias, ignore toggle. Draws with the same dark
/// theme colours as the rest of the app.
fn player_menu(ui: &mut egui::Ui, row: &crate::engine::PlayerRow, ignored: bool, has_custom: bool) -> Option<PlayerAction> {
    ui.visuals_mut().override_text_color = Some(TEXT);
    ui.set_min_width(190.0);
    ui.label(faint(format!("{}  ·  {}", row.name, row.steam_id)));
    ui.separator();
    let mut action = None;
    let mut item = |ui: &mut egui::Ui, text: &str| -> bool {
        ui.button(RichText::new(text).color(TEXT)).clicked()
    };
    if item(ui, "Open Steam profile") {
        action = Some(PlayerAction::Steam(row.steam_id.clone()));
        ui.close_menu();
    }
    if item(ui, "Open SteamHistory") {
        action = Some(PlayerAction::History(row.steam_id.clone()));
        ui.close_menu();
    }
    ui.separator();
    if item(ui, if has_custom { "Change alias…" } else { "Set alias…" }) {
        action = Some(PlayerAction::SetAlias(row.steam_id.clone()));
        ui.close_menu();
    }
    if has_custom && item(ui, "Clear custom alias") {
        action = Some(PlayerAction::ClearAlias(row.steam_id.clone()));
        ui.close_menu();
    }
    ui.separator();
    if item(ui, if ignored { "Unignore player" } else { "Ignore player" }) {
        action = Some(PlayerAction::ToggleIgnore(row.steam_id.clone()));
        ui.close_menu();
    }
    action
}

/// Removes every ignore-list line that covers `row` (SteamID in any form, current name or a
/// known alias), preserving comments and other entries.
fn remove_ignore_entries(list: &str, row: &crate::engine::PlayerRow) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for raw in list.lines() {
        let e = raw.trim();
        if e.is_empty() || e.starts_with('#') {
            if !e.is_empty() {
                kept.push(raw);
            }
            continue;
        }
        let hit = crate::aliases::canonical_steam_id(e).as_deref() == Some(row.steam_id.as_str())
            || e.eq_ignore_ascii_case(&row.name)
            || row.aliases.iter().any(|a| e.eq_ignore_ascii_case(a));
        if !hit {
            kept.push(raw);
        }
    }
    kept.join("\n")
}

/// Player name rendered as a link-on-hover: normal text at rest, blue underlined text plus
/// a pointing-hand cursor while hovered. Returns the clickable Label response so callers can
/// open the Steam profile on click and attach the player menu on right-click.
fn player_link(ui: &mut egui::Ui, text: &str, base: Color32) -> egui::Response {
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let normal = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font_id.clone(), base));
    let (rect, response) = ui.allocate_exact_size(normal.size(), egui::Sense::click());
    if response.hovered() {
        let link = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font_id, BLUE));
        ui.painter().galley(rect.min, link, BLUE);
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 1.0,
            Stroke::new(1.0, BLUE),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    } else {
        ui.painter().galley(rect.min, normal, base);
    }
    response
}

/// Text input with a deliberately dim placeholder/hint colour and normal typed-text colour.
/// egui derives the hint colour from the scope's weak text colour, so the scope overrides that
/// while the widget itself pins its typed text to TEXT.
fn dim_edit(ui: &mut egui::Ui, edit: egui::TextEdit<'_>) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().override_text_color = Some(Color32::from_rgb(0x6E, 0x74, 0x7F));
        ui.add(edit.text_color(TEXT))
    })
    .inner
}

/// Fixed-width, left-aligned table cell. Keeps header labels and row values on the same left
/// edge in the fluid scoreboard columns.
fn fixed_cell<R>(ui: &mut egui::Ui, w: f32, h: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(egui::vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(w);
        add(ui)
    })
    .inner
}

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
