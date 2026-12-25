//! Day and week views.

use std::ops::Range;

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc};
use eframe::egui::{
    self, Align2, CornerRadius, CursorIcon, Id, Painter, Rect, Sense, Stroke, Ui, pos2, vec2,
};
use nextup_core::edit::{Edit, Span};
use nextup_core::layout::columns;

use super::details::Selected;
use super::header::{lines, one_row};
use super::theme::{Palette, medium, mix, regular, semibold};
use super::{App, entry};
use crate::store::Item;

const HOUR: f32 = 54.0;
const GUTTER: f32 = 56.0;
const ROW: f32 = 22.0;
const MOST_ROWS: usize = 3;

pub fn show(app: &mut App, ui: &mut Ui, palette: Palette, days: &[NaiveDate]) {
    let (first, after) = (days[0], days[days.len() - 1] + Duration::days(1));
    let items = app.items(first, after);
    let full = ui.available_rect_before_wrap();
    let grid = Grid {
        left: full.left() + GUTTER,
        width: (full.width() - GUTTER - 12.0) / days.len() as f32,
    };

    let top = day_names(app, ui, palette, days, &grid);
    let top = whole_days(app, ui, palette, days, &grid, &items, top);
    ui.painter().hline(full.x_range(), top, Stroke::new(1.0, palette.line));

    let body = Rect::from_min_max(pos2(full.left(), top + 1.0), full.max);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body));
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("hours")
        .auto_shrink(false)
        // Dragging picks a time.
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Never,
            ..Default::default()
        });
    if let Some(hour) = app.scroll_to.take() {
        scroll = scroll.vertical_scroll_offset((hour * HOUR - 8.0).max(0.0));
    }
    scroll.show(&mut inner, |ui| hours(app, ui, palette, days, &grid, &items));
}

struct Grid {
    left: f32,
    width: f32,
}

impl Grid {
    fn column(&self, index: usize) -> (f32, f32) {
        let left = self.left + self.width * index as f32;
        (left, left + self.width)
    }
}

