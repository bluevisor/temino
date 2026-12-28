//! How a coding agent pays for its model: from a plan you're signed in to,
//! or per use with an API key. The header over its pane turns red for the
//! second, since every turn there costs money.

use crate::json::{self, Value};
use crate::limits;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Billing {
    /// A subscription or an account's own allowance.
    Plan,
    /// An API key, a cloud account or a gateway.
    Api,
}

/// What Claude Code's transcript says of how it paid.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Paid {
    /// For its last request.
    pub billing: Option<Billing>,
    /// Whether that request was made since we began following the
    /// transcript: a resumed session starts with the ones made before,
    /// when it may have been signed in another way.
    pub current: bool,
}

/// Which of Claude Code's two clues holds: a request made just now, over
/// what its `banner` said when it started, over an older request.
pub fn settle(paid: Paid, banner: Option<Billing>) -> Option<Billing> {
    let (now, before) = if paid.current { (paid.billing, None) } else { (None, paid.billing) };
    now.or(banner).or(before)
}

/// One of the records Claude Code writes in its transcript per request,
/// `{"type":"api-request-route","provider":…,"credential":…}`. None where
/// it doesn't tell: a bare token is a plan's or a gateway's.
pub fn claude_route(record: &Value) -> Option<Billing> {
    match (record.str_at("provider")?, record.str_at("credential")?) {
        (_, "key") => Some(Billing::Api),
        ("anthropic" | "customEndpoint", "login") => Some(Billing::Plan),
        ("anthropic" | "customEndpoint", _) => None,
        // Bedrock, Vertex and the like bill the cloud account.
        _ => Some(Billing::Api),
    }
}

/// The banner Claude Code starts with, in the first lines of its output:
/// its logo, then `Opus 5.6 · API Usage Billing` or the plan's name.
pub fn claude_banner(head: &str) -> Option<Billing> {
    let line = head.lines().find(|line| line.trim_start().starts_with("▝▜") && line.contains(" · "))?;
    let api = line.split(" · ").any(|part| part.trim() == "API Usage Billing");
    Some(if api { Billing::Api } else { Billing::Plan })
}

/// How `program` is signed in, for the agents that keep that in a file.
pub fn signed_in(program: &str) -> Option<Billing> {
    let home = |variable: &str, folder: &str| {
        std::env::var(variable)
            .ok()
            .filter(|dir| !dir.is_empty())
            .unwrap_or_else(|| format!("{}/{folder}", std::env::var("HOME").unwrap_or_default()))
    };
    let read = |path: String| json::parse(&limits::read_file_text(path, limits::SMALL_FILE).ok()?);
    match program {
        "codex" => codex(&read(format!("{}/auth.json", home("CODEX_HOME", ".codex")))?),
        "gemini" => gemini(&read(format!("{}/.gemini/settings.json", home("GEMINI_CLI_HOME", "")))?),
        _ => None,
    }
}

fn codex(auth: &Value) -> Option<Billing> {
    match auth.str_at("auth_mode") {
        Some(mode) if mode.eq_ignore_ascii_case("apikey") => Some(Billing::Api),
        Some(_) => Some(Billing::Plan),
        // Before it wrote the mode down: a key, and no ChatGPT sign-in.
        None => {
            let key = auth.str_at("OPENAI_API_KEY").is_some_and(|key| !key.is_empty());
            let chatgpt = auth.get("tokens").is_some_and(|tokens| tokens.str_at("access_token").is_some());
            match (chatgpt, key) {
                (true, _) => Some(Billing::Plan),
                (false, true) => Some(Billing::Api),
                (false, false) => None,
            }
        }
    }
}

fn gemini(settings: &Value) -> Option<Billing> {
    let auth = settings.get("security").and_then(|security| security.get("auth"));
    let selected = auth.and_then(|auth| auth.str_at("selectedType")).or_else(|| settings.str_at("selectedAuthType"))?;
    match selected {
        "gemini-api-key" | "vertex-ai" | "gateway" => Some(Billing::Api),
        _ => Some(Billing::Plan),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    #[test]
    fn claudes_requests_say_who_pays() {
        let route = |provider: &str, credential: &str| {
            claude_route(&parse(&format!(
                r#"{{"type":"api-request-route","provider":"{provider}","credential":"{credential}"}}"#
            )))
        };
        assert_eq!(route("anthropic", "login"), Some(Billing::Plan));
        assert_eq!(route("anthropic", "key"), Some(Billing::Api));
        assert_eq!(route("customEndpoint", "key"), Some(Billing::Api));
        assert_eq!(route("customEndpoint", "token"), None);
        assert_eq!(route("bedrock", "login"), Some(Billing::Api));
        assert_eq!(claude_route(&parse(r#"{"type":"api-request-route"}"#)), None);
    }

    #[test]
    fn claudes_banner_says_who_pays_and_talk_of_it_does_not() {
        let banner =
            |what: &str| format!("\n ▐▛███▛█   Claude Code v2.1.358\n▝▜██████▀  Opus 5.6 · {what}\n ▝▝   ▝▝   ~/x\n");
        assert_eq!(claude_banner(&banner("API Usage Billing")), Some(Billing::Api));
        assert_eq!(claude_banner(&banner("Claude Max")), Some(Billing::Plan));
        assert_eq!(claude_banner("❯ why does it say Opus 5.6 · API Usage Billing"), None);
        assert_eq!(claude_banner(""), None);
    }

    #[test]
    fn a_request_made_now_beats_the_banner_which_beats_an_old_one() {
        let paid = |billing, current| Paid { billing: Some(billing), current };
        assert_eq!(settle(paid(Billing::Plan, true), Some(Billing::Api)), Some(Billing::Plan));
        assert_eq!(settle(paid(Billing::Api, false), Some(Billing::Plan)), Some(Billing::Plan));
        assert_eq!(settle(paid(Billing::Api, false), None), Some(Billing::Api));
        // A request that doesn't tell leaves it to the banner.
        assert_eq!(settle(Paid { billing: None, current: true }, Some(Billing::Api)), Some(Billing::Api));
        assert_eq!(settle(Paid::default(), None), None);
    }

    #[test]
    fn codex_and_gemini_say_how_they_are_signed_in() {
        assert_eq!(codex(&parse(r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":null}"#)), Some(Billing::Plan));
        assert_eq!(codex(&parse(r#"{"auth_mode":"apikey","OPENAI_API_KEY":"sk-x"}"#)), Some(Billing::Api));
        assert_eq!(codex(&parse(r#"{"OPENAI_API_KEY":"sk-x"}"#)), Some(Billing::Api));
        assert_eq!(codex(&parse(r#"{"OPENAI_API_KEY":"sk-x","tokens":{"access_token":"t"}}"#)), Some(Billing::Plan));
        assert_eq!(codex(&parse("{}")), None);
        let selected =
            |kind: &str| gemini(&parse(&format!(r#"{{"security":{{"auth":{{"selectedType":"{kind}"}}}}}}"#)));
        assert_eq!(selected("gemini-api-key"), Some(Billing::Api));
        assert_eq!(selected("oauth-personal"), Some(Billing::Plan));
        assert_eq!(gemini(&parse(r#"{"selectedAuthType":"vertex-ai"}"#)), Some(Billing::Api));
        assert_eq!(gemini(&parse("{}")), None);
    }
}
