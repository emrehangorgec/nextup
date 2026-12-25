//! The card that opens when an event is clicked.

use eframe::egui::{self, Key, Rect, RichText, Ui};
use nextup_core::edit::{Edit, Span};
use nextup_core::quick::{Options, reschedule, write_time};

use super::theme::{Palette, medium, semibold};
use super::{App, button, entry};
use crate::config::{LOCAL, month_first};
use crate::store::Item;

pub struct Selected {
    item: Item,
    from: Rect,
    /// The click that opened the card must not close it again.
    fresh: bool,
    mode: Mode,
}

#[derive(Default)]
enum Mode {
    #[default]
    Look,
    Edit(Form),
    /// Which dates to delete, or whether to cancel on everyone.
    Delete,
}

struct Form {
    title: String,
    when: String,
    place: String,
    /// `when` as it was, to notice whether it was touched.
    was: String,
    /// Put the cursor in the title on the next frame.
    fresh: bool,
}

enum Action {
    Open(String),
    Mode(Mode),
    Save(Edit, bool),
    Delete(bool),
}

impl Selected {
    pub fn new(item: Item, from: Rect) -> Selected {
        Selected { item, from, fresh: true, mode: Mode::Look }
    }
}

const WIDTH: f32 = 300.0;

pub fn show(app: &mut App, ctx: &egui::Context, palette: Palette) {
    let Some(selected) = &mut app.selected else { return };
    let fresh = std::mem::take(&mut selected.fresh);
    let mut mode = std::mem::take(&mut selected.mode);
    let (item, from) = (selected.item.clone(), selected.from);

    // Beside the event, on whichever side has room.
    let screen = ctx.content_rect();
    let right = from.right() + 8.0;
    let x = if right + WIDTH + 40.0 < screen.right() { right } else { from.left() - WIDTH - 40.0 };
    let at = egui::pos2(x.max(screen.left() + 8.0), from.top().max(screen.top() + 8.0));

    let mut action = None;
    let area = egui::Area::new(egui::Id::unique("details"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            entry::frame(palette).show(ui, |ui| {
                ui.set_width(WIDTH);
                action = match &mut mode {
                    Mode::Edit(form) => edit(app, ui, palette, &item, form),
                    Mode::Look | Mode::Delete => {
                        let asking = matches!(mode, Mode::Delete);
                        look(app, ui, palette, &item, asking)
                    }
                };
            });
        });

    match action {
        Some(Action::Open(url)) => {
            app.browse(ctx, &url);
        }
        Some(Action::Mode(new)) => mode = new,
        Some(Action::Save(edit, whole)) => {
            app.selected = None;
            return app.change_event(&item, edit, whole, app.text.changed);
        }
        Some(Action::Delete(whole)) => {
            app.selected = None;
            return app.delete_event(&item, whole);
        }
        None => {}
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
    } else if let Some(selected) = &mut app.selected {
        selected.mode = mode;
    }
}

fn look(app: &App, ui: &mut Ui, palette: Palette, item: &Item, asking: bool) -> Option<Action> {
    let event = &item.event;
    let mut action = None;
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), 5.0, palette.calendar(item.color));
        let title = RichText::new(app.title(event)).font(semibold(15.5));
        ui.add(egui::Label::new(title).wrap());
    });
    ui.label(RichText::new(span(app, item)).color(palette.muted));
    if !event.location.is_empty() && event.join_url.as_deref() != Some(&event.location) {
        ui.add(egui::Label::new(&event.location).wrap());
    }
    if let Some(url) = &event.join_url
        && button(ui, palette, &app.join_label(url), true).clicked()
    {
        action = Some(Action::Open(url.clone()));
    }
    let notes = plain(&event.notes);
    if !notes.is_empty() {
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            let notes = RichText::new(notes).color(palette.muted).size(12.5);
            ui.add(egui::Label::new(notes).wrap());
        });
    }
    let name = if item.source == LOCAL {
        app.text.this_computer
    } else {
        app.config.source(&item.source).map_or("", |c| c.name.as_str())
    };
    ui.label(RichText::new(name).font(medium(12.0)).color(palette.faint));

    let remote = event.remote.as_ref();
    let repeats = app.store.repeats(item);
    if asking {
        let editable = app.can_edit(item);
        if remote.is_some_and(|r| r.guests) {
            let text = if editable { app.text.cancels_for_all } else { app.text.only_your_copy };
            small(ui, text, palette.warning);
        }
        ui.horizontal_wrapped(|ui| {
            if remote.is_some()
                && button(
                    ui,
                    palette,
                    if repeats { app.text.delete_one } else { app.text.delete },
                    true,
                )
                .clicked()
            {
                action = Some(Action::Delete(false));
            }
            if repeats && button(ui, palette, app.text.delete_series, false).clicked() {
                action = Some(Action::Delete(true));
            }
            if button(ui, palette, app.text.cancel, false).clicked() {
                action = Some(Action::Mode(Mode::Look));
            }
        });
        return action;
    }
    let removable = item.source == LOCAL || remote.is_some_and(|r| r.removable);
    let link = remote.filter(|r| !r.link.is_empty());
    if !app.can_edit(item) && !removable && link.is_none() {
        return action;
    }
    ui.horizontal_wrapped(|ui| {
        if app.can_edit(item) && button(ui, palette, app.text.edit, false).clicked() {
            let was = write_time(&Span::of(event, app.zone), app.today(), app.lang);
            action = Some(Action::Mode(Mode::Edit(Form {
                title: event.title.clone(),
                when: was.clone(),
                place: event.location.clone(),
                was,
                fresh: true,
            })));
        }
        if removable && button(ui, palette, app.text.delete, false).clicked() {
            let simple = !repeats && !remote.is_some_and(|r| r.guests);
            action = Some(if simple { Action::Delete(false) } else { Action::Mode(Mode::Delete) });
        }
        if let Some(remote) = link {
            let label = RichText::new(app.text.open_in_google).size(12.0).color(palette.muted);
            let link = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
            if link.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                action = Some(Action::Open(remote.link.clone()));
            }
        }
    });
    action
}