fn day_names(app: &mut App, ui: &mut Ui, palette: Palette, days: &[NaiveDate], grid: &Grid) -> f32 {
    let top = ui.available_rect_before_wrap().top();
    let today = app.today();
    let bottom = top + 40.0;
    for (i, day) in days.iter().enumerate() {
        let (left, right) = grid.column(i);
        let rect = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
        let is_today = *day == today;
        let name = app.lang.weekday_short(chrono::Datelike::weekday(day));
        let number = chrono::Datelike::day(day).to_string();
        let painter = ui.painter();
        let name = painter.layout_no_wrap(
            name.into(),
            medium(12.5),
            if is_today { palette.accent } else { palette.muted },
        );
        let color = if is_today { palette.on_accent } else { palette.text };
        let number = painter.layout_no_wrap(number, semibold(15.0), color);
        let total = name.size().x + 8.0 + number.size().x.max(26.0);
        let mut x = rect.center().x - total / 2.0;
        let y = rect.center().y;
        painter.galley(pos2(x, y - name.size().y / 2.0), name.clone(), palette.muted);
        x += name.size().x + 8.0 + number.size().x.max(26.0) / 2.0;
        if is_today {
            painter.circle_filled(pos2(x, y), 14.0, palette.accent);
        }
        painter.galley(pos2(x, y) - number.size() / 2.0, number, color);

        let response = ui
            .interact(rect, Id::unique(("day name", i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if response.clicked() && days.len() > 1 {
            app.day = *day;
            app.config.view = crate::config::View::Day;
            let ctx = ui.ctx().clone();
            app.config_changed(&ctx);
        }
    }
    bottom
}

/// Events without a time, as bars that may cross several days. Returns the lower edge.
fn whole_days(
    app: &mut App,
    ui: &mut Ui,
    palette: Palette,
    days: &[NaiveDate],
    grid: &Grid,
    items: &[Item],
    top: f32,
) -> f32 {
    let bars = bars(app, days, items);
    let ghost = app.entry.parsed.as_ref().filter(|p| p.all_day).and_then(|p| {
        let last = p.end.date() - Duration::days(1);
        Some((visible(days, p.start.date(), last)?, p.title.clone()))
    });
    if bars.is_empty() && ghost.is_none() {
        return top + 4.0;
    }
    let mut rows: Vec<Vec<Range<usize>>> = Vec::new();
    let mut place = |span: &Range<usize>| {
        let free =
            rows.iter().position(|r| r.iter().all(|o| o.end <= span.start || o.start >= span.end));
        let row = free.unwrap_or(rows.len());
        if row == rows.len() {
            rows.push(Vec::new());
        }
        rows[row].push(span.clone());
        row
    };
    let ghost = ghost.map(|(span, title)| (place(&span), span, title));
    let placed: Vec<(usize, Range<usize>, &Item)> =
        bars.into_iter().map(|(span, item)| (place(&span), span, item)).collect();

    let shown = rows.len().min(MOST_ROWS);
    let row_rect = |row: usize, span: &Range<usize>| {
        let left = grid.column(span.start).0 + 2.0;
        let right = grid.column(span.end - 1).1 - 3.0;
        let y = top + 3.0 + row as f32 * ROW;
        Rect::from_min_max(pos2(left, y), pos2(right, y + ROW - 3.0))
    };
    let crowded = rows.len() > MOST_ROWS;
    for (row, span, item) in &placed {
        // The last line says how many did not fit.
        if crowded && *row >= MOST_ROWS - 1 {
            continue;
        }
        let rect = row_rect(*row, span);
        let (fill, ink) = palette.event(item.color);
        let response = ui
            .interact(
                rect,
                Id::unique(("whole day", &item.source, &item.event.uid, span.start)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        let fill =
            if response.hovered() { mix(fill, palette.calendar(item.color), 0.12) } else { fill };
        ui.painter().rect_filled(rect, 5.0, fill);
        let title = app.title(&item.event);
        let galley = one_row(ui.painter(), title, rect.width() - 14.0, medium(12.0), ink);
        let y = rect.center().y - galley.size().y / 2.0;
        ui.painter().galley(pos2(rect.left() + 7.0, y), galley, ink);
        if response.clicked() {
            app.selected = Some(Selected::new((*item).clone(), rect));
        }
    }
    if crowded {
        for (i, _) in days.iter().enumerate() {
            let hidden = placed
                .iter()
                .filter(|(row, span, _)| *row >= MOST_ROWS - 1 && span.contains(&i))
                .count();
            if hidden > 0 {
                let rect = row_rect(MOST_ROWS - 1, &(i..i + 1));
                ui.painter().text(
                    rect.left_center() + vec2(7.0, 0.0),
                    Align2::LEFT_CENTER,
                    (app.text.more)(hidden),
                    regular(11.5),
                    palette.muted,
                );
            }
        }
    }
    if let Some((row, span, title)) = ghost {
        entry::ghost(ui.painter(), palette, row_rect(row.min(MOST_ROWS - 1), &span), &title);
    }
    top + 8.0 + shown as f32 * ROW
}

/// All-day events, and timed ones of a day or longer, which would fill whole columns.
fn bars<'a>(app: &App, days: &[NaiveDate], items: &'a [Item]) -> Vec<(Range<usize>, &'a Item)> {
    let mut bars: Vec<_> = items
        .iter()
        .filter(|item| is_bar(item))
        .filter_map(|item| {
            let (first, last) = item.event.days(&app.zone);
            Some((visible(days, first, last)?, item))
        })
        .collect();
    bars.sort_by_key(|(span, _)| (span.start, std::cmp::Reverse(span.len())));
    bars
}

pub fn is_bar(item: &Item) -> bool {
    item.event.all_day.is_some() || item.event.end - item.event.start >= Duration::hours(24)
}

/// The columns covered by the days `first..=last`.
fn visible(days: &[NaiveDate], first: NaiveDate, last: NaiveDate) -> Option<Range<usize>> {
    let start = days.iter().position(|d| *d >= first)?;
    let end = days.iter().rposition(|d| *d <= last)? + 1;
    (start < end).then_some(start..end)
}

fn hours(
    app: &mut App,
    ui: &mut Ui,
    palette: Palette,
    days: &[NaiveDate],
    grid: &Grid,
    items: &[Item],
) {
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), HOUR * 24.0 + 8.0), Sense::hover());
    let top = area.top() + 4.0;
    let y_of = |minutes: f32| top + minutes / 60.0 * HOUR;
    let now = app.now();
    let local_now = app.local_now();
    let today = days.iter().position(|d| *d == local_now.date());
    let now_y = y_of(minutes(local_now.time()));

    let right = grid.column(days.len() - 1).1;
    for hour in 0..24 {
        let y = y_of(hour as f32 * 60.0);
        ui.painter().hline(grid.left..=right, y, Stroke::new(1.0, palette.faint_line));
        // The red time label needs the space more.
        if hour > 0 && !(today.is_some() && (y - now_y).abs() < 11.0) {
            ui.painter().text(
                pos2(grid.left - 10.0, y),
                Align2::RIGHT_CENTER,
                format!("{hour:02}:00"),
                regular(11.0),
                palette.faint,
            );
        }
    }
    for i in 0..days.len() {
        let x = grid.column(i).0;
        ui.painter().vline(x, area.y_range(), Stroke::new(1.0, palette.faint_line));
    }

    pick_time(app, ui, palette, days, grid, area, top);

    let mut moving = None;
    for (i, day) in days.iter().enumerate() {
        let (left, right) = grid.column(i);
        let midnight = nextup_core::tz::to_utc(&app.zone, day.and_time(NaiveTime::MIN));
        let next =
            nextup_core::tz::to_utc(&app.zone, (*day + Duration::days(1)).and_time(NaiveTime::MIN));
        let here: Vec<&Item> = items
            .iter()
            .filter(|item| !is_bar(item) && item.event.start < next && end_of(item) > midnight)
            .collect();
        // Clock time rather than elapsed time, so 10:00 sits at 10:00 on the two odd days.
        let position = |at: DateTime<Utc>| {
            let local = at.with_timezone(&app.zone).naive_local();
            if local.date() < *day {
                0.0
            } else if local.date() > *day {
                24.0 * 60.0
            } else {
                minutes(local.time())
            }
        };
        let spans: Vec<(i64, i64)> = here
            .iter()
            .map(|item| {
                let from = position(item.event.start);
                // Short events are drawn taller than they are, and take that room.
                (from as i64, position(item.event.end).max(from + 20.0) as i64)
            })
            .collect();
        for ((item, span), column) in here.iter().zip(&spans).zip(columns(&spans)) {
            let width = (right - left - 5.0) / column.count as f32;
            let x = left + 2.0 + width * column.index as f32;
            let rect = Rect::from_min_max(
                pos2(x, y_of(span.0 as f32) + 1.0),
                pos2(x + width - 1.5, y_of(span.1 as f32) - 1.0),
            );
            let id = Id::unique(("event", &item.source, &item.event.uid, item.event.start, i));
            let sense = if app.can_drag(item) { Sense::click_and_drag() } else { Sense::click() };
            let response = ui.interact(rect, id, sense).on_hover_cursor(CursorIcon::PointingHand);
            response.widget_info(|| {
                let label = format!("{} {}", app.clock(item.event.start), app.title(&item.event));
                egui::WidgetInfo::labeled(egui::Role::Button, true, label)
            });
            let drag = drag(app, ui, days, grid, top, &response, item);
            let past = item.event.end <= now || drag.is_some();
            moving = moving.or(drag);
            block(app, ui.painter(), palette, item, rect, response.hovered(), past);
            if response.clicked() {
                app.selected = Some(Selected::new((*item).clone(), rect));
            }
        }
        if let Some(parsed) =
            app.entry.parsed.as_ref().filter(|p| !p.all_day && p.start.date() == *day)
        {
            let from = minutes(parsed.start.time());
            let to =
                if parsed.end.date() > *day { 24.0 * 60.0 } else { minutes(parsed.end.time()) };
            let rect = Rect::from_min_max(
                pos2(left + 2.0, y_of(from) + 1.0),
                pos2(right - 3.0, y_of(to.max(from + 20.0)) - 1.0),
            );
            entry::ghost(ui.painter(), palette, rect, &parsed.title);
        }
    }

    if let Some((item, span, dropped)) = moving {
        // Midnight belongs to the day that ends with it.
        let last = |at: NaiveDateTime| {
            if at.date() > span.start.date() { 24.0 * 60.0 } else { minutes(at.time()) }
        };
        if let Some(i) = days.iter().position(|d| *d == span.start.date()) {
            let (left, right) = grid.column(i);
            let from = minutes(span.start.time());
            let rect = Rect::from_min_max(
                pos2(left + 2.0, y_of(from) + 1.0),
                pos2(right - 3.0, y_of(last(span.end).max(from + 20.0)) - 1.0),
            );
            let times = format!("{} – {}", span.start.format("%H:%M"), span.end.format("%H:%M"));
            entry::ghost(ui.painter(), palette, rect, &times);
        }
        if dropped && span != Span::of(&item.event, app.zone) {
            let edit = Edit { time: Some(span), ..Edit::default() };
            let start = Span::of(&item.event, app.zone).start;
            let said = if span.start == start { app.text.changed } else { app.text.moved };
            app.change_event(&item, edit, false, said);
        }
    }

    if let Some(i) = today {
        let (left, right) = grid.column(i);
        let painter = ui.painter();
        painter.hline(left..=right, now_y, Stroke::new(1.8, palette.accent));
        painter.circle_filled(pos2(left, now_y), 4.5, palette.accent);
        painter.text(
            pos2(grid.left - 10.0, now_y),
            Align2::RIGHT_CENTER,
            local_now.format("%H:%M"),
            semibold(11.0),
            palette.accent,
        );
    }
}

/// Dragging an event moves it, dragging its lower edge changes how long it is. Returns
/// the event, its new time and whether it was let go there.
fn drag(
    app: &mut App,
    ui: &Ui,
    days: &[NaiveDate],
    grid: &Grid,
    top: f32,
    response: &egui::Response,
    item: &Item,
) -> Option<(Item, Span, bool)> {
    const EDGE: f32 = 7.0;
    #[derive(Clone, Copy, Default)]
    struct Grab {
        day: i64,
        y: f32,
        resize: bool,
    }
    if !response.sense.senses_drag() {
        return None;
    }
    let edge = |y: f32| response.rect.height() > 3.0 * EDGE && y > response.rect.bottom() - EDGE;
    let day =
        |x: f32| (((x - grid.left) / grid.width).floor() as i64).clamp(0, days.len() as i64 - 1);
    if response.hover_pos().is_some_and(|p| edge(p.y)) {
        ui.set_cursor_icon(CursorIcon::ResizeVertical);
    }
    let id = response.id.with("grab");
    if response.drag_started()
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        let grab = Grab { day: day(from.x), y: from.y - top, resize: edge(from.y) };
        ui.data_mut(|d| d.insert_temp(id, grab));
        app.selected = None;
    }
    let grab = ui.data(|d| d.get_temp::<Grab>(id))?;
    let pointer = response.interact_pointer_pos()?;
    let quarters = ((pointer.y - top - grab.y) / HOUR * 4.0).round() as i64;
    let by = Duration::minutes(quarters * 15);
    let was = Span::of(&item.event, app.zone);
    let span = if grab.resize {
        ui.set_cursor_icon(CursorIcon::ResizeVertical);
        Span { end: (was.end + by).max(was.start + Duration::minutes(15)), ..was }
    } else {
        ui.set_cursor_icon(CursorIcon::Grabbing);
        was.moved(by + Duration::days(day(pointer.x) - grab.day))
    };
    let dropped = response.drag_stopped();
    if dropped {
        ui.data_mut(|d| d.remove_temp::<Grab>(id));
    }
    Some((item.clone(), span, dropped))
}

