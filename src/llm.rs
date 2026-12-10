//! A language model for the few things that want one (the tab recap's
//! summary), over any OpenAI-compatible server. Calls block: run them off
//! the UI thread. curl does the HTTP, as for updates.

use crate::Locked;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use crate::json;

/// Where the model comes from: the `llm_provider` setting, picked in
/// Settings. Hosted ones list hundreds of models, so each names a quick,
/// cheap one rather than taking the first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    /// Empty for Off and Custom (`llm_url`).
    url: &'static str,
    /// Empty: the first model the server lists.
    pub model: &'static str,
    /// Where its key is kept, and the environment variable read without one.
    key_setting: &'static str,
    key_env: &'static str,
    /// What its requests carry to keep a model from thinking first, comma
    /// and all; empty where the API has no such switch or refuses it.
    no_thinking: &'static str,
}

const fn provider(id: &'static str, name: &'static str, url: &'static str, model: &'static str) -> Provider {
    Provider { id, name, url, model, key_setting: "", key_env: "", no_thinking: "" }
}

/// The gateways' switch (Vercel, OpenRouter): without it their thinking
/// models reason past any limit an answer of a few lines is given.
const REASONING_OFF: &str = r#""reasoning":{"enabled":false},"#;
/// llama.cpp's, for a server of one's own (Gemma 4, Qwen 3).
const TEMPLATE_THINKING_OFF: &str = r#""chat_template_kwargs":{"enable_thinking":false},"#;

pub const PROVIDERS: [Provider; 5] = [
    provider("off", "Off", "", ""),
    Provider {
        key_setting: "llm_key_vercel",
        key_env: "AI_GATEWAY_API_KEY",
        no_thinking: REASONING_OFF,
        ..provider("vercel", "Vercel", "https://ai-gateway.vercel.sh/v1", "anthropic/claude-haiku-5.5")
    },
    Provider {
        key_setting: "llm_key_openai",
        key_env: "OPENAI_API_KEY",
        ..provider("openai", "OpenAI", "https://api.openai.com/v1", "gpt-4.1-mini")
    },
    Provider {
        key_setting: "llm_key_openrouter",
        key_env: "OPENROUTER_API_KEY",
        no_thinking: REASONING_OFF,
        ..provider("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", "anthropic/claude-haiku-5.5")
    },
    Provider { key_setting: "llm_key", ..provider("custom", "Custom", "", "") },
];

impl Provider {
    pub fn is(self, id: &str) -> bool {
        self.id == id
    }

    /// Whether it asks for a key: every hosted one, and a custom server may.
    pub fn takes_key(self) -> bool {
        !self.key_setting.is_empty()
    }

    /// The setting its model is kept under: hosted ones each their own,
    /// since one's model names mean nothing to another.
    pub fn model_setting(self) -> String {
        if self.url.is_empty() {
            "llm_model".to_owned()
        } else {
            format!("llm_model_{}", self.id)
        }
    }

    /// The setting its key is kept under.
    pub fn key_setting(self) -> &'static str {
        if self.takes_key() {
            self.key_setting
        } else {
            "llm_key"
        }
    }
}

/// The provider in use: the `llm_provider` setting; before there was one,
/// what `llm_url` says (empty or `off`: none, else a custom server).
pub fn chosen() -> Provider {
    let by_id = |id: &str| PROVIDERS.iter().copied().find(|p| p.is(id));
    if let Some(provider) = crate::setting("llm_provider").as_deref().and_then(by_id) {
        return provider;
    }
    match crate::setting("llm_url").unwrap_or_default().as_str() {
        "" | "off" => by_id("off"),
        _ => by_id("custom"),
    }
    .unwrap()
}

/// The server that answered and its model, once asked: the first model it
/// lists, unless one is set.
static SERVER: Mutex<Option<(String, String)>> = Mutex::new(None);

