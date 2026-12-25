//! The line where events are typed, and the preview of what was understood.

use chrono::{Datelike, Duration, NaiveDateTime};
use eframe::egui::{self, Key, Modifiers, Pos2, Rect, TextFormat, text::LayoutJob};
use nextup_core::google;
use nextup_core::lang::Lang;
use nextup_core::quick::{Options, Parsed, parse};

use super::header::one_row;
use super::theme::{Palette, medium, mix, regular, semibold};
use super::{App, Undo, button};
use crate::config::{SaveTo, month_first};

#[derive(Default)]
pub struct Entry {
    pub text: String,
    /// Put the cursor here on the next frame.
    pub focus: bool,
    pub parsed: Option<Parsed>,
    /// What `parsed` was made from.
    key: (String, i64, Lang),
    /// The view follows a new date once, then leaves the user alone.
    followed: Option<chrono::NaiveDate>,
}

impl Entry {
    pub fn clear(&mut self) {
        *self = Entry::default();
    }

    pub fn parse(&mut self, now: NaiveDateTime, lang: Lang) {
        let key = (self.text.clone(), now.and_utc().timestamp().div_euclid(60), lang);
        if key == self.key {
            return;
        }
        self.parsed = (!self.text.trim().is_empty()).then(|| {
            parse(
                &self.text,
                now,
                Options { lang, month_first: month_first(), ..Options::default() },
            )
        });
        self.key = key;
    }

    /// Starts an event at a place picked in the calendar.
    pub fn prefill(&mut self, lang: Lang, from: NaiveDateTime, to: Option<NaiveDateTime>) {
        let date = format!("{} {}", from.day(), lang.month(from.month()));
        let time = match to {
            Some(to) => format!("{}-{}", from.format("%H:%M"), to.format("%H:%M")),
            None => from.format("%H:%M").to_string(),
        };
        self.text = format!("{date} {time} ");
        self.focus = true;
        self.followed = Some(from.date());
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui, palette: Palette, width: f32) {
    let spans = app.entry.parsed.as_ref().map(|p| p.spans.clone()).unwrap_or_default();
    // Marks the words that were understood as time, while typing.
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _: f32| {
        let text = text.as_str();
        let mut job = LayoutJob::default();
        let plain = TextFormat::simple(regular(13.5), palette.text);
        let mut marked = TextFormat::simple(medium(13.5), palette.accent);
        marked.background = mix(palette.panel, palette.accent, 0.13);
        marked.expand_bg = 2.0;
        let mut at = 0;
        for span in &spans {
            // The spans belong to the text of the last frame.
            if span.start < at || text.get(span.clone()).is_none() {
                break;
            }
            job.append(&text[at..span.start], 0.0, plain.clone());
            job.append(&text[span.clone()], 0.0, marked.clone());
            at = span.end;
        }
        job.append(text.get(at..).unwrap_or_default(), 0.0, plain);
        ui.fonts_mut(|f| f.layout_job(job))
    };

    let id = egui::Id::unique("entry");
    let output = egui::TextEdit::singleline(&mut app.entry.text)
        .id(id)
        .hint_text(egui::RichText::new(app.text.hint).color(palette.faint))
        .desired_width(width)
        .margin(egui::Margin::symmetric(12, 8))
        .background_color(palette.panel)
        .char_limit(400)
        .layouter(&mut layouter)
        .show(ui);
    let response = &output.response.response;
    if app.entry.focus {
        app.entry.focus = false;
        response.request_focus();
        // After what is there already, ready for the title.
        let mut state = output.state;
        let end = egui::text::CCursor::new(app.entry.text.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), id);
    }

    let shift = ui.input(|i| i.modifiers.shift);
    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let rect = response.rect;
    if ui.memory(|m| m.has_focus(id)) {
        // Escape is handled with the other keys; the field only needs to let go of it.
        ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));
    }

    let Some(parsed) = app.entry.parsed.clone() else { return };
    let mut save = None;
    if enter {
        let [normal, other] = places(app);
        save = Some(if shift { other } else { normal });
    }
    follow(app, &parsed);
    if let Some(clicked) = preview(app, ui.ctx(), palette, &parsed, rect) {
        save = Some(clicked);
    }
    if let Some(to) = save {
        if parsed.title.is_empty() {
            // Keep typing: there is a time but no name yet.
            app.entry.focus = true;
        } else {
            submit(app, ui.ctx(), &parsed, to);
        }
    }
}

/// Where Enter puts the event, and where Shift+Enter does.
fn places(app: &App) -> [SaveTo; 2] {
    let normal = app.config.save_to();
    let other = if normal == SaveTo::Local { app.config.google() } else { SaveTo::Local };
    [normal, other]
}

