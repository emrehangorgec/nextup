//! The card that opens when an event is clicked.

use std::time::{Duration, Instant};

use eframe::egui::{self, Rect, RichText};

use super::theme::{Palette, medium, semibold};
use super::{App, Toast, button, entry};
use crate::config::LOCAL;
use crate::store::Item;

pub struct Selected {
    item: Item,
    from: Rect,
    /// The click that opened the card must not close it again.
    fresh: bool,
}

impl Selected {
    pub fn new(item: Item, from: Rect) -> Selected {
        Selected { item, from, fresh: true }
    }
}

const WIDTH: f32 = 300.0;

pub fn show(app: &mut App, ctx: &egui::Context, palette: Palette) {
    let Some(selected) = &mut app.selected else { return };
    let fresh = std::mem::take(&mut selected.fresh);
    let (item, from) = (selected.item.clone(), selected.from);
    let event = &item.event;

    // Beside the event, on whichever side has room.
    let screen = ctx.content_rect();
    let right = from.right() + 8.0;
    let x = if right + WIDTH + 40.0 < screen.right() { right } else { from.left() - WIDTH - 40.0 };
    let at = egui::pos2(x.max(screen.left() + 8.0), from.top().max(screen.top() + 8.0));

    let mut join = false;
    let mut delete = false;
    let area = egui::Area::new(egui::Id::unique("details"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            entry::frame(palette).show(ui, |ui| {
                ui.set_width(WIDTH);
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 5.0, palette.calendar(item.color));
                    let title = RichText::new(app.title(event)).font(semibold(15.5));
                    ui.add(egui::Label::new(title).wrap());
                });
                ui.label(RichText::new(span(app, &item)).color(palette.muted));
                if !event.location.is_empty() && event.join_url.as_deref() != Some(&event.location)
                {
                    ui.add(egui::Label::new(&event.location).wrap());
                }
                if let Some(url) = &event.join_url {
                    join = button(ui, palette, &app.join_label(url), true).clicked();
                }
                let notes = plain(&event.notes);
                if !notes.is_empty() {
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        let notes = RichText::new(notes).color(palette.muted).size(12.5);
                        ui.add(egui::Label::new(notes).wrap());
                    });
                }
                ui.horizontal(|ui| {
                    let name = if item.source == LOCAL {
                        app.text.this_computer
                    } else {
                        let source = app.config.calendars.iter().find(|c| c.id == item.source);
                        source.map_or("", |c| c.name.as_str())
                    };
                    ui.label(RichText::new(name).font(medium(12.0)).color(palette.faint));
                    if item.source == LOCAL {
                        let series = app.store.repeats(&event.uid);
                        let label = if series { app.text.delete_series } else { app.text.delete };
                        delete = button(ui, palette, label, false).clicked();
                    }
                });
            });
        });

    if join && let Some(url) = &event.join_url {
        crate::open(url);
    }
    if delete {
        app.selected = None;
        match app.store.remove_local(&event.uid) {
            Ok(before) => {
                app.toast = Some(Toast {
                    text: app.text.deleted.into(),
                    until: Instant::now() + Duration::from_secs(8),
                    undo: Some(before),
                });
            }
            Err(_) => app.say(app.text.could_not_save),
        }
        return;
    }
    // A click on the free grid closes it there. This covers the rest of the window.
    let outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer.interact_pos().is_some_and(|p| {
                !area.response.rect.contains(p)
                    && (p.y < from.top().min(100.0) || app.settings.open)
            })
    });
    if outside && !fresh {
        app.selected = None;
    }
}

fn span(app: &App, item: &Item) -> String {
    let event = &item.event;
    let (first, last) = event.days(&app.zone);
    let today = app.today();
    if event.all_day.is_some() {
        return if first == last {
            format!("{} · {}", app.lang.day(first, today), app.text.all_day)
        } else {
            format!("{} – {}", app.lang.date(first), app.lang.date(last))
        };
    }
    let (from, to) = (app.clock(event.start), app.clock(event.end));
    if first == last {
        let length = app.lang.length((event.end - event.start).num_minutes());
        format!("{}, {from} – {to} ({length})", app.lang.day(first, today))
    } else {
        format!("{} {from} – {} {to}", app.lang.date(first), app.lang.date(last))
    }
}

/// Google keeps notes as HTML. This makes them readable without a browser.
fn plain(notes: &str) -> String {
    let mut out = String::new();
    let mut rest = notes;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        let inside = tail[1..].trim_start_matches('/');
        let close = tail.find('>');
        // "a < b" is not a tag.
        let (Some(close), true) = (close, inside.starts_with(|c: char| c.is_ascii_alphabetic()))
        else {
            out.push('<');
            rest = &tail[1..];
            continue;
        };
        let tag = tail[1..close].trim_start_matches('/').to_ascii_lowercase();
        let name = tag.split([' ', '/']).next().unwrap_or_default();
        if matches!(name, "br" | "p" | "li" | "div" | "ul" | "ol")
            && !out.ends_with('\n')
            && !out.is_empty()
        {
            out.push('\n');
        }
        if name == "li" && !tail.starts_with("</") {
            out.push_str("• ");
        }
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    let out = [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(out, |text, (from, to)| text.replace(from, to));
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn notes_lose_their_html() {
        assert_eq!(
            plain("<p>Hi&nbsp;all</p><ul><li>One</li><li>Two &amp; <b>three</b></li></ul>"),
            "Hi all\n• One\n• Two & three"
        );
        assert_eq!(plain("a < b, 1<2 and <3"), "a < b, 1<2 and <3");
        assert_eq!(plain("no tags\nat all"), "no tags\nat all");
        assert_eq!(plain("open <b"), "open <b");
    }
}