fn edit(app: &App, ui: &mut Ui, palette: Palette, item: &Item, form: &mut Form) -> Option<Action> {
    let mut enter = false;
    let mut line = |ui: &mut Ui, text: &mut String, hint: &str, focus: bool| {
        let response = ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(RichText::new(hint).color(palette.faint))
                .background_color(palette.panel)
                .margin(egui::Margin::symmetric(10, 7))
                .char_limit(400)
                .desired_width(f32::INFINITY),
        );
        if focus {
            response.request_focus();
        }
        enter |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    };
    line(ui, &mut form.title, app.text.title_hint, std::mem::take(&mut form.fresh));
    line(ui, &mut form.when, app.text.when_hint, false);
    line(ui, &mut form.place, app.text.place_hint, false);

    let before = Span::of(&item.event, app.zone);
    let options = Options { lang: app.lang, month_first: month_first(), ..Options::default() };
    let touched = form.when.trim() != form.was;
    let time = if touched {
        reschedule(&form.when, &before, app.local_now(), options)
    } else {
        Some((before, String::new()))
    };
    // What was understood, in full, while typing.
    match &time {
        Some((_, rest)) if !rest.is_empty() => {
            small(ui, &(app.text.not_understood)(rest), palette.warning);
        }
        Some((new, _)) => {
            let shown = Edit { time: Some(*new), ..Edit::default() }.apply(&item.event, app.zone);
            let shown = Item { event: shown, ..item.clone() };
            small(ui, &span(app, &shown), palette.muted);
        }
        None => small(ui, &(app.text.not_understood)(form.when.trim()), palette.warning),
    }
    if item.event.remote.as_ref().is_some_and(|r| r.guests) {
        small(ui, app.text.guests_are_told, palette.warning);
    }

    let time = time.filter(|(_, rest)| rest.is_empty()).map(|(time, _)| time);
    let new = |text: &str, was: &str| (text.trim() != was).then(|| text.trim().to_string());
    let edit = Edit {
        title: new(&form.title, &item.event.title),
        location: new(&form.place, &item.event.location),
        time: time.filter(|time| *time != before),
    };
    let repeats = app.store.repeats(item);
    let one = !repeats || item.source != LOCAL;
    let all = repeats && time.is_some_and(|time| time.fits_series(&before));
    if repeats && !all && time.is_some() {
        small(ui, app.text.only_the_time, palette.muted);
    }

    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(time.is_some(), |ui| {
            let label = if repeats { app.text.save_one } else { app.text.save };
            if one && button(ui, palette, label, true).clicked() {
                action = Some(Action::Save(edit.clone(), false));
            }
            if all && button(ui, palette, app.text.save_all, !one).clicked() {
                action = Some(Action::Save(edit.clone(), true));
            }
        });
        if button(ui, palette, app.text.cancel, false).clicked() {
            action = Some(Action::Mode(Mode::Look));
        }
    });
    if enter && time.is_some() && (one || all) {
        action = Some(Action::Save(edit, !one));
    }
    action
}

fn small(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(color)).wrap());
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