/// Turns to the day being typed about, so the event can be seen in its place.
fn follow(app: &mut App, parsed: &Parsed) {
    let date = parsed.start.date();
    let hinted = !parsed.spans.is_empty();
    if !hinted || app.entry.followed == Some(date) {
        return;
    }
    app.entry.followed = Some(date);
    app.day = date;
    if !parsed.all_day {
        let hour = f32::from(chrono::Timelike::hour(&parsed.start) as u8);
        app.scroll_to = Some((hour - 3.0).max(0.0));
    }
}

fn preview(
    app: &App,
    ctx: &egui::Context,
    palette: Palette,
    parsed: &Parsed,
    field: Rect,
) -> Option<SaveTo> {
    let mut chosen = None;
    egui::Area::new(egui::Id::unique("preview"))
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::new(field.left(), field.bottom() + 6.0))
        .constrain(true)
        .show(ctx, |ui| {
            frame(palette).show(ui, |ui| {
                ui.set_width(field.width().clamp(250.0, 420.0) - 28.0);
                let named = !parsed.title.is_empty();
                let title = if named { &parsed.title } else { app.text.untitled };
                let color = if named { palette.text } else { palette.faint };
                ui.label(egui::RichText::new(title).font(semibold(15.0)).color(color));
                ui.label(egui::RichText::new(describe(app, parsed)).color(palette.muted));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for (i, to) in places(app).into_iter().enumerate() {
                        let label = match &to {
                            SaveTo::Google => app.text.add_google.to_string(),
                            SaveTo::Local => app.text.add_local.to_string(),
                            SaveTo::Calendar(id) => match app.config.source(id) {
                                // The main calendar goes by the owner's address.
                                Some(c) if !c.google.as_ref().is_some_and(|g| g.primary) => {
                                    (app.text.add_to)(&super::shorten(&c.name, 24))
                                }
                                _ => app.text.add_google.to_string(),
                            },
                        };
                        let response = button(ui, palette, &label, i == 0)
                            .on_hover_text(if i == 0 { "Enter" } else { "Shift+Enter" });
                        if response.clicked() {
                            chosen = Some(to);
                        }
                    }
                });
            });
        });
    chosen
}

/// "Tomorrow, 15:00 – 16:00 · Kadıköy · Repeats"
fn describe(app: &App, parsed: &Parsed) -> String {
    let today = app.today();
    let day = parsed.start.date();
    let mut out = app.lang.day(day, today);
    if (day - today).num_days() < 2 {
        out += &format!(" ({})", app.lang.date(day));
    }
    if parsed.all_day {
        let last = parsed.end.date() - Duration::days(1);
        if last > day {
            out += &format!(" – {}", app.lang.date(last));
        }
        out += &format!(" · {}", app.text.all_day.to_lowercase());
    } else {
        out += &format!(", {} – {}", parsed.start.format("%H:%M"), parsed.end.format("%H:%M"));
    }
    if !parsed.location.is_empty() {
        out += &format!(" · {}", parsed.location);
    }
    if parsed.rrule.is_some() {
        out += &format!(" · {}", app.text.repeats.to_lowercase());
    }
    out
}

fn submit(app: &mut App, ctx: &egui::Context, parsed: &Parsed, to: SaveTo) {
    match to {
        SaveTo::Google => {
            if app.browse(ctx, &google::create_url(parsed, app.zone)) {
                app.expecting = true;
                app.say(app.text.confirm_in_browser);
            }
        }
        SaveTo::Calendar(source) => {
            let typed = app.entry.text.clone();
            app.add_event(&source, parsed, &typed);
        }
        SaveTo::Local => {
            let Ok(before) = app.store.add_local(parsed) else {
                // The text stays, so nothing typed is lost.
                app.say(app.text.could_not_save);
                return;
            };
            app.offer_undo(app.text.saved, Undo::File(before));
        }
    }
    app.entry.clear();
}

pub fn frame(palette: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.background)
        .stroke(egui::Stroke::new(1.0, palette.line))
        .corner_radius(12)
        .inner_margin(14)
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 24,
            spread: 0,
            color: egui::Color32::from_black_alpha(if palette.dark { 110 } else { 34 }),
        })
}

/// The outline of the event being typed, drawn in the calendar.
pub fn ghost(painter: &egui::Painter, palette: Palette, rect: Rect, title: &str) {
    painter.rect(
        rect,
        6.0,
        mix(palette.background, palette.accent, 0.12),
        egui::Stroke::new(1.5, palette.accent),
        egui::StrokeKind::Inside,
    );
    let galley = one_row(painter, title, rect.width() - 14.0, semibold(12.0), palette.text);
    // Centered while there is one line, at the top like other events otherwise.
    let y = if rect.height() < 34.0 { (rect.height() - galley.size().y) / 2.0 } else { 5.0 };
    painter.galley(rect.min + egui::vec2(9.0, y), galley, palette.text);
}