/// The servers' base URLs, the first that answers wins: `TEMINO_LLM_URL`
/// (`off` for none), else the provider's, or for Custom the `llm_url`
/// setting, which may list several (one on the LAN, then over a VPN). None
/// when off.
fn configured() -> Option<Vec<String>> {
    let urls = match std::env::var("TEMINO_LLM_URL").ok().filter(|url| !url.is_empty()) {
        Some(url) => url,
        None => match chosen() {
            provider if provider.is("custom") => crate::setting("llm_url").unwrap_or_default(),
            provider => provider.url.to_owned(),
        },
    };
    let urls: Vec<String> = urls
        .split([',', ' '])
        .filter(|url| !url.is_empty() && *url != "off")
        .map(|url| url.trim_end_matches('/').to_owned())
        .collect();
    (!urls.is_empty()).then_some(urls)
}

/// Who answers, to show beside an answer: the provider, then the model
/// last found on it (a custom server's is known once it has been asked).
pub fn source() -> String {
    let provider = chosen().name;
    match SERVER.locked().as_ref() {
        Some((_, model)) => format!("{provider} · {model}"),
        None => provider.to_owned(),
    }
}

/// Asks for the server and its model again: after its address or key
/// changed, or a call to it failed.
pub fn forget_model() {
    *SERVER.locked() = None;
}

pub fn enabled() -> bool {
    configured().is_some()
}

/// The base URL to call and the model to ask for: the first configured
/// server that answers.
fn server() -> Result<(String, String), String> {
    let urls = configured().ok_or("no model server")?;
    let mut cached = SERVER.locked();
    if let Some((base, model)) = cached.as_ref().filter(|(base, _)| urls.contains(base)) {
        return Ok((base.clone(), model.clone()));
    }
    let mut error = String::new();
    for base in urls {
        match model(&base) {
            Ok(model) => {
                *cached = Some((base.clone(), model.clone()));
                return Ok((base, model));
            }
            Err(e) => error = e,
        }
    }
    Err(error)
}

fn model(base: &str) -> Result<String, String> {
    let listed = curl(&format!("{base}/models"), None, 3)?;
    let provider = chosen();
    if let Some(model) = crate::setting(&provider.model_setting()).filter(|model| !model.is_empty()) {
        return Ok(model);
    }
    if !provider.model.is_empty() && base == provider.url {
        return Ok(provider.model.to_owned());
    }
    Ok(model_ids(&listed)?.swap_remove(0))
}

/// Every model the provider lists, by name, for Settings to pick from:
/// from the first configured server that answers. Blocks.
pub fn models() -> Result<Vec<String>, String> {
    let urls = configured().ok_or("no model server")?;
    let mut error = String::new();
    for base in urls {
        match curl(&format!("{base}/models"), None, 5).and_then(|listed| model_ids(&listed)) {
            Ok(ids) => return Ok(ids),
            Err(e) => error = e,
        }
    }
    Err(error)
}

/// The names in an OpenAI-style model list (`{"data":[{"id":…},…]}`), in
/// its order; never empty.
fn model_ids(listed: &str) -> Result<Vec<String>, String> {
    let list = json::parse(listed).ok_or("unreadable model list")?;
    let data = list.get("data").map(|data| data.array()).unwrap_or_default();
    let ids: Vec<String> = data.iter().filter_map(|model| model.str_at("id")).map(str::to_owned).collect();
    if ids.is_empty() {
        return Err("the server lists no models".to_owned());
    }
    Ok(ids)
}

/// Models found to think before they answer: asked for a short reply, they
/// spent the whole limit reasoning and said nothing. From then on they get
/// THINKING_ROOM more tokens than the answer needs.
static THINKERS: Mutex<Vec<String>> = Mutex::new(Vec::new());
const THINKING_ROOM: u32 = 2000;

/// The model's answer to `prompt` under `system`, trimmed: about
/// `max_tokens` long at most. A model that thinks first is asked again,
/// once, with room for it.
pub fn complete(system: &str, prompt: &str, max_tokens: u32) -> Result<String, String> {
    chat(system, &[], prompt, max_tokens)
}

