use crate::api::{Agent, Client, Credentials, Entry, Hit, KeyKind, Shared};
use crate::config::Settings;
use crate::memory;
use crate::theme::{self, Role, chip, dialog, field_label};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Entries,
    Search,
    Shared,
}

pub enum Msg {
    Connected(Result<(Client, Vec<Agent>), String>),
    Namespaces(String, Vec<String>),
    Entries(String, String, Vec<Entry>),
    Hits(Vec<Hit>),
    Shared(Vec<Shared>),
    Saved(String),
    Info(String),
    Error(String),
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

pub struct Account {
    pub open: bool,
    pub key: String,
    pub error: Option<String>,
    pub busy: bool,
}

pub struct Editor {
    pub key: String,
    pub value: String,
    /// seconds, 0 = keep forever
    pub ttl: i64,
    pub new: bool,
    pub original: String,
}

pub struct SharedForm {
    pub id: Option<String>,
    pub name: String,
    pub agents: HashSet<String>,
}

#[derive(Clone)]
pub enum Confirm {
    Entry(String),
    Namespace(String, String),
    Shared(String, String),
}

pub struct App {
    pub settings: Settings,
    pub client: Option<Arc<Mutex<Client>>>,
    pub account: Account,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ctx: egui::Context,
    pub busy: usize,

    pub agents: Vec<Agent>,
    pub agent: Option<String>,
    pub namespaces: Vec<String>,
    pub counts: HashMap<String, usize>,
    pub ns: Option<String>,
    pub entries: Vec<Entry>,
    pub selected: Option<String>,
    pub editor: Option<Editor>,
    pub filter: String,

    pub tab: Tab,
    pub query: String,
    pub top_k: i64,
    pub hits: Vec<Hit>,
    pub searched: bool,
    pub shared: Vec<Shared>,
    pub shared_form: Option<SharedForm>,
    pub confirm: Option<Confirm>,
    pub toast: Option<Toast>,
    sized: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let settings = Settings::load();
        theme::apply(&cc.egui_ctx, settings.seed, settings.dark);
        let (tx, rx) = channel();
        let mut app = Self {
            settings,
            client: None,
            account: Account { open: false, key: String::new(), error: None, busy: false },
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            busy: 0,
            agents: vec![],
            agent: None,
            namespaces: vec![],
            counts: HashMap::new(),
            ns: None,
            entries: vec![],
            selected: None,
            editor: None,
            filter: String::new(),
            tab: Tab::Entries,
            query: String::new(),
            top_k: 8,
            hits: vec![],
            searched: false,
            shared: vec![],
            shared_form: None,
            confirm: None,
            toast: None,
            sized: false,
        };
        let env_key = std::env::var("ONECLAW_API_KEY").ok().filter(|k| !k.trim().is_empty());
        match env_key.or_else(|| (app.settings.remember && !app.settings.api_key.is_empty()).then(|| app.settings.api_key.clone())) {
            Some(k) => app.connect(k, false),
            None => app.account.open = true,
        }
        app
    }