fn end_of(item: &Item) -> DateTime<Utc> {
    item.event.end.max(item.event.start + Duration::seconds(1))
}

fn minutes(time: NaiveTime) -> f32 {
    time.num_seconds_from_midnight() as f32 / 60.0
}

fn block(
    app: &App,
    painter: &Painter,
    palette: Palette,
    item: &Item,
    rect: Rect,
    hovered: bool,
    past: bool,
) {
    let (mut fill, mut ink) = palette.event(item.color);
    let mut bar = palette.calendar(item.color);
    if past {
        fill = mix(fill, palette.background, 0.45);
        ink = mix(ink, palette.background, 0.35);
        bar = mix(bar, palette.background, 0.5);
    }
    if hovered {
        fill = mix(fill, bar, 0.12);
    }
    // A line in the background color keeps neighbours apart.
    painter.rect_filled(rect.expand(1.0), 7.0, palette.background);
    painter.rect_filled(rect, 6.0, fill);
    let edge = Rect::from_min_max(rect.min, pos2(rect.left() + 3.5, rect.bottom()));
    painter.rect_filled(edge, CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, bar);

    let inside = Rect::from_min_max(rect.min + vec2(10.0, 0.0), rect.max - vec2(4.0, 0.0));
    let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let title = app.title(&item.event);
    let start = app.clock(item.event.start);
    if rect.height() < 34.0 {
        // One line: the title, and the time if there is room.
        let galley = one_row(&clipped, title, inside.width(), semibold(11.5), ink);
        let used = galley.size().x;
        let y = rect.center().y - galley.size().y / 2.0;
        clipped.galley(pos2(inside.left(), y), galley, ink);
        let time = clipped.layout_no_wrap(start, regular(11.0), ink);
        if used + time.size().x + 8.0 < inside.width() {
            let y = rect.center().y - time.size().y / 2.0;
            clipped.galley(pos2(inside.left() + used + 6.0, y), time, ink);
        }
        return;
    }
    // As many lines as fit above the time.
    let most = (((rect.height() - 22.0) / 15.0) as usize).clamp(1, 3);
    let font = semibold(12.0);
    let title = lines(&clipped, title, inside.width(), most, &font, ink)
        .unwrap_or_else(|| vec![one_row(&clipped, title, inside.width(), font, ink)]);
    let mut y = rect.top() + 5.0;
    for galley in title {
        let height = galley.size().y;
        clipped.galley(pos2(inside.left(), y), galley, ink);
        y += height;
    }
    y += 1.0;
    let times = format!("{start} – {}", app.clock(item.event.end));
    let galley = one_row(&clipped, &times, inside.width(), regular(11.5), ink);
    let height = galley.size().y;
    clipped.galley(pos2(inside.left(), y), galley, ink);
    y += height + 1.0;
    if y + 14.0 < rect.bottom() && !item.event.location.is_empty() && item.event.join_url.is_none()
    {
        let galley = one_row(&clipped, &item.event.location, inside.width(), regular(11.5), ink);
        clipped.galley(pos2(inside.left(), y), galley, ink);
    }
}

