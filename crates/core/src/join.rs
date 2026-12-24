//! Finding the button people are looking for at 09:59.

/// Hosts whose links mean "this is the meeting", and the path that has to follow, if any.
const MEETINGS: &[(&str, &str)] = &[
    ("meet.google.com", "/"),
    ("zoom.us", "/j/"),
    ("zoom.us", "/my/"),
    ("zoom.us", "/s/"),
    ("zoom.us", "/w/"),
    ("zoomgov.com", "/j/"),
    ("teams.microsoft.com", "/l/meetup-join/"),
    ("teams.microsoft.com", "/meet/"),
    ("teams.live.com", "/meet/"),
    ("webex.com", "/meet/"),
    ("webex.com", "/join/"),
    ("webex.com", "/"),
    ("whereby.com", "/"),
    ("meet.jit.si", "/"),
    ("around.co", "/r/"),
    ("discord.gg", "/"),
    ("app.slack.com", "/huddle/"),
    ("chime.aws", "/"),
    ("facetime.apple.com", "/join"),
];

/// The first meeting link in any of the texts, searched in order.
pub fn find<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<String> {
    texts.into_iter().find_map(|text| urls(text).find(|url| is_meeting(url)))
}

/// A short name for the service, for the button and the notification.
pub fn service(url: &str) -> &'static str {
    let host = split(url).map(|(host, _)| host).unwrap_or_default();
    let is = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    if is("meet.google.com") {
        "Google Meet"
    } else if is("zoom.us") || is("zoomgov.com") {
        "Zoom"
    } else if is("teams.microsoft.com") || is("teams.live.com") {
        "Teams"
    } else if is("webex.com") {
        "Webex"
    } else if is("facetime.apple.com") {
        "FaceTime"
    } else if is("app.slack.com") {
        "Slack"
    } else if is("discord.gg") {
        "Discord"
    } else {
        ""
    }
}

fn is_meeting(url: &str) -> bool {
    let Some((host, path)) = split(url) else { return false };
    MEETINGS.iter().any(|(domain, prefix)| {
        (host == *domain || host.ends_with(&format!(".{domain}")))
            && path.starts_with(prefix)
            // A bare home page is an advert in a signature, not a meeting.
            && path.trim_matches('/').len() > prefix.trim_matches('/').len()
    }) && !path.starts_with("/tel/")
}

/// Host in lower case without the port, and the path. Only https counts: this link gets
/// opened with one click, straight from text somebody else wrote.
fn split(url: &str) -> Option<(String, &str)> {
    let rest = url.strip_prefix("https://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    // user@host is only ever used to disguise where a link goes.
    if authority.contains('@') {
        return None;
    }
    let host = authority.split(':').next().unwrap_or_default().to_ascii_lowercase();
    (!host.is_empty()).then_some((host, path))
}

fn urls(text: &str) -> impl Iterator<Item = String> + '_ {
    text.match_indices("https://").map(|(at, _)| {
        let rest = &text[at..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\\' | '|' | '`'))
            .unwrap_or(rest.len());
        rest[..end]
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '*'])
            // Google writes descriptions as HTML.
            .replace("&amp;", "&")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Option<String> {
        find([text])
    }

    #[test]
    fn finds_links_in_the_text_invitations_really_contain() {
        assert_eq!(
            one("Join with Google Meet: https://meet.google.com/abc-defg-hij\n\nLearn more"),
            Some("https://meet.google.com/abc-defg-hij".into())
        );
        assert_eq!(
            one("<a href=\"https://acme.zoom.us/j/93412?pwd=a1&amp;from=x\">Zoom</a>"),
            Some("https://acme.zoom.us/j/93412?pwd=a1&from=x".into())
        );
        assert_eq!(
            one("(https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=y)."),
            Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=y".into())
        );
    }

    #[test]
    fn skips_help_pages_and_lookalikes() {
        assert_eq!(one("https://zoom.us/download https://zoom.us/"), None);
        assert_eq!(one("https://meet.google.com/"), None);
        assert_eq!(one("https://evilzoom.us/j/1"), None);
        assert_eq!(one("https://zoom.us.evil.example/j/1"), None);
        assert_eq!(one("https://zoom.us@evil.example/j/1"), None);
        assert_eq!(one("http://zoom.us/j/1"), None);
    }

    #[test]
    fn searches_the_texts_in_order() {
        let found = find(["Room 4", "docs https://example.com https://whereby.com/team"]);
        assert_eq!(found.as_deref(), Some("https://whereby.com/team"));
    }

    #[test]
    fn names_the_service() {
        assert_eq!(service("https://us02web.zoom.us/j/1"), "Zoom");
        assert_eq!(service("https://meet.jit.si/x"), "");
    }
}
