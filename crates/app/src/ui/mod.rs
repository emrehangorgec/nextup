//! The window.

mod calendar;
mod details;
mod entry;
mod header;
mod month;
mod settings;
pub mod text;
mod theme;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;
use eframe::egui::{self, ViewportCommand};
use nextup_core::lang::Lang;
use nextup_core::next::{Phase, due, focus};
use nextup_core::{Occurrence, join, tz};

use crate::config::{Config, Theme, View};
use crate::store::{Item, Store};
use crate::sync::{self, Command, Problem, Report};
use crate::system::shortcut::Shortcut;
use crate::system::tray::{self, Action, Tray};
use crate::system::{instance, notify};
use text::Text;
use theme::Palette;

/// Something asked for from outside the window: the tray, a shortcut, a second start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wish {
    Show,
    QuickAdd,
    Join,
    Sync,
    Reload,
    Quit,
}

pub struct Start {
    pub config: Config,
    pub store: Store,
    pub demo: bool,
    pub hidden: bool,
    pub quick: bool,
    pub message: Option<String>,
}

pub struct App {
    config: Config,
    store: Store,
    zone: Tz,
    lang: Lang,
    text: &'static Text,
    /// Nothing is saved or fetched while looking around.
    demo: bool,
    demo_now: Option<NaiveDateTime>,

    /// The day that decides which week or month is shown.
    day: NaiveDate,
    scroll_to: Option<f32>,
    visible: Option<(ViewKey, Rc<Vec<Item>>)>,
    /// The next seven days, whatever is shown.
    upcoming: Vec<Item>,
    upcoming_key: (u64, i64),

    entry: entry::Entry,
    selected: Option<details::Selected>,
    settings: settings::State,
    toast: Option<Toast>,

    commands: Sender<Command>,
    reports: Receiver<Report>,
    syncing: bool,
    synced: Option<DateTime<Utc>>,
    problems: HashMap<String, Problem>,
    /// An event was sent to the browser. Look for it when the window is back in front.
    expecting: bool,
    was_focused: bool,

    wishes: Receiver<Wish>,
    wish: Sender<Wish>,
    tray: Option<Tray>,
    shortcut: Option<Shortcut>,
    started: bool,
    /// Started with `--hidden`.
    hidden: bool,
    quitting: bool,
    #[cfg(target_os = "linux")]
    prefers_dark: bool,
    reminded: DateTime<Utc>,
}

/// Up to this many minutes ahead, "in 3 h" says more than a time of day.
const SOON: i64 = 6 * 60;

type ViewKey = (NaiveDate, NaiveDate, u64);