/// A click starts an event at that quarter hour, a drag also says how long it is.
fn pick_time(
    app: &mut App,
    ui: &mut Ui,
    palette: Palette,
    days: &[NaiveDate],
    grid: &Grid,
    area: Rect,
    top: f32,
) {
    let right = grid.column(days.len() - 1).1;
    let rect = Rect::from_min_max(pos2(grid.left, area.top()), pos2(right, area.bottom()));
    let response = ui.interact(rect, Id::unique("free time"), Sense::click_and_drag());
    let quarter = |y: f32| (((y - top) / HOUR * 4.0).floor() as i64).clamp(0, 95);
    let column = |x: f32| (((x - grid.left) / grid.width) as usize).min(days.len() - 1);
    let at = |day: usize, quarters: i64| -> NaiveDateTime {
        days[day].and_time(NaiveTime::MIN) + Duration::minutes(quarters * 15)
    };

    if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        if app.selected.take().is_some() {
            return;
        }
        // Half hours are what people mean when they just click.
        let start = quarter(pointer.y) / 2 * 2;
        app.entry.prefill(app.lang, at(column(pointer.x), start), None);
        return;
    }

    let id = response.id.with("from");
    if response.drag_started()
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        ui.data_mut(|d| d.insert_temp(id, (column(from.x), quarter(from.y))));
    }
    let picked = ui.data(|d| d.get_temp::<(usize, i64)>(id));
    let (Some((day, from)), Some(pointer)) = (picked, response.interact_pointer_pos()) else {
        return;
    };
    let to = quarter(pointer.y);
    let (first, last) = (from.min(to), from.max(to) + 1);
    if response.dragged() {
        let (left, right) = grid.column(day);
        let rect = Rect::from_min_max(
            pos2(left + 2.0, top + first as f32 * HOUR / 4.0),
            pos2(right - 3.0, top + last as f32 * HOUR / 4.0),
        );
        ui.painter().rect_filled(rect, 6.0, mix(palette.background, palette.accent, 0.16));
        let time = |quarters: i64| at(day, quarters).format("%H:%M").to_string();
        let label = format!("{} – {}", time(first), time(last));
        ui.painter().text(
            rect.min + vec2(8.0, 4.0),
            Align2::LEFT_TOP,
            label,
            medium(11.5),
            palette.accent,
        );
    }
    if response.drag_stopped() {
        ui.data_mut(|d| d.remove_temp::<(usize, i64)>(id));
        app.selected = None;
        // Midnight at the end of the day cannot be typed as 00:00 of the same day.
        app.entry.prefill(app.lang, at(day, first), Some(at(day, last)));
    }
}
