//! The bar on top: where we are, what is next, and the line for new events.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{
    self, Align, Align2, CursorIcon, Layout, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use nextup_core::next::Phase;

use super::theme::{Palette, medium, mix, regular, semibold};
use super::{App, SOON, button, entry};
use crate::config::View;

pub fn show(app: &mut App, ui: &mut Ui, palette: Palette, days: &[NaiveDate]) {
    egui::Panel::top("header")
        .frame(egui::Frame::new().fill(palette.background).inner_margin(egui::Margin {
            left: 18,
            right: 18,
            top: 12,
            bottom: 10,
        }))
        .show_separator_line(false)
        .show(ui, |ui| {
            let narrow = ui.available_width() < 700.0;
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                navigation(app, ui, palette, days);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    controls(app, ui, palette);
                    if !narrow {
                        ui.add_space(8.0);
                        let width = (ui.available_width() - 40.0).clamp(160.0, 440.0);
                        entry::show(app, ui, palette, width);
                    }
                });
            });
            if narrow {
                ui.add_space(4.0);
                let width = ui.available_width();
                entry::show(app, ui, palette, width);
            }
            ui.add_space(4.0);
            next_up(app, ui, palette);
        });
}

fn navigation(app: &mut App, ui: &mut Ui, palette: Palette, days: &[NaiveDate]) {
    // The month most of the visible days belong to.
    let middle = if app.config.view == View::Month { app.day } else { days[days.len() / 2] };
    let title = format!("{} {}", app.lang.month(middle.month()), middle.year());
    ui.add(egui::Label::new(egui::RichText::new(title).font(semibold(20.0))).selectable(false));
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.x = 2.0;
    if icon(ui, palette, "previous", |p, r, s| chevron(p, r, s, -1.0)).clicked() {
        app.step(-1, days.len());
    }
    if icon(ui, palette, "following", |p, r, s| chevron(p, r, s, 1.0)).clicked() {
        app.step(1, days.len());
    }
    ui.add_space(4.0);
    if button(ui, palette, app.text.today, false).clicked() {
        app.go_to_today();
    }
}

fn controls(app: &mut App, ui: &mut Ui, palette: Palette) {
    let response = icon(ui, palette, app.text.settings, sliders);
    if !app.problems.is_empty() {
        // Something in the settings needs attention.
        let at = response.rect.right_top() + vec2(-7.0, 7.0);
        ui.painter().circle_filled(at, 4.0, palette.warning);
    }
    if response.on_hover_text(app.text.settings).clicked() {
        app.settings.open = !app.settings.open;
    }
    ui.add_space(2.0);

    let views =
        [(View::Day, app.text.day), (View::Week, app.text.week), (View::Month, app.text.month)];
    egui::Frame::new().fill(palette.panel).corner_radius(8).inner_margin(3).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (view, label) in views.into_iter().rev() {
            let selected = app.config.view == view;
            let galley = ui.painter().layout_no_wrap(label.into(), medium(12.5), palette.text);
            let size = vec2(galley.size().x + 20.0, 26.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label)
            });
            if selected {
                ui.painter().rect_filled(rect, 6.0, palette.background);
                ui.painter().rect_stroke(
                    rect,
                    6.0,
                    Stroke::new(1.0, palette.line),
                    egui::StrokeKind::Inside,
                );
            }
            let color = if selected || response.hovered() { palette.text } else { palette.muted };
            let at = rect.center() - galley.size() / 2.0;
            ui.painter().galley_with_override_text_color(at, galley, color);
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                app.config.view = view;
                let ctx = ui.ctx().clone();
                app.config_changed(&ctx);
            }
        }
    });
}

