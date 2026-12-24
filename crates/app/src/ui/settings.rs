//! Settings, and the first thing a new user sees.

use eframe::egui::{self, RichText, Sense, Ui, vec2};
use nextup_core::lang::Lang;

use super::theme::{CALENDAR_COLORS, Palette, medium, semibold};
use super::{App, button, text};
use crate::config::{SaveTo, Source, Theme, new_id};
use crate::store::LOCAL_COLOR;
use crate::sync::address;
use crate::{demo, system};

pub const WIDTH: f32 = 340.0;

#[derive(Default)]
pub struct State {
    pub open: bool,
    address: String,
    problem: Option<&'static str>,
    /// Asked once whether to remove this calendar.
    removing: Option<String>,
}

pub fn show(app: &mut App, ui: &mut Ui, palette: Palette) {
    egui::Panel::right("settings")
        .exact_size(WIDTH)
        .resizable(false)
        .frame(egui::Frame::new().fill(palette.background).inner_margin(egui::Margin {
            left: 18,
            right: 6,
            top: 4,
            bottom: 0,
        }))
        .show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.set_width(WIDTH - 40.0);
                calendars(app, ui, palette);
                ui.add_space(14.0);
                preferences(app, ui, palette);
                ui.add_space(20.0);
            });
        });
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(semibold(14.5)));
}

fn calendars(app: &mut App, ui: &mut Ui, palette: Palette) {
    ui.horizontal(|ui| {
        heading(ui, app.text.calendars);
        let state = if app.syncing {
            app.text.syncing.to_string()
        } else if let Some(at) = app.synced {
            (app.text.updated)(&app.clock(at))
        } else {
            String::new()
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !app.config.calendars.is_empty()
                && !app.demo
                && button(ui, palette, app.text.sync_now, false).clicked()
            {
                app.sync_now();
            }
            ui.label(RichText::new(state).size(12.0).color(palette.muted));
        });
    });

    let mut changed = false;
    let mut remove = None;
    for index in 0..app.config.calendars.len() {
        let source = &mut app.config.calendars[index];
        let id = source.id.clone();
        ui.horizontal(|ui| {
            if swatch(ui, palette, source.color, source.hidden, &source.name).clicked() {
                source.hidden = !source.hidden;
                changed = true;
            }
            let name = if source.name.is_empty() { "…" } else { &source.name };
            let color = if source.hidden { palette.faint } else { palette.text };
            ui.add(egui::Label::new(RichText::new(name).color(color)).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let sure = app.settings.removing.as_deref() == Some(&id);
                let label = if sure { app.text.really_remove } else { app.text.remove };
                let color = if sure { palette.accent } else { palette.muted };
                let label = RichText::new(label).size(12.0).color(color);
                if ui.add(egui::Button::new(label).frame(false)).clicked() {
                    if sure {
                        remove = Some(id.clone());
                    } else {
                        app.settings.removing = Some(id.clone());
                    }
                }
            });
        });
        if let Some(problem) = app.problems.get(&id) {
            note(ui, text::problem(app.lang, *problem), palette.warning);
        }
    }
    if app.store.has_local() {
        ui.horizontal(|ui| {
            let hidden = app.config.local_hidden;
            if swatch(ui, palette, LOCAL_COLOR, hidden, app.text.this_computer).clicked() {
                app.config.local_hidden = !hidden;
                changed = true;
            }
            let color = if hidden { palette.faint } else { palette.text };
            ui.label(RichText::new(app.text.this_computer).color(color));
        });
    }
    if let Some(id) = remove {
        app.config.calendars.retain(|c| c.id != id);
        app.problems.remove(&id);
        app.store.forget(&id);
        app.settings.removing = None;
        app.sources_changed();
        changed = true;
    }
    if changed {
        let ctx = ui.ctx().clone();
        app.config_changed(&ctx);
    }

    ui.add_space(8.0);
    if app.demo {
        note(ui, app.text.demo_note, palette.muted);
        if button(ui, palette, app.text.leave_demo, true).clicked() {
            leave_demo(app, ui.ctx());
        }
        return;
    }
    ui.label(RichText::new(app.text.add_calendar).font(medium(13.0)));
    steps(app, ui, palette);
    address_field(app, ui, palette, ui.available_width());
}