struct Toast {
    text: String,
    until: Instant,
    /// The local calendar as it was, to go back to.
    undo: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Start) -> App {
        theme::install(&cc.egui_ctx);
        let Start { config, store, demo, hidden, quick, message } = start;
        let zone = store.zone;
        let lang = config.lang();

        let (commands, command_receiver) = channel();
        let (report_sender, reports) = channel();
        let (wish, wishes) = channel();
        let repaint = cc.egui_ctx.clone();
        let paths = store.paths.clone();
        // Without the thread the calendar still shows the copies from last time.
        let _ = std::thread::Builder::new().name("sync".into()).spawn(move || {
            sync::run(paths, command_receiver, report_sender, || repaint.request_repaint());
        });
        if !demo {
            let _ = commands.send(Command::Sources(config.calendars.clone()));
        }

        // Minutes pass while nobody touches the window, or while it is hidden.
        let repaint = cc.egui_ctx.clone();
        let _ = std::thread::Builder::new().name("clock".into()).spawn(move || {
            loop {
                let into_minute = Utc::now().timestamp_millis().rem_euclid(60_000) as u64;
                let wait = (60_050 - into_minute).min(60_000);
                std::thread::sleep(std::time::Duration::from_millis(wait));
                repaint.request_repaint();
            }
        });

        let demo_now = demo.then(|| std::env::var("NEXTUP_DEMO_NOW").ok()?.parse().ok()).flatten();
        let mut app = App {
            lang,
            text: text::of(lang),
            zone,
            demo,
            demo_now,
            day: NaiveDate::MIN,
            scroll_to: None,
            visible: None,
            upcoming: Vec::new(),
            upcoming_key: (u64::MAX, 0),
            entry: entry::Entry::default(),
            selected: None,
            settings: settings::State::default(),
            toast: None,
            commands,
            reports,
            syncing: false,
            synced: None,
            problems: HashMap::new(),
            expecting: false,
            was_focused: true,
            wishes,
            wish,
            tray: None,
            shortcut: None,
            started: false,
            hidden,
            quitting: false,
            #[cfg(target_os = "linux")]
            prefers_dark: crate::system::prefers_dark(),
            reminded: Utc::now(),
            config,
            store,
        };
        app.go_to_today();
        app.apply_theme(&cc.egui_ctx);
        if quick {
            app.entry.focus = true;
        }
        if let Some(message) = message {
            app.say(message);
        }
        app
    }

    // ------------------------------------------------------------ state

    fn now(&self) -> DateTime<Utc> {
        match self.demo_now {
            Some(now) => tz::to_utc(&self.zone, now),
            None => Utc::now(),
        }
    }

    fn local_now(&self) -> NaiveDateTime {
        self.now().with_timezone(&self.zone).naive_local()
    }

    fn today(&self) -> NaiveDate {
        self.local_now().date()
    }

    fn go_to_today(&mut self) {
        self.day = self.today();
        let now = self.local_now();
        let hour = f32::from(chrono::Timelike::hour(&now) as u8);
        self.scroll_to = Some((hour - 2.0).max(0.0));
    }

    /// Moves by whole screens.
    fn step(&mut self, by: i32, days_shown: usize) {
        self.selected = None;
        self.day = if self.config.view == View::Month {
            let months = self.day.year() * 12 + self.day.month0() as i32 + by;
            NaiveDate::from_ymd_opt(months.div_euclid(12), months.rem_euclid(12) as u32 + 1, 1)
                .unwrap_or(self.day)
        } else {
            self.day + Duration::days(i64::from(by) * days_shown as i64)
        };
    }

    fn week_start(&self, day: NaiveDate) -> NaiveDate {
        let back = if self.config.week_starts_sunday {
            day.weekday().num_days_from_sunday()
        } else {
            day.weekday().num_days_from_monday()
        };
        day - Duration::days(back.into())
    }

    /// Everything that touches the days from `first` until before `after`.
    fn items(&mut self, first: NaiveDate, after: NaiveDate) -> Rc<Vec<Item>> {
        let key = (first, after, self.store.generation);
        if let Some((known, items)) = &self.visible
            && *known == key
        {
            return items.clone();
        }
        // All-day events have no zone, so the edges need some slack.
        let slack = Duration::hours(26);
        let from = tz::to_utc(&self.zone, first.and_time(Default::default())) - slack;
        let to = tz::to_utc(&self.zone, after.and_time(Default::default())) + slack;
        let mut items = self.store.between(&self.config, from, to);
        items.retain(|item| {
            let (begin, end) = item.event.days(&self.zone);
            begin < after && end >= first
        });
        let items = Rc::new(items);
        self.visible = Some((key, items.clone()));
        items
    }

    fn refresh_upcoming(&mut self) {
        let now = self.now();
        let key = (self.store.generation, now.timestamp().div_euclid(60));
        if key != self.upcoming_key {
            let zone = crate::store::local_zone();
            if zone != self.zone {
                self.zone = zone;
                self.store.move_to(zone, &self.config);
                self.go_to_today();
            }
            self.upcoming_key = (self.store.generation, key.1);
            self.upcoming = self.store.between(&self.config, now, now + Duration::days(7));
        }
    }

    fn focus(&self) -> Option<(&Item, Phase)> {
        let events: Vec<Occurrence> = self.upcoming.iter().map(|i| i.event.clone()).collect();
        let (event, phase) = focus(&events, self.now())?;
        Some((self.upcoming.iter().find(|i| i.event == *event)?, phase))
    }

    fn title<'a>(&self, event: &'a Occurrence) -> &'a str
    where
        Self: 'a,
    {
        if event.title.is_empty() { self.text.untitled } else { &event.title }
    }

    fn clock(&self, at: DateTime<Utc>) -> String {
        at.with_timezone(&self.zone).format("%H:%M").to_string()
    }

    /// "in 12 min", "Tomorrow 09:30"
    fn when(&self, event: &Occurrence, phase: Phase) -> String {
        match phase {
            Phase::Running(minutes) => self.lang.time_left(minutes),
            Phase::Upcoming(minutes) if minutes < SOON => self.lang.starts_in(minutes),
            Phase::Upcoming(_) => {
                let day = event.start.with_timezone(&self.zone).date_naive();
                format!("{} {}", self.lang.day(day, self.today()), self.clock(event.start))
            }
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        let until = Instant::now() + std::time::Duration::from_secs(5);
        self.toast = Some(Toast { text: text.into(), until, undo: None });
    }

    /// Opens a link, or leaves it on the clipboard when there is no browser to open it.
    fn browse(&mut self, ctx: &egui::Context, url: &str) -> bool {
        let opened = crate::open(url);
        if !opened {
            ctx.copy_text(url.to_string());
            self.say(self.text.no_browser);
        }
        opened
    }

    fn offer_undo(&mut self, text: &str, before: String) {
        let until = Instant::now() + std::time::Duration::from_secs(8);
        self.toast = Some(Toast { text: text.into(), until, undo: Some(before) });
    }

    // ------------------------------------------------------------ settings

    /// Call after every change to `config`.
    fn config_changed(&mut self, ctx: &egui::Context) {
        self.lang = self.config.lang();
        self.text = text::of(self.lang);
        self.store.generation += 1;
        self.apply_theme(ctx);
        if !self.demo && self.store.paths.save(&self.config).is_err() {
            self.say(self.text.could_not_save);
        }
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        #[cfg(target_os = "linux")]
        ctx.options_mut(|options| {
            options.fallback_theme =
                if self.prefers_dark { egui::Theme::Dark } else { egui::Theme::Light };
        });
        ctx.set_theme(match self.config.theme {
            Theme::System => egui::ThemePreference::System,
            Theme::Light => egui::ThemePreference::Light,
            Theme::Dark => egui::ThemePreference::Dark,
        });
    }

    fn sources_changed(&mut self) {
        if !self.demo {
            let _ = self.commands.send(Command::Sources(self.config.calendars.clone()));
        }
    }

    fn sync_now(&mut self) {
        if !self.demo && !self.syncing {
            let _ = self.commands.send(Command::Now);
        }
    }

    // ------------------------------------------------------------ the outside

    fn start(&mut self, ctx: &egui::Context) {
        self.started = true;
        if self.demo {
            return;
        }
        let ask = |wish: Wish| {
            let (sender, ctx) = (self.wish.clone(), ctx.clone());
            move || {
                let _ = sender.send(wish);
                ctx.request_repaint();
            }
        };
        let (sender, repaint) = (self.wish.clone(), ctx.clone());
        self.tray = Tray::new(self.text, move |action| {
            let _ = sender.send(match action {
                Action::Open => Wish::Show,
                Action::QuickAdd => Wish::QuickAdd,
                Action::Join => Wish::Join,
                Action::Sync => Wish::Sync,
                Action::Quit => Wish::Quit,
            });
            repaint.request_repaint();
        });
        let mut shortcut = Shortcut::new(ask(Wish::QuickAdd));
        shortcut.set(&self.config.shortcut);
        self.shortcut = Some(shortcut);

        let (show, quick, reload) = (ask(Wish::Show), ask(Wish::QuickAdd), ask(Wish::Reload));
        let _ = instance::listen(&self.store.paths, move |request| match request {
            instance::Request::Show => show(),
            instance::Request::QuickAdd => quick(),
            instance::Request::Reload => reload(),
        });
        if self.hidden {
            if self.tray.is_some() {
                // The first frame always shows the window. This takes it back right after.
                hide_window(ctx);
            } else {
                // Nowhere to click to get it back later.
                self.show_window(ctx);
            }
        }
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        if let Some(main_thread) = objc2::MainThreadMarker::new() {
            objc2_app_kit::NSApplication::sharedApplication(main_thread).unhide(None);
        }
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        if self.day != self.today() {
            self.go_to_today();
        }
    }

    fn handle_wishes(&mut self, ctx: &egui::Context) {
        while let Ok(wish) = self.wishes.try_recv() {
            match wish {
                Wish::Show => self.show_window(ctx),
                Wish::QuickAdd => {
                    self.show_window(ctx);
                    self.entry.focus = true;
                }
                Wish::Join => {
                    if let Some(url) = self.focus().and_then(|(i, _)| i.event.join_url.clone()) {
                        self.browse(ctx, &url);
                    }
                }
                Wish::Sync => self.sync_now(),
                Wish::Reload => self.store.load_local(),
                Wish::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    fn handle_reports(&mut self, ctx: &egui::Context) {
        while let Ok(report) = self.reports.try_recv() {
            match report {
                Report::Started => self.syncing = true,
                Report::Finished => self.syncing = false,
                Report::Loaded { id, calendar } => {
                    // It may have been removed while it was on its way.
                    let Some(source) = self.config.calendars.iter_mut().find(|c| c.id == id) else {
                        self.store.forget(&id);
                        continue;
                    };
                    let unnamed = source.name.is_empty();
                    if unnamed {
                        source.name = calendar.name.clone().unwrap_or_else(|| host(&source.url));
                    }
                    self.store.put(&id, calendar);
                    self.problems.remove(&id);
                    self.synced = Some(Utc::now());
                    if unnamed {
                        self.config_changed(ctx);
                    }
                }
                Report::Unchanged { id } => {
                    self.problems.remove(&id);
                    self.synced = Some(Utc::now());
                }
                Report::Failed { id, problem } => {
                    // It never worked, so the address is probably wrong. Say so at once.
                    if self.config.calendars.iter().any(|c| c.id == id && c.name.is_empty()) {
                        self.settings.open = true;
                    }
                    self.problems.insert(id, problem);
                }
            }
        }
    }

    fn update_tray(&mut self) {
        let state = match self.focus() {
            Some((item, phase)) => {
                let title = self.title(&item.event);
                let when = self.when(&item.event, phase);
                let near = match phase {
                    Phase::Upcoming(minutes) => minutes <= 12 * 60,
                    Phase::Running(_) => true,
                };
                tray::State {
                    label: if near {
                        format!("{} · {when}", shorten(title, 24))
                    } else {
                        String::new()
                    },
                    detail: format!("{title} · {when}"),
                    badge: match phase {
                        Phase::Upcoming(minutes @ 0..=99) => Some(minutes as u8),
                        _ => None,
                    },
                    can_join: item.event.join_url.is_some(),
                }
            }
            None => tray::State::default(),
        };
        if let Some(tray) = &mut self.tray {
            tray.update(state, self.text);
        }
    }

    fn remind(&mut self) {
        let now = self.now();
        let since = std::mem::replace(&mut self.reminded, now);
        let Some(minutes) = self.config.remind.filter(|_| !self.demo) else { return };
        let events: Vec<Occurrence> = self.upcoming.iter().map(|i| i.event.clone()).collect();
        for event in due(&events, since, now, Duration::minutes(minutes)) {
            let left = ((event.start - now).num_seconds() + 59).div_euclid(60).max(0);
            let mut body = format!("{} · {}", self.clock(event.start), self.lang.starts_in(left));
            if !event.location.is_empty() && event.join_url.is_none() {
                body += &format!(" · {}", event.location);
            }
            let join = event.join_url.clone().map(|url| (self.join_label(&url), url));
            notify::show(self.title(event), &body, join);
        }
    }

    fn join_label(&self, url: &str) -> String {
        match join::service(url) {
            "" => self.text.join.to_string(),
            service => (self.text.join_with)(service),
        }
    }

    fn window_events(&mut self, ctx: &egui::Context) {
        let (closing, focused) =
            ctx.input(|i| (i.viewport().close_requested(), i.viewport().focused.unwrap_or(true)));
        if closing && !self.quitting && self.tray.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            hide_window(ctx);
            self.selected = None;
        }
        if focused && !self.was_focused {
            let old = self.synced.is_none_or(|at| Utc::now() - at > Duration::seconds(60));
            if std::mem::take(&mut self.expecting) || old {
                self.sync_now();
            }
        }
        self.was_focused = focused;
    }

    fn keys(&mut self, ctx: &egui::Context, days_shown: usize) {
        use egui::{Key, Modifiers};
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::N)) {
            self.entry.focus = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Q)) {
            let _ = self.wish.send(Wish::Quit);
            ctx.request_repaint();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::W)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma)) {
            self.settings.open = !self.settings.open;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.selected.is_some() {
                self.selected = None;
            } else if !self.entry.text.is_empty() {
                self.entry.clear();
            } else {
                self.settings.open = false;
            }
        }
        // Single letters only while nobody is typing.
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if pressed(Key::N) || pressed(Key::Slash) {
            self.entry.focus = true;
        } else if pressed(Key::T) {
            self.go_to_today();
        } else if pressed(Key::ArrowLeft) {
            self.step(-1, days_shown);
        } else if pressed(Key::ArrowRight) {
            self.step(1, days_shown);
        } else {
            for (key, view) in [(Key::D, View::Day), (Key::W, View::Week), (Key::M, View::Month)] {
                if pressed(key) {
                    self.config.view = view;
                    self.config_changed(ctx);
                    break;
                }
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if !self.started {
            fit_to_screen(ctx);
            self.start(ctx);
        }
        self.handle_reports(ctx);
        self.refresh_upcoming();
        self.handle_wishes(ctx);
        self.window_events(ctx);
        self.remind();
        self.update_tray();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let palette = Palette::of(&ctx);
        let days = self.days_shown(ui.available_width());
        self.keys(&ctx, days.len());
        self.entry.parse(self.local_now(), self.lang);

        header::show(self, ui, palette, &days);
        if self.settings.open {
            settings::show(self, ui, palette);
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(palette.background)).show(
            ui,
            |ui| {
                if self.config.calendars.is_empty()
                    && !self.store.has_local()
                    && !self.settings.open
                {
                    settings::welcome(self, ui, palette);
                } else if self.config.view == View::Month {
                    month::show(self, ui, palette);
                } else {
                    calendar::show(self, ui, palette, &days);
                }
            },
        );
        details::show(self, &ctx, palette);
        self.show_toast(&ctx, palette);
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
}

impl App {
    /// The days on screen. A narrow window shows fewer rather than squeezing seven in.
    fn days_shown(&self, width: f32) -> Vec<NaiveDate> {
        let width = if self.settings.open { width - settings::WIDTH } else { width };
        let count = match self.config.view {
            View::Day => 1,
            _ if width < 430.0 => 1,
            _ if width < 720.0 => 3,
            _ => 7,
        };
        let first = if count == 7 { self.week_start(self.day) } else { self.day };
        (0..count).map(|i| first + Duration::days(i)).collect()
    }

    fn show_toast(&mut self, ctx: &egui::Context, palette: Palette) {
        let Some(toast) = &self.toast else { return };
        let now = Instant::now();
        if now >= toast.until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(toast.until - now);
        let mut undo = false;
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -22.0])
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(palette.text)
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.spacing_mut().interact_size.y = 18.0;
                        ui.spacing_mut().item_spacing.x = 18.0;
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&toast.text)
                                    .color(palette.background)
                                    .font(theme::medium(13.0)),
                            );
                            if toast.undo.is_some() {
                                let label = egui::RichText::new(self.text.undo)
                                    .color(theme::mix(palette.background, palette.accent, 0.55))
                                    .font(theme::semibold(13.0));
                                undo = ui
                                    .add(egui::Label::new(label).sense(egui::Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked();
                            }
                        });
                    });
            });
        if undo
            && let Some(Toast { undo: Some(file), .. }) = self.toast.take()
            && self.store.restore_local(&file).is_err()
        {
            self.say(self.text.could_not_save);
        }
    }
}