/// The reason to have this window open.
fn next_up(app: &mut App, ui: &mut Ui, palette: Palette) {
    if app.config.calendars.is_empty() && !app.store.has_local() {
        return;
    }
    let found = app.focus().map(|(item, phase)| (item.clone(), phase));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let Some((item, phase)) = found else {
        painter.rect_filled(rect, 10.0, palette.panel);
        painter.text(
            rect.left_center() + vec2(16.0, 0.0),
            Align2::LEFT_CENTER,
            app.text.nothing_next_long,
            regular(13.5),
            palette.muted,
        );
        return;
    };

    let (fill, ink) = palette.event(item.color);
    painter.rect_filled(rect, 10.0, fill);
    let mut right = rect.right() - 8.0;
    if let Some(url) = &item.event.join_url {
        let label = app.join_label(url);
        let size = ui.painter().layout_no_wrap(label.clone(), medium(13.0), ink).size();
        let place = Rect::from_min_max(
            pos2(right - size.x - 28.0, rect.center().y - 15.0),
            pos2(right, rect.center().y + 15.0),
        );
        let mut inner = ui.new_child(
            egui::UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center)),
        );
        if button(&mut inner, palette, &label, true).clicked() {
            app.browse(ui.ctx(), url);
        }
        right = place.left() - 12.0;
    }

    let text = painter.with_clip_rect(Rect::from_min_max(rect.min, pos2(right, rect.bottom())));
    let center = rect.center().y;
    let mut x = rect.left() + 18.0;
    text.circle_filled(pos2(x, center), 4.5, palette.calendar(item.color));
    x += 14.0;
    let when = match phase {
        // The hours come right after it.
        Phase::Upcoming(minutes) if minutes >= SOON => {
            let day = item.event.start.with_timezone(&app.zone).date_naive();
            app.lang.day(day, app.today())
        }
        _ => app.when(&item.event, phase),
    };
    let when = text.layout_no_wrap(when, semibold(13.5), ink);
    let times = format!("{} – {}", app.clock(item.event.start), app.clock(item.event.end));
    let times = text.layout_no_wrap(times, regular(13.0), ink);
    // The time matters most, so the title is what gets shortened.
    let room = right - x - when.size().x - times.size().x - 40.0;
    let title = one_row(&text, app.title(&item.event), room.max(60.0), semibold(13.5), ink);
    for (galley, gap) in [(title, 14.0), (when, 14.0), (times, 0.0)] {
        let size = galley.size();
        text.galley(pos2(x, center - size.y / 2.0), galley, ink);
        x += size.x + gap;
    }
}

/// Lays out text on one line, with an ellipsis if it does not fit.
pub fn one_row(
    painter: &egui::Painter,
    text: &str,
    width: f32,
    font: egui::FontId,
    color: egui::Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.replace('\n', " "), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    painter.fonts_mut(|f| f.layout_job(job))
}

/// Breaks text between words only, into at most `most` lines. `None` if a word is wider
/// than the space.
pub fn lines(
    painter: &egui::Painter,
    text: &str,
    width: f32,
    most: usize,
    font: &egui::FontId,
    color: egui::Color32,
) -> Option<Vec<std::sync::Arc<egui::Galley>>> {
    let measure = |text: &str| painter.layout_no_wrap(text.into(), font.clone(), color).size().x;
    let mut rows: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if measure(word) > width {
            return None;
        }
        let full = rows.len() == most;
        match rows.last_mut() {
            // On the last line everything is added, and shortened when it is drawn.
            Some(row) if full || measure(&format!("{row} {word}")) <= width => {
                row.push(' ');
                row.push_str(word);
            }
            _ => rows.push(word.into()),
        }
    }
    Some(rows.iter().map(|row| one_row(painter, row, width, font.clone(), color)).collect())
}

// ---------------------------------------------------------------- icons

fn icon(
    ui: &mut Ui,
    palette: Palette,
    name: &str,
    draw: impl Fn(&egui::Painter, Rect, Stroke),
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 7.0, palette.hover);
    }
    draw(ui.painter(), rect, Stroke::new(1.6, mix(palette.muted, palette.text, 0.4)));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn chevron(painter: &egui::Painter, rect: Rect, stroke: Stroke, direction: f32) {
    let c = rect.center();
    let points = [
        c + vec2(-2.5 * direction, -5.0),
        c + vec2(2.5 * direction, 0.0),
        c + vec2(-2.5 * direction, 5.0),
    ];
    painter.add(egui::Shape::line(points.to_vec(), stroke));
}

fn sliders(painter: &egui::Painter, rect: Rect, stroke: Stroke) {
    let c = rect.center();
    for (y, knob) in [(-4.5, 3.0), (4.5, -3.0)] {
        let (left, right) = (c.x - 7.5, c.x + 7.5);
        let y = c.y + y;
        painter.hline(left..=c.x + knob - 2.6, y, stroke);
        painter.hline(c.x + knob + 2.6..=right, y, stroke);
        painter.circle_stroke(pos2(c.x + knob, y), 2.6, stroke);
    }
}