fn steps(app: &App, ui: &mut Ui, palette: Palette) {
    for (i, step) in app.text.how_to.iter().enumerate() {
        ui.horizontal_top(|ui| {
            let number = RichText::new(format!("{}.", i + 1)).size(12.5).color(palette.muted);
            ui.add_sized([14.0, 0.0], egui::Label::new(number));
            ui.add(egui::Label::new(RichText::new(*step).size(12.5).color(palette.muted)).wrap());
        });
    }
}

fn address_field(app: &mut App, ui: &mut Ui, palette: Palette, width: f32) {
    let response = ui.add(
        egui::TextEdit::singleline(&mut app.settings.address)
            .hint_text(RichText::new(app.text.address_hint).color(palette.faint))
            .background_color(palette.panel)
            .margin(egui::Margin::symmetric(10, 8))
            .desired_width(width),
    );
    if response.changed() {
        app.settings.problem = None;
    }
    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if let Some(problem) = app.settings.problem {
        note(ui, problem, palette.warning);
    }
    ui.horizontal_wrapped(|ui| {
        if button(ui, palette, app.text.add, true).clicked() || enter {
            add(app, ui.ctx());
        }
        if button(ui, palette, app.text.open_google_settings, false).clicked() {
            app.browse(ui.ctx(), "https://calendar.google.com/calendar/r/settings");
        }
    });
    note(ui, app.text.other_calendars, palette.faint);
}

fn note(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).wrap());
}

fn add(app: &mut App, ctx: &egui::Context) {
    let Some(url) = address(&app.settings.address) else {
        app.settings.problem = Some(text::problem(app.lang, crate::sync::Problem::BadAddress));
        return;
    };
    // The easiest link to find is the wrong one.
    if url.contains("calendar.google.com/") && !url.contains("/ical/") {
        app.settings.problem = Some(app.text.not_the_secret_address);
        return;
    }
    if !app.config.calendars.iter().any(|c| c.url == url) {
        let used = |color: usize| app.config.calendars.iter().any(|c| c.color == color);
        let free = (0..CALENDAR_COLORS).find(|c| *c != LOCAL_COLOR && !used(*c)).unwrap_or(0);
        app.config.calendars.push(Source {
            id: new_id(),
            // The calendar says its name once it has been read.
            name: String::new(),
            url,
            color: free,
            hidden: false,
        });
        app.config_changed(ctx);
        app.sources_changed();
    }
    app.settings.address.clear();
    app.settings.problem = None;
}

/// A dot in the calendar's color, filled while the calendar is shown.
fn swatch(ui: &mut Ui, palette: Palette, color: usize, hidden: bool, name: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(18.0, 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, !hidden, name));
    let color = palette.calendar(color);
    if hidden {
        ui.painter().circle_stroke(rect.center(), 5.5, egui::Stroke::new(1.6, color));
    } else {
        ui.painter().circle_filled(rect.center(), 6.3, color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A row of choices. Returns the one that was clicked.
fn choose<T: Copy + PartialEq>(
    ui: &mut Ui,
    palette: Palette,
    label: &str,
    current: T,
    options: &[(T, &str)],
) -> Option<T> {
    ui.add_space(4.0);
    ui.label(RichText::new(label).font(medium(13.0)));
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (value, name) in options {
            let selected = *value == current;
            let (fill, color, line) = if selected {
                (palette.text, palette.background, palette.text)
            } else {
                (palette.background, palette.text, palette.line)
            };
            let button = egui::Button::new(RichText::new(*name).color(color).font(medium(12.5)))
                .fill(fill)
                .stroke(egui::Stroke::new(1.0, line))
                .corner_radius(8);
            if ui.add(button).clicked() && !selected {
                picked = Some(*value);
            }
        }
    });
    picked
}