/// Shrinks the window if the screen is smaller than it, as on many laptops.
fn fit_to_screen(ctx: &egui::Context) {
    let (monitor, window) =
        ctx.input(|i| (i.viewport().monitor_size, i.viewport().inner_rect.map(|r| r.size())));
    let (Some(monitor), Some(window)) = (monitor, window) else { return };
    if let Some(size) = fitting(monitor, window) {
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        let corner = (monitor - size - TASKBAR_AND_TITLE).max(egui::Vec2::ZERO) / 2.0;
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(corner.to_pos2()));
    }
}

const TASKBAR_AND_TITLE: egui::Vec2 = egui::vec2(16.0, 96.0);

/// The size to change to, or `None` if the window fits.
fn fitting(monitor: egui::Vec2, window: egui::Vec2) -> Option<egui::Vec2> {
    // Some systems report no size at all.
    let known = monitor.x > 0.0 && monitor.y > 0.0;
    let size = window.min(monitor - TASKBAR_AND_TITLE).max(egui::vec2(360.0, 420.0));
    (known && size != window).then_some(size)
}

/// On a Mac the whole app is hidden, as with Command-H. The system then brings it back
/// when the user picks it in the Dock or in Spotlight.
#[cfg(target_os = "macos")]
fn hide_window(_: &egui::Context) {
    if let Some(main_thread) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(main_thread).hide(None);
    }
}