    pub fn info(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: false, at: Instant::now() });
    }

    pub fn error(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: true, at: Instant::now() });
    }

    pub fn agent_name(&self, id: &str) -> String {
        self.agents.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_else(|| id.chars().take(8).collect())
    }

    pub fn connect(&mut self, key: String, from_form: bool) {
        if from_form {
            self.settings.api_key = if self.settings.remember { key.trim().to_string() } else { String::new() };
            self.settings.save();
        }
        self.account.busy = true;
        self.account.error = None;
        let creds = Credentials {
            base_url: std::env::var("ONECLAW_BASE_URL").unwrap_or_else(|_| self.settings.base_url.trim().to_string()),
            kind: if key.trim().starts_with("ocv_") { KeyKind::Agent } else { self.settings.kind },
            api_key: key.trim().to_string(),
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let mut c = Client::new(creds);
            let r = c.login().and_then(|_| c.agents());
            let _ = tx.send(Msg::Connected(r.map(|a| (c, a))));
            ctx.request_repaint();
        });
    }

    pub fn bg(&mut self, f: impl FnOnce(&mut Client) -> Vec<Msg> + Send + 'static) {
        let Some(c) = self.client.clone() else { return };
        self.busy += 1;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let msgs = f(&mut c.lock().unwrap());
            for m in msgs {
                let _ = tx.send(m);
            }
            let _ = tx.send(Msg::Info(String::new()));
            ctx.request_repaint();
        });
    }

    pub fn reload(&mut self) {
        if let Some(a) = self.agent.clone() {
            self.pick_agent(a);
        }
        self.bg(|c| match c.shared() {
            Ok(s) => vec![Msg::Shared(s)],
            Err(_) => vec![],
        });
    }

    /// loads namespaces, then every namespace's entries so the counts show up
    pub fn pick_agent(&mut self, id: String) {
        if self.agent.as_ref() != Some(&id) {
            self.ns = None;
            self.entries.clear();
            self.hits.clear();
            self.searched = false;
        }
        self.agent = Some(id.clone());
        self.selected = None;
        self.editor = None;
        let keep = self.ns.clone();
        self.bg(move |c| {
            let ns = match c.namespaces(&id) {
                Ok(n) => n,
                Err(e) => return vec![Msg::Error(e)],
            };
            let mut out = vec![Msg::Namespaces(id.clone(), ns.clone())];
            for n in &ns {
                if let Ok(e) = c.entries(&id, n) {
                    out.push(Msg::Entries(id.clone(), n.clone(), e));
                }
            }
            if let Some(k) = keep.filter(|k| ns.contains(k)).or_else(|| ns.first().cloned())
                && let Ok(e) = c.entries(&id, &k)
            {
                out.push(Msg::Entries(id.clone(), k, e));
            }
            out
        });
    }

    pub fn pick_ns(&mut self, ns: String) {
        let Some(a) = self.agent.clone() else { return };
        self.ns = Some(ns.clone());
        self.selected = None;
        self.editor = None;
        self.bg(move |c| match c.entries(&a, &ns) {
            Ok(e) => vec![Msg::Entries(a, ns, e)],
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn open(&mut self, key: &str) {
        if let Some(e) = self.entries.iter().find(|e| e.key == key) {
            let value = memory::pretty(&e.value).unwrap_or_else(|| e.value.clone());
            self.selected = Some(key.to_string());
            self.editor = Some(Editor { key: e.key.clone(), original: value.clone(), value, ttl: 0, new: false });
        }
    }

    pub fn save(&mut self) {
        let (Some(a), Some(ns), Some(ed)) = (self.agent.clone(), self.ns.clone(), self.editor.as_ref()) else { return };
        // store json compact, the way agents usually write it
        let value = serde_json::from_str::<serde_json::Value>(&ed.value).ok().filter(|_| memory::pretty(&ed.value).is_some()).map(|v| v.to_string()).unwrap_or_else(|| ed.value.clone());
        let (key, ttl) = (ed.key.trim().to_string(), (ed.ttl > 0).then_some(ed.ttl));
        self.bg(move |c| match c.put(&a, &ns, &key, &value, ttl) {
            Ok(_) => match c.entries(&a, &ns) {
                Ok(e) => vec![Msg::Entries(a, ns, e), Msg::Saved(key)],
                Err(e) => vec![Msg::Error(e)],
            },
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn search(&mut self) {
        let (Some(a), Some(ns)) = (self.agent.clone(), self.ns.clone()) else { return };
        let (q, k) = (self.query.trim().to_string(), self.top_k);
        if q.is_empty() {
            return;
        }
        self.searched = true;
        self.bg(move |c| match c.search(&a, &ns, &q, k) {
            Ok(h) => vec![Msg::Hits(h)],
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn export(&mut self) {
        let (Some(a), Some(ns)) = (self.agent.clone(), self.ns.clone()) else { return };
        let ex = memory::export(&self.agent_name(&a), &ns, &self.entries);
        let dir = directories::UserDirs::new().and_then(|u| u.download_dir().map(|d| d.to_path_buf()).or_else(|| Some(u.home_dir().to_path_buf()))).unwrap_or_else(|| ".".into());
        let p = dir.join(format!("memory-{}-{}.json", ex.agent, ns.replace('/', "_")));
        match std::fs::write(&p, serde_json::to_string_pretty(&ex).unwrap_or_default()) {
            Ok(_) => {
                let shown = directories::UserDirs::new().and_then(|u| p.strip_prefix(u.home_dir()).ok().map(|r| format!("~/{}", r.display()))).unwrap_or_else(|| p.display().to_string());
                self.info(format!("{} entries saved to {shown}", ex.entries.len()));
            }
            Err(e) => self.error(e.to_string()),
        }
    }

    pub fn run_confirm(&mut self, c: Confirm) {
        let Some(a) = self.agent.clone() else { return };
        match c {
            Confirm::Entry(key) => {
                let Some(ns) = self.ns.clone() else { return };
                self.editor = None;
                self.selected = None;
                self.bg(move |c| match c.delete(&a, &ns, &key).and_then(|_| c.entries(&a, &ns)) {
                    Ok(e) => vec![Msg::Entries(a, ns, e), Msg::Info(format!("Deleted {key}"))],
                    Err(e) => vec![Msg::Error(e)],
                });
            }
            Confirm::Namespace(ns, _) => {
                self.bg(move |c| match c.delete_namespace(&a, &ns) {
                    Ok(_) => vec![Msg::Info(format!("Namespace {ns} deleted")), Msg::Namespaces(a.clone(), c.namespaces(&a).unwrap_or_default())],
                    Err(e) => vec![Msg::Error(e)],
                });
                self.ns = None;
                self.entries.clear();
            }
            Confirm::Shared(id, _) => self.bg(move |c| match c.delete_shared(&id).and_then(|_| c.shared()) {
                Ok(s) => vec![Msg::Shared(s), Msg::Info("Shared namespace removed".into())],
                Err(e) => vec![Msg::Error(e)],
            }),
        }
    }

    pub fn save_shared(&mut self, f: SharedForm) {
        let ids: Vec<String> = f.agents.into_iter().collect();
        self.bg(move |c| {
            let r = match &f.id {
                Some(id) => c.update_shared(id, &ids),
                None => c.create_shared(f.name.trim(), &ids),
            };
            match r.and_then(|_| c.shared()) {
                Ok(s) => vec![Msg::Shared(s), Msg::Info("Shared namespace saved".into())],
                Err(e) => vec![Msg::Error(e)],
            }
        });
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Connected(Ok((c, agents))) => {
                self.client = Some(Arc::new(Mutex::new(c)));
                self.agents = agents;
                self.agents.sort_by_key(|a| a.name.to_lowercase());
                self.account = Account { open: false, key: String::new(), error: None, busy: false };
                if let Some(a) = self.agents.first().map(|a| a.id.clone()) {
                    self.pick_agent(a);
                }
                self.reload();
            }
            Msg::Connected(Err(e)) => {
                self.account.busy = false;
                self.account.error = Some(e);
                self.account.open = true;
            }
            Msg::Namespaces(a, ns) if self.agent.as_ref() == Some(&a) => {
                self.counts.retain(|k, _| ns.contains(k));
                if self.ns.is_none() {
                    self.ns = ns.first().cloned();
                }
                self.namespaces = ns;
            }
            Msg::Entries(a, ns, mut e) if self.agent.as_ref() == Some(&a) => {
                self.counts.insert(ns.clone(), e.len());
                if self.ns.as_ref() == Some(&ns) {
                    e.sort_by(|x, y| y.updated_at.cmp(&x.updated_at));
                    self.entries = e;
                }
            }
            Msg::Namespaces(..) | Msg::Entries(..) => {}
            Msg::Hits(h) => self.hits = h,
            Msg::Shared(s) => self.shared = s,
            Msg::Saved(k) => {
                self.info(format!("Saved {k}"));
                self.open(&k);
            }
            Msg::Info(s) if s.is_empty() => self.busy = self.busy.saturating_sub(1),
            Msg::Info(s) => self.info(s),
            Msg::Error(e) => self.error(e),
        }
    }

    // --- chrome ---

    fn top_bar(&mut self, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        egui::TopBottomPanel::top("top")
            .show_separator_line(false)
            .exact_height(60.0)
            .frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(16, 0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    theme::icon_tile(ui, &sc, "💾", 36.0);
                    ui.label(RichText::new("Memory Explorer").size(19.0).color(sc.on_surface));
                    ui.label(RichText::new("for 1Claw").color(sc.on_surface_variant));
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button(RichText::new("🎨").size(16.0).color(sc.on_surface_variant), |ui| self.palette_menu(ui, ctx));
                        if self.client.is_some() {
                            let b = egui::Button::new(RichText::new("✔  1Claw connected").color(sc.on_success_container))
                                .fill(sc.success_container)
                                .corner_radius(CornerRadius::same(18))
                                .min_size(egui::vec2(0.0, 34.0));
                            if ui.add(b).clicked() {
                                self.account.open = true;
                            }
                            if ui.add(sc.text_button("⟳", sc.on_surface_variant)).on_hover_text("Reload (F5)").clicked() {
                                self.reload();
                            }
                        } else if ui.add(sc.filled("🔑  Connect 1Claw").min_size(egui::vec2(0.0, 36.0))).clicked() {
                            self.account.open = true;
                        }
                        if self.busy > 0 || self.account.busy {
                            ui.add(egui::Spinner::new().color(sc.primary));
                        }
                    });
                });
            });
    }

    fn palette_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        ui.label(RichText::new("Color").small().color(sc.on_surface_variant));
        ui.horizontal(|ui| {
            for (seed, name) in theme::SEEDS {
                let c = Color32::from_rgb(seed[0], seed[1], seed[2]);
                if theme::swatch(ui, c, *seed == self.settings.seed, sc.on_surface).on_hover_text(*name).clicked() {
                    self.settings.seed = *seed;
                    theme::apply(ctx, self.settings.seed, self.settings.dark);
                    self.settings.save();
                }
            }
        });
        ui.horizontal(|ui| {
            for (dark, lab) in [(false, "☀ Light"), (true, "🌙 Dark")] {
                if ui.selectable_label(self.settings.dark == dark, lab).clicked() {
                    self.settings.dark = dark;
                    theme::apply(ctx, self.settings.seed, dark);
                    self.settings.save();
                }
            }
        });
    }

    fn account_dialog(&mut self, ctx: &egui::Context) {
        if !self.account.open {
            return;
        }
        let sc = theme::scheme(ctx);
        let mut close = self.client.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut go = None;
        let mut disconnect = false;
        dialog(ctx, "1Claw account", |ui| {
            ui.set_width(430.0);
            if self.client.is_some() {
                ui.horizontal(|ui| {
                    chip(ui, &sc, "connected", Role::Success);
                    ui.label(RichText::new(format!("{} agents", self.agents.len())).color(sc.on_surface_variant));
                });
                ui.add_space(14.0);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(sc.filled("Done")).clicked() {
                        close = true;
                    }
                    if ui.add(sc.text_button("Disconnect", sc.error)).clicked() {
                        disconnect = true;
                    }
                });
                return;
            }
            ui.label(RichText::new("Use a personal key (1ck_) that can see your agents, or an agent key (ocv_) to look at that agent's own memory.").color(sc.on_surface_variant));
            ui.add_space(10.0);
            field_label(ui, &sc, "API key");
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.account.key)
                    .password(true)
                    .hint_text("1ck_... or ocv_...")
                    .margin(Margin::symmetric(14, 10))
                    .desired_width(f32::INFINITY),
            );
            ui.checkbox(&mut self.settings.remember, "Remember me")
                .on_hover_text("Keeps the key in the settings file (plain text, readable only by you).");
            egui::CollapsingHeader::new(RichText::new("Advanced").color(sc.on_surface_variant)).show(ui, |ui| {
                field_label(ui, &sc, "API base URL");
                ui.add(egui::TextEdit::singleline(&mut self.settings.base_url).margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
            });
            if let Some(e) = &self.account.error {
                ui.add_space(6.0);
                egui::Frame::new().fill(sc.error_container).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("⚠ {e}")).color(sc.on_error_container));
                });
            }
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = !self.account.key.trim().is_empty() && !self.account.busy;
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(ok, sc.filled(if self.account.busy { "Connecting..." } else { "Connect" })).clicked() || enter) && ok {
                    go = Some(self.account.key.clone());
                }
            });
        });
        if let Some(k) = go {
            self.connect(k, true);
        }
        if disconnect {
            self.client = None;
            self.agents.clear();
            self.entries.clear();
            self.settings.api_key.clear();
            self.settings.save();
        }
        if close {
            self.account.open = false;
            self.settings.save();
        }
    }

    fn snackbar(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.toast else { return };
        if t.at.elapsed() >= Duration::from_secs(if t.error { 8 } else { 5 }) {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let sc = theme::scheme(ctx);
        let (bg, fg) = if t.error { (sc.error_container, sc.on_error_container) } else { (sc.on_surface, sc.surface) };
        let mut dismiss = false;
        egui::Area::new(egui::Id::new("snackbar"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(16, 12)).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&t.text).color(fg));
                        ui.add_space(12.0);
                        if ui.add(sc.text_button("Dismiss", if t.error { sc.error } else { sc.primary_container })).clicked() {
                            dismiss = true;
                        }
                    });
                });
            });
        if dismiss {
            self.toast = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            self.handle(m);
        }
        if !self.sized {
            self.sized = true;
            let r = ctx.screen_rect();
            if r.width() < 800.0 || r.height() < 500.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1240.0, 780.0)));
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.reload();
        }
        // ttl countdowns
        ctx.request_repaint_after(Duration::from_secs(30));

        self.top_bar(ctx);
        crate::ui::show(self, ctx);
        self.account_dialog(ctx);
        self.snackbar(ctx);
    }
}