fn preferences(app: &mut App, ui: &mut Ui, palette: Palette) {
    let t = app.text;
    heading(ui, t.settings);
    let mut changed = false;
    let mut set = |yes: bool| changed |= yes;

    let google = if app.lang == Lang::Tr { "Google Takvim" } else { "Google Calendar" };
    let places = [(SaveTo::Google, google), (SaveTo::Local, t.this_computer)];
    if let Some(to) = choose(ui, palette, t.new_events, app.config.save_to(), &places) {
        app.config.save_to = Some(to);
        set(true);
    }

    let names: Vec<String> = [1, 5, 10, 15].map(|n| (t.minutes_before)(n)).into();
    let mut leads: Vec<(Option<i64>, &str)> = vec![(None, t.off)];
    leads.extend([1, 5, 10, 15].iter().zip(&names).map(|(n, name)| (Some(*n), name.as_str())));
    if let Some(minutes) = choose(ui, palette, t.reminder, app.config.remind, &leads) {
        app.config.remind = minutes;
        set(true);
    }

    let languages = [(None, t.automatic), (Some(Lang::Tr), "Türkçe"), (Some(Lang::En), "English")];
    if let Some(lang) = choose(ui, palette, t.language, app.config.lang, &languages) {
        app.config.lang = lang;
        set(true);
    }

    let themes = [(Theme::System, t.automatic), (Theme::Light, t.light), (Theme::Dark, t.dark)];
    if let Some(theme) = choose(ui, palette, t.appearance, app.config.theme, &themes) {
        app.config.theme = theme;
        set(true);
    }

    let starts = [(false, t.monday), (true, t.sunday)];
    if let Some(sunday) = choose(ui, palette, t.week_starts, app.config.week_starts_sunday, &starts)
    {
        app.config.week_starts_sunday = sunday;
        set(true);
    }

    if !app.demo {
        ui.add_space(4.0);
        ui.label(RichText::new(t.shortcut).font(medium(13.0)));
        match &mut app.shortcut {
            Some(shortcut) if shortcut.supported() => {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut app.config.shortcut)
                        .background_color(palette.panel)
                        .margin(egui::Margin::symmetric(10, 7))
                        .desired_width(170.0),
                );
                if response.lost_focus() {
                    shortcut.set(&app.config.shortcut);
                    set(true);
                }
                if shortcut.failed {
                    note(ui, t.shortcut_failed, palette.warning);
                }
            }
            _ => note(ui, t.shortcut_wayland, palette.muted),
        }

        ui.add_space(4.0);
        let mut on = app.config.open_at_login;
        if ui.checkbox(&mut on, t.open_at_login).changed() {
            match system::autostart::set(on) {
                Ok(()) => {
                    app.config.open_at_login = on;
                    set(true);
                }
                Err(message) => app.say(message),
            }
        }
    }
    if changed {
        let ctx = ui.ctx().clone();
        app.config_changed(&ctx);
    }
}

pub fn welcome(app: &mut App, ui: &mut Ui, palette: Palette) {
    let full = ui.available_rect_before_wrap();
    let width = 460.0_f32.min(full.width() - 40.0);
    let left = (full.width() - width) / 2.0;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.add_space(((full.height() - 420.0) / 2.5).max(16.0));
        ui.horizontal_top(|ui| {
            ui.add_space(left);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.label(RichText::new(app.text.welcome).font(semibold(26.0)));
                let more = RichText::new(app.text.welcome_more).color(palette.muted).size(14.0);
                ui.add(egui::Label::new(more).wrap());
                ui.add_space(12.0);
                steps(app, ui, palette);
                ui.add_space(6.0);
                address_field(app, ui, palette, width - 20.0);
                ui.add_space(10.0);
                let label = RichText::new(app.text.look_around).color(palette.accent);
                let link = ui.add(egui::Label::new(label).sense(Sense::click()));
                if link.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    enter_demo(app);
                }
            });
        });
    });
}

fn enter_demo(app: &mut App) {
    app.demo = true;
    let now = demo::now(&app.zone);
    demo::fill(&mut app.store, &mut app.config, now, app.lang);
    app.settings.open = true;
    app.go_to_today();
}

fn leave_demo(app: &mut App, ctx: &egui::Context) {
    for source in std::mem::take(&mut app.config.calendars) {
        app.store.forget(&source.id);
    }
    app.store.pretend(false);
    // What was changed while looking around stays; nothing of the demo does.
    app.demo = false;
    app.settings.open = false;
    app.selected = None;
    app.config_changed(ctx);
    if app.shortcut.is_none() {
        // Started with `--demo`, which leaves the tray and the rest out.
        app.start(ctx);
    }
}
