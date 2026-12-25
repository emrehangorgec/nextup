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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;
use eframe::egui::{self, ViewportCommand};
use nextup_core::edit::Edit;
use nextup_core::lang::Lang;
use nextup_core::next::{Phase, due, focus};
use nextup_core::quick::Parsed;
use nextup_core::{Occurrence, join, tz};

use crate::config::{Config, LOCAL, Theme, View};
use crate::google::auth::{self, Keys, SignIn};
use crate::google::{Change, Target};
use crate::store::{Item, Pending, Store};
use crate::sync::{self, Command, Problem, Report};
use crate::system::shortcut::Shortcut;
use crate::system::tray::{self, Action, Tray};
use crate::system::{instance, notify};
use text::{Text, problem as sync_problem};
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

    /// Whether this copy of nextup can offer signing in.
    can_sign_in: bool,
    /// Waiting for the browser. Setting it to true gives up.
    signing_in: Option<Arc<AtomicBool>>,
    /// The number of the next change.
    ticket: u64,
    /// What was typed for events that are on their way, in case they do not arrive.
    typed: HashMap<u64, String>,
    /// A deleted event, while it can still be brought back.
    deleting: Option<(u64, String, Change)>,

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
    undo: Option<Undo>,
}

enum Undo {
    /// The calendar on this computer as it was.
    File(String),
    /// Google has the change already, so this changes it back.
    Change { source: String, change: Change, pending: Box<Pending> },
    /// Not sent yet: `App::deleting`.
    Deleting,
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
            can_sign_in: Keys::find(&store.paths).is_some(),
            signing_in: None,
            ticket: 0,
            typed: HashMap::new(),
            deleting: None,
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
        self.toast(text.into(), 5, None);
    }

    fn toast(&mut self, text: String, seconds: u64, undo: Option<Undo>) {
        // The button that could bring it back is about to go.
        self.finish_deleting();
        let until = Instant::now() + std::time::Duration::from_secs(seconds);
        self.toast = Some(Toast { text, until, undo });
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

    fn offer_undo(&mut self, text: &str, undo: Undo) {
        self.toast(text.into(), 8, Some(undo));
    }

    // ------------------------------------------------------------ changing events

    /// Shows a change at once and sends it to Google. Returns its number.
    fn send(&mut self, source: &str, change: Change, pending: Pending) -> Option<u64> {
        let source = self.config.source(source)?.clone();
        self.ticket += 1;
        let ticket = self.ticket;
        self.store.expect(Pending { ticket, source: source.id.clone(), ..pending });
        let _ = self.commands.send(Command::Change { ticket, source, change: Box::new(change) });
        Some(ticket)
    }

    /// Adds an event to a calendar of a signed-in account.
    fn add_event(&mut self, source: &str, parsed: &Parsed, typed: &str) {
        let Ok(id) = auth::random() else { return self.say(self.text.refused) };
        let span = nextup_core::edit::Span {
            start: parsed.start,
            end: parsed.end,
            all_day: parsed.all_day,
        };
        let blank = Occurrence {
            uid: format!("{id}@google.com"),
            title: parsed.title.clone(),
            location: parsed.location.clone(),
            notes: String::new(),
            start: DateTime::UNIX_EPOCH,
            end: DateTime::UNIX_EPOCH,
            all_day: None,
            join_url: join::find([parsed.location.as_str()]),
            remote: None,
        };
        let shows = Edit { time: Some(span), ..Edit::default() }.apply(&blank, self.zone);
        let target = Target {
            id: id.clone(),
            series: parsed.rrule.is_some().then(|| id.clone()),
            start: shows.start,
            whole: true,
        };
        let undo = Undo::Change {
            source: source.to_string(),
            change: Change::Remove { target },
            pending: Box::new(Pending {
                hides: Some((shows.uid.clone(), shows.start)),
                whole: true,
                ..Pending::default()
            }),
        };
        let change = Change::Add { id, event: parsed.clone() };
        let pending = Pending { shows: Some(shows), ..Pending::default() };
        if let Some(ticket) = self.send(source, change, pending) {
            self.typed.insert(ticket, typed.to_string());
            self.offer_undo(self.text.saved, undo);
        }
    }

    /// Changes an event, on this date or on all of them.
    fn change_event(&mut self, item: &Item, edit: Edit, whole: bool, said: &str) {
        if edit.is_empty() {
            return;
        }
        if item.source == LOCAL {
            match self.store.change_local(&item.event, &edit) {
                Ok(before) => self.offer_undo(said, Undo::File(before)),
                Err(_) => self.say(self.text.could_not_save),
            }
            return;
        }
        let Some(target) = Target::of(&item.event, whole) else { return };
        let after = edit.apply(&item.event, self.zone);
        let back = Change::Edit {
            // The whole series is found by where it is, one date by where it was.
            target: Target {
                start: if whole { after.start } else { target.start },
                ..target.clone()
            },
            edit: edit.undo(&item.event, self.zone),
        };
        let here = |event: &Occurrence| Some((event.uid.clone(), event.start));
        let undo = Undo::Change {
            source: item.source.clone(),
            change: back,
            pending: Box::new(Pending {
                hides: here(&after),
                shows: Some(item.event.clone()),
                ..Pending::default()
            }),
        };
        let pending =
            Pending { hides: here(&item.event), shows: Some(after), ..Pending::default() };
        if self.send(&item.source, Change::Edit { target, edit }, pending).is_some() {
            self.offer_undo(said, undo);
        }
    }

    /// Deletes an event. Google is told once it is too late to undo, because an event
    /// that was deleted there comes back without its guests and its meeting link.
    fn delete_event(&mut self, item: &Item, whole: bool) {
        if item.source == LOCAL {
            match self.store.remove_local(&item.event.uid) {
                Ok(before) => self.offer_undo(self.text.deleted, Undo::File(before)),
                Err(_) => self.say(self.text.could_not_save),
            }
            return;
        }
        let Some(target) = Target::of(&item.event, whole) else { return };
        self.offer_undo(self.text.deleted, Undo::Deleting);
        self.ticket += 1;
        self.store.expect(Pending {
            ticket: self.ticket,
            source: item.source.clone(),
            hides: Some((item.event.uid.clone(), item.event.start)),
            whole,
            shows: None,
        });
        self.deleting = Some((self.ticket, item.source.clone(), Change::Remove { target }));
    }

    fn finish_deleting(&mut self) {
        let Some((ticket, source, change)) = self.deleting.take() else { return };
        match self.config.source(&source).cloned() {
            Some(source) => {
                let _ = self.commands.send(Command::Change {
                    ticket,
                    source,
                    change: Box::new(change),
                });
            }
            None => self.store.settle(ticket),
        }
    }

    fn undo(&mut self, undo: Undo) {
        match undo {
            Undo::File(file) => {
                if self.store.restore_local(&file).is_err() {
                    self.say(self.text.could_not_save);
                }
            }
            Undo::Change { source, change, pending } => {
                self.send(&source, change, *pending);
            }
            Undo::Deleting => {
                if let Some((ticket, ..)) = self.deleting.take() {
                    self.store.settle(ticket);
                }
            }
        }
    }

    /// Whether dragging may move this event. Not when others would get an email about
    /// every slip of the hand.
    fn can_drag(&self, item: &Item) -> bool {
        match &item.event.remote {
            Some(remote) => remote.editable && !remote.guests,
            None => item.source == LOCAL && !self.store.repeats(item),
        }
    }

    fn can_edit(&self, item: &Item) -> bool {
        item.source == LOCAL || item.event.remote.as_ref().is_some_and(|r| r.editable)
    }

    // ------------------------------------------------------------ accounts

    /// Opens Google's page. `account` is set when someone has to sign in again.
    fn sign_in(&mut self, ctx: &egui::Context, account: Option<&str>) {
        self.give_up_signing_in();
        let Some(keys) = Keys::find(&self.store.paths) else { return };
        let Ok(sign_in) = SignIn::new(&keys, account) else {
            return self.say(sync_problem(self.lang, Problem::Offline));
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.signing_in = Some(cancelled.clone());
        let url = sign_in.url.clone();
        let (commands, goodbye) = (self.commands.clone(), self.text.back_to_nextup);
        let _ = std::thread::Builder::new().name("sign-in".into()).spawn(move || {
            let answer = sign_in.wait(&cancelled, goodbye);
            if !cancelled.load(Ordering::Relaxed) {
                let _ = commands.send(Command::SignIn(answer));
            }
        });
        self.browse(ctx, &url);
    }

    fn give_up_signing_in(&mut self) {
        if let Some(cancelled) = self.signing_in.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
    }

    fn signed_in(
        &mut self,
        ctx: &egui::Context,
        result: Result<(String, Vec<nextup_core::google::Listed>), Option<Problem>>,
    ) {
        self.signing_in = None;
        match result {
            Ok((account, list)) => {
                self.problems.remove(&account);
                self.adopt(ctx, &account, &list);
                self.sources_changed();
                self.say((self.text.connected)(&account));
            }
            Err(Some(problem)) => self.say(sync_problem(self.lang, problem)),
            Err(None) => return,
        }
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    /// Follows the calendars of an account. Returns whether something was different.
    fn adopt(
        &mut self,
        ctx: &egui::Context,
        account: &str,
        list: &[nextup_core::google::Listed],
    ) -> bool {
        let (changed, gone) = self.config.adopt(account, list, theme::closest);
        for id in gone {
            self.store.forget(&id);
            self.problems.remove(&id);
        }
        if changed {
            self.config_changed(ctx);
        }
        changed
    }

    fn sign_out(&mut self, ctx: &egui::Context, account: &str) {
        self.finish_deleting();
        self.toast = None;
        let _ = self.commands.send(Command::SignOut(account.to_string()));
        self.problems.remove(account);
        self.adopt(ctx, account, &[]);
        self.sources_changed();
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
                Wish::Reload => {
                    self.store.load_local();
                    self.sync_now();
                }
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
                Report::SignedIn(result) => self.signed_in(ctx, result),
                Report::Calendars { account, list } => {
                    self.problems.remove(&account);
                    // Signed out while the answer was on its way.
                    let known = self.config.accounts().contains(&account);
                    if known && self.adopt(ctx, &account, &list) {
                        self.sources_changed();
                    }
                }
                Report::Changed { ticket, id, result } => {
                    self.store.settle(ticket);
                    let typed = self.typed.remove(&ticket);
                    match result {
                        Ok(calendar) if self.config.source(&id).is_some() => {
                            self.store.put(&id, calendar);
                        }
                        Ok(_) => {}
                        Err(problem) => {
                            if let Some(typed) = typed.filter(|_| self.entry.text.is_empty()) {
                                self.entry.text = typed;
                                self.entry.focus = true;
                            }
                            self.say(text::not_changed(self.lang, problem));
                        }
                    }
                }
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
            self.toast = None;
            self.finish_deleting();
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
        if self.toast.as_ref().is_some_and(|toast| Instant::now() >= toast.until) {
            self.toast = None;
            self.finish_deleting();
        }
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

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.give_up_signing_in();
        self.finish_deleting();
        // What is on its way should arrive.
        let until = Instant::now() + std::time::Duration::from_secs(5);
        while self.store.is_waiting()
            && let Ok(report) =
                self.reports.recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            if let Report::Changed { ticket, .. } = report {
                self.store.settle(ticket);
            }
        }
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
        ctx.request_repaint_after(toast.until.saturating_duration_since(Instant::now()));
        let mut undo = false;
        // Below the card of an event, so it never covers the buttons there.
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Middle)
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
        if undo && let Some(Toast { undo: Some(undo), .. }) = self.toast.take() {
            self.undo(undo);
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