#[cfg(not(target_os = "macos"))]
fn hide_window(ctx: &egui::Context) {
    // Wayland cannot hide a window, only minimize it.
    ctx.send_viewport_cmd(if crate::wayland() {
        ViewportCommand::Minimized(true)
    } else {
        ViewportCommand::Visible(false)
    });
}

/// The part of an address that is safe to show.
fn host(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or_default().to_string()
}

fn shorten(text: &str, longest: usize) -> String {
    if text.chars().count() <= longest {
        return text.to_string();
    }
    let cut: String = text.chars().take(longest - 1).collect();
    format!("{}…", cut.trim_end())
}

/// A button with the weight it deserves.
fn button(ui: &mut egui::Ui, palette: Palette, label: &str, primary: bool) -> egui::Response {
    let (fill, color) =
        if primary { (palette.accent, palette.on_accent) } else { (palette.panel, palette.text) };
    let text = egui::RichText::new(label).color(color).font(theme::medium(13.0));
    ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(if primary { egui::Stroke::NONE } else { egui::Stroke::new(1.0, palette.line) })
            .corner_radius(8),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_address_is_never_shown() {
        let url = "https://calendar.google.com/calendar/ical/me/private-abc123/basic.ics";
        assert_eq!(host(url), "calendar.google.com");
    }

    #[test]
    fn the_window_fits_small_screens() {
        use egui::{Vec2, vec2};
        let window = vec2(1120.0, 760.0);
        assert_eq!(fitting(vec2(1920.0, 1080.0), window), None);
        assert_eq!(fitting(vec2(1366.0, 768.0), window), Some(vec2(1120.0, 672.0)));
        assert_eq!(fitting(vec2(1024.0, 768.0), window), Some(vec2(1008.0, 672.0)));
        assert_eq!(fitting(Vec2::ZERO, window), None);
    }

    #[test]
    fn long_titles_fit_the_menu_bar() {
        assert_eq!(shorten("Kısa", 24), "Kısa");
        assert_eq!(shorten("Çok uzun bir toplantı başlığı", 10), "Çok uzun…");
    }
}