/// `complete`, with the conversation so far before `prompt`: earlier
/// (request, reply) turns, oldest first.
pub fn chat(system: &str, history: &[(String, String)], prompt: &str, max_tokens: u32) -> Result<String, String> {
    let (base, model) = server()?;
    let thinks = THINKERS.locked().contains(&model);
    let room = if thinks { THINKING_ROOM } else { 0 };
    let messages = Messages { system, history, prompt };
    if let Some(text) = ask(&base, &model, &messages, max_tokens + room)? {
        return Ok(text);
    }
    if !thinks {
        THINKERS.locked().push(model.clone());
        if let Some(text) = ask(&base, &model, &messages, max_tokens + THINKING_ROOM)? {
            return Ok(text);
        }
    }
    Err("the model gave no answer".to_owned())
}

/// What a request says: the instructions, the turns before, the new one.
struct Messages<'a> {
    system: &'a str,
    history: &'a [(String, String)],
    prompt: &'a str,
}

/// One request; None when the model answered nothing.
fn ask(base: &str, model: &str, messages: &Messages, max_tokens: u32) -> Result<Option<String>, String> {
    let url = format!("{base}/chat/completions");
    let switch = no_thinking(base);
    let sent = curl(&url, Some(&body(model, messages, max_tokens, switch)), 60);
    // A model that can't stop thinking refuses the switch: ask it plainly.
    let sent = match sent {
        Err(error) if !switch.is_empty() && refused(&error) => {
            curl(&url, Some(&body(model, messages, max_tokens, "")), 60)
        }
        sent => sent,
    };
    answer(&sent.inspect_err(|_| forget_model())?)
}

/// What keeps a model at `base` from thinking first. Thinking models
/// otherwise spend the whole limit reasoning and answer nothing. Each API
/// has its own switch, and a hosted one refuses another's.
fn no_thinking(base: &str) -> &'static str {
    match PROVIDERS.iter().find(|p| !p.url.is_empty() && p.url == base) {
        Some(hosted) => hosted.no_thinking,
        None => TEMPLATE_THINKING_OFF,
    }
}

/// Whether curl's error says the server turned the request itself down
/// (400, 422), rather than the key, the model's name or the network.
fn refused(error: &str) -> bool {
    error.ends_with("error: 400") || error.ends_with("error: 422")
}

