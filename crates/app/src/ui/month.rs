//! The month at a glance.

use chrono::{Datelike, Duration, NaiveDate};
use eframe::egui::{self, Align2, CursorIcon, Id, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::App;
use super::calendar::is_bar;
use super::details::Selected;
use super::header::one_row;
use super::theme::{Palette, medium, mix, regular, semibold};
use crate::config::View;

const LINE: f32 = 19.0;

pub fn show(app: &mut App, ui: &mut Ui, palette: Palette) {
    let month = app.day.month();
    let first = app.week_start(app.day.with_day(1).unwrap_or(app.day));
    let last_of_month = (1..=31).rev().find_map(|d| app.day.with_day(d)).unwrap_or(app.day);
    let weeks = ((last_of_month - first).num_days() / 7 + 1) as usize;
    let items = app.items(first, first + Duration::days(weeks as i64 * 7));

    let full = ui.available_rect_before_wrap().shrink2(vec2(12.0, 0.0));
    let width = full.width() / 7.0;
    let top = full.top() + 30.0;
    let height = (full.bottom() - top - 8.0) / weeks as f32;
    let today = app.today();
    let now = app.now();

    for i in 0..7 {
        let day = first + Duration::days(i);
        ui.painter().text(
            pos2(full.left() + width * (i as f32 + 0.5), full.top() + 14.0),
            Align2::CENTER_CENTER,
            app.lang.weekday_short(day.weekday()),
            medium(12.5),
            palette.muted,
        );
    }

    for cell in 0..weeks * 7 {
        let day: NaiveDate = first + Duration::days(cell as i64);
        let min = pos2(full.left() + width * (cell % 7) as f32, top + height * (cell / 7) as f32);
        let rect = Rect::from_min_size(min, vec2(width, height));
        let response = ui.interact(rect, Id::unique(("cell", cell)), Sense::click());
        let inside = day.month() == month;
        if !inside {
            ui.painter().rect_filled(rect, 0.0, mix(palette.background, palette.panel, 0.7));
        }
        ui.painter().rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, palette.faint_line),
            egui::StrokeKind::Middle,
        );

        let center = rect.left_top() + vec2(17.0, 16.0);
        let color = match (day == today, inside) {
            (true, _) => palette.on_accent,
            (_, true) => palette.text,
            _ => palette.faint,
        };
        if day == today {
            ui.painter().circle_filled(center, 11.5, palette.accent);
        }
        ui.painter().text(center, Align2::CENTER_CENTER, day.day(), semibold(12.5), color);

        let mut here: Vec<_> = items
            .iter()
            .filter(|item| {
                let (begin, end) = item.event.days(&app.zone);
                (begin..=end).contains(&day)
            })
            .collect();
        here.sort_by_key(|item| (!is_bar(item), item.event.start));
        let room = ((rect.height() - 32.0) / LINE).max(0.0) as usize;
        let shown = if here.len() > room { room.saturating_sub(1) } else { here.len() };
        for (row, item) in here.iter().take(shown).enumerate() {
            let y = rect.top() + 30.0 + row as f32 * LINE;
            let line = Rect::from_min_max(
                pos2(rect.left() + 4.0, y),
                pos2(rect.right() - 4.0, y + LINE - 2.0),
            );
            let id =
                Id::unique(("month event", cell, &item.source, &item.event.uid, item.event.start));
            let hit =
                ui.interact(line, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let (fill, ink) = palette.event(item.color);
            let ink = if item.event.end <= now || !inside {
                mix(ink, palette.background, 0.4)
            } else {
                ink
            };
            let mut left = line.left() + 6.0;
            if is_bar(item) {
                ui.painter().rect_filled(line, 4.0, fill);
            } else {
                if hit.hovered() {
                    ui.painter().rect_filled(line, 4.0, palette.hover);
                }
                ui.painter().circle_filled(
                    pos2(left + 2.5, line.center().y),
                    3.0,
                    palette.calendar(item.color),
                );
                left += 11.0;
                if width > 120.0 {
                    let clock = app.clock(item.event.start);
                    let time = ui.painter().layout_no_wrap(clock, regular(11.0), palette.muted);
                    let y = line.center().y - time.size().y / 2.0;
                    let advance = time.size().x + 5.0;
                    ui.painter().galley(pos2(left, y), time, palette.muted);
                    left += advance;
                }
            }
            let ink = if is_bar(item) { ink } else { mix(ink, palette.text, 0.5) };
            let title = app.title(&item.event);
            let galley = one_row(ui.painter(), title, line.right() - left - 2.0, medium(11.5), ink);
            ui.painter().galley(pos2(left, line.center().y - galley.size().y / 2.0), galley, ink);
            if hit.clicked() {
                app.selected = Some(Selected::new((*item).clone(), line));
            }
        }
        if here.len() > shown {
            ui.painter().text(
                pos2(rect.left() + 10.0, rect.top() + 30.0 + shown as f32 * LINE + LINE / 2.0),
                Align2::LEFT_CENTER,
                (app.text.more)(here.len() - shown),
                regular(11.0),
                palette.muted,
            );
        }
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked()
            && app.selected.take().is_none()
        {
            app.day = day;
            app.scroll_to = Some(7.0);
            app.config.view = View::Day;
            let ctx = ui.ctx().clone();
            app.config_changed(&ctx);
        }
    }
}