/// A chat completion request; `switch` is one of the thinking switches, or empty.
fn body(model: &str, messages: &Messages, max_tokens: u32, switch: &str) -> String {
    let message = |role: &str, content: &str| format!(r#"{{"role":"{role}","content":{}}}"#, quote(content));
    let mut all = vec![message("system", messages.system)];
    for (request, reply) in messages.history {
        all.push(message("user", request));
        all.push(message("assistant", reply));
    }
    all.push(message("user", messages.prompt));
    format!(
        r#"{{"model":{},"temperature":0.2,{switch}"max_tokens":{max_tokens},"messages":[{}]}}"#,
        quote(model),
        all.join(","),
    )
}

/// The answer in a chat completion's reply; None when it's empty, as when
/// the model's thinking used up the limit.
fn answer(reply: &str) -> Result<Option<String>, String> {
    let reply = json::parse(reply).ok_or("unreadable reply")?;
    let message = reply.get("choices").and_then(|c| c.array().first()).and_then(|c| c.get("message"));
    let message = message.ok_or("no answer in the reply")?;
    let text = message.str_at("content").unwrap_or_default();
    // Some templates still lead with an empty thought.
    let text = ["</think>", "<channel|>"].iter().fold(text, |text, end| text.rsplit(end).next().unwrap_or(text));
    Ok(Some(text.trim().to_owned()).filter(|text| !text.is_empty()))
}

/// POSTs JSON `body` to `url` with a bearer `key`.
pub fn post_with_key(url: &str, key: &str, body: &str, seconds: u32) -> Result<String, String> {
    request(url, Some(body), Some(key), seconds)
}

/// The provider's key, if it wants one: its own setting, else its usual
/// environment variable.
fn server_key() -> Option<String> {
    let provider = chosen();
    let set = crate::setting(provider.key_setting()).filter(|key| !key.is_empty());
    set.or_else(|| std::env::var(provider.key_env).ok().filter(|_| !provider.key_env.is_empty()))
        .filter(|key| !key.is_empty())
}

fn curl(url: &str, body: Option<&str>, seconds: u32) -> Result<String, String> {
    request(url, body, server_key().as_deref(), seconds)
}

/// GETs `url`, or POSTs JSON `body` to it, with a bearer `key` if given.
/// Everything goes to curl as a config on its stdin, so a key never shows
/// in the process list.
fn request(url: &str, body: Option<&str>, key: Option<&str>, seconds: u32) -> Result<String, String> {
    let quoted = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    let mut config = format!("url = {}\n", quoted(url));
    if let Some(key) = key {
        config.push_str(&format!("header = {}\n", quoted(&format!("Authorization: Bearer {key}"))));
    }
    if let Some(body) = body {
        config.push_str("header = \"Content-Type: application/json\"\n");
        config.push_str(&format!("data-binary = {}\n", quoted(body)));
    }
    let mut child = Command::new("curl")
        .args(["-fsS", "--max-time", &seconds.to_string(), "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(config.as_bytes());
    }
    // A server that never stops answering is cut off at the limit.
    let (status, stdout, stderr) =
        crate::limits::output(child, crate::limits::AI_REPLY).map_err(|e| format!("the reply: {e}"))?;
    if !status.success() {
        return Err(String::from_utf8_lossy(&stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// `text` as a JSON string.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Value;

    #[cfg(unix)]
    #[test]
    fn a_reply_that_never_ends_is_cut_off_at_the_limit() {
        // Before, the whole reply was gathered in memory, however long.
        let error = request("file:///dev/zero", None, None, 30).unwrap_err();
        assert!(error.starts_with("the reply: more than"), "{error}");
    }

    #[test]
    fn a_reply_that_is_all_thinking_counts_as_no_answer() {
        let said = r#"{"choices":[{"message":{"content":" API logs\nTailing prod "}}]}"#;
        assert_eq!(answer(said), Ok(Some("API logs\nTailing prod".to_owned())));
        let thought = r#"{"choices":[{"finish_reason":"length","message":{"content":"","reasoning":"We need"}}]}"#;
        assert_eq!(answer(thought), Ok(None));
        let null = r#"{"choices":[{"message":{"content":null}}]}"#;
        assert_eq!(answer(null), Ok(None));
        assert_eq!(answer("<think>hm</think> Logs"), Err("unreadable reply".to_owned()));
        assert!(answer(r#"{"error":{"message":"no such model"}}"#).is_err());
    }

    #[test]
    fn each_server_gets_the_thinking_switch_its_api_takes() {
        assert_eq!(no_thinking("https://ai-gateway.vercel.sh/v1"), REASONING_OFF);
        assert_eq!(no_thinking("https://openrouter.ai/api/v1"), REASONING_OFF);
        // OpenAI turns down a parameter it doesn't know.
        assert_eq!(no_thinking("https://api.openai.com/v1"), "");
        assert_eq!(no_thinking("http://localhost:8080/v1"), TEMPLATE_THINKING_OFF);
        for switch in [REASONING_OFF, TEMPLATE_THINKING_OFF, ""] {
            let messages = Messages { system: "be \"brief\"", history: &[], prompt: "hi\nthere" };
            let body = json::parse(&body("m", &messages, 400, switch)).expect("valid JSON");
            assert_eq!(body.str_at("model"), Some("m"));
            assert_eq!(body.get("messages").unwrap().array()[1].str_at("content"), Some("hi\nthere"));
            assert_eq!(body.get("reasoning").is_some(), switch == REASONING_OFF);
        }
        assert!(refused("curl: (22) The requested URL returned error: 400"));
        assert!(!refused("curl: (22) The requested URL returned error: 401"));
        assert!(!refused("curl: (28) Operation timed out after 60001 milliseconds"));
    }

    #[test]
    fn earlier_turns_go_between_the_instructions_and_the_new_request() {
        let history = [("what's in here?".to_owned(), "ANSWER: two \"logs\"".to_owned())];
        let messages = Messages { system: "be brief", history: &history, prompt: "and the bigger one?" };
        let body = json::parse(&body("m", &messages, 400, "")).expect("valid JSON");
        let said: Vec<(Option<&str>, Option<&str>)> =
            body.get("messages").unwrap().array().iter().map(|m| (m.str_at("role"), m.str_at("content"))).collect();
        assert_eq!(
            said,
            [
                (Some("system"), Some("be brief")),
                (Some("user"), Some("what's in here?")),
                (Some("assistant"), Some("ANSWER: two \"logs\"")),
                (Some("user"), Some("and the bigger one?")),
            ]
        );
    }

    #[test]
    fn providers_keep_their_keys_apart() {
        let keys: Vec<_> = PROVIDERS.iter().filter(|p| p.takes_key()).map(|p| p.key_setting()).collect();
        assert_eq!(keys, ["llm_key_vercel", "llm_key_openai", "llm_key_openrouter", "llm_key"]);
        // Hosted ones have a server and a model; Custom brings its own.
        for p in PROVIDERS.iter().filter(|p| p.takes_key() && !p.is("custom")) {
            assert!(p.url.starts_with("https://") && !p.model.is_empty(), "{}", p.id);
        }
    }

    #[test]
    fn a_model_list_reads_as_its_names_in_order() {
        let listed =
            r#"{"object":"list","data":[{"id":"Qwen4-35B","object":"model"},{"object":"model"},{"id":"gemma"}]}"#;
        assert_eq!(model_ids(listed), Ok(vec!["Qwen4-35B".to_owned(), "gemma".to_owned()]));
        assert_eq!(model_ids(r#"{"data":[]}"#), Err("the server lists no models".to_owned()));
        assert_eq!(model_ids(r#"{"error":"nope"}"#), Err("the server lists no models".to_owned()));
        assert_eq!(model_ids("<html>"), Err("unreadable model list".to_owned()));
    }

    #[test]
    fn quoted_text_reads_back() {
        let text = "say \"hi\"\n\tC:\\ \u{1b}[31m é";
        assert_eq!(json::parse(&quote(text)), Some(Value::String(text.to_owned())));
    }

    #[test]
    fn every_control_character_is_escaped_so_requests_stay_json() {
        let text: String = (0u32..0x20).chain([0x7f, 0x2028, 0xfeff]).filter_map(char::from_u32).collect();
        let quoted = quote(&text);
        assert!(!quoted[1..quoted.len() - 1].chars().any(|c| (c as u32) < 0x20), "{quoted:?}");
        assert_eq!(json::parse(&quoted), Some(Value::String(text)));
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("\u{1}"), "\"\\u0001\"");
        // A request body built from quoted parts reads back part for part.
        let (system, prompt) = ("Answer in \"two\" lines.", "pane 1: cargo test\n\tFAILED\\ 終");
        let body = format!(
            r#"{{"messages":[{{"role":"system","content":{}}},{{"role":"user","content":{}}}]}}"#,
            quote(system),
            quote(prompt)
        );
        let body = json::parse(&body).unwrap();
        let messages = body.get("messages").unwrap().array();
        assert_eq!(messages[0].str_at("content"), Some(system));
        assert_eq!(messages[1].str_at("content"), Some(prompt));
    }

    #[test]
    fn each_provider_keeps_its_model_under_its_own_setting() {
        let models: Vec<String> = PROVIDERS.iter().map(|p| p.model_setting()).collect();
        assert_eq!(models, ["llm_model", "llm_model_vercel", "llm_model_openai", "llm_model_openrouter", "llm_model"]);
        // Off asks for no key, but has a place to look for one.
        let off = PROVIDERS[0];
        assert!(off.is("off") && !off.takes_key());
        assert_eq!(off.key_setting(), "llm_key");
        // Ids are what the settings file stores: each names one provider.
        for p in PROVIDERS {
            assert_eq!(PROVIDERS.iter().filter(|q| q.is(p.id)).count(), 1, "{}", p.id);
        }
        assert_eq!(PROVIDERS.map(|p| p.id), ["off", "vercel", "openai", "openrouter", "custom"]);
    }
}
