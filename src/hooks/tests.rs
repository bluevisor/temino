use super::*;

fn said(agent: &str, payload: &str) -> Option<(Said, Option<String>)> {
    let event = translate(agent, &json::parse(payload).expect("payload is JSON"))?;
    Some((event.said, event.message))
}

#[test]
fn claude_code_events() {
    assert_eq!(said("claude", r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#), Some((Said::Working, None)));
    assert_eq!(
        said(
            "claude",
            r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"rm -rf\n target"}}"#
        ),
        Some((Said::Waiting, Some("Wants to use Bash: rm -rf target".into())))
    );
    assert_eq!(
        said(
            "claude",
            r#"{"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which one?"}]}}"#
        ),
        Some((Said::Waiting, Some("Which one?".into())))
    );
    assert_eq!(
        said(
            "claude",
            r#"{"hook_event_name":"Notification","notification_type":"permission_prompt","message":"Claude needs your permission to use Bash"}"#
        ),
        Some((Said::Waiting, Some("Claude needs your permission to use Bash".into())))
    );
    // A minute's idle reminder after a turn is no news.
    assert_eq!(said("claude", r#"{"hook_event_name":"Notification","notification_type":"idle_prompt"}"#), None);
    assert_eq!(said("claude", r#"{"hook_event_name":"Stop"}"#), Some((Said::Done, None)));
    assert_eq!(said("claude", r#"{"hook_event_name":"StopFailure","error":"rate_limit"}"#), Some((Said::Done, None)));
    assert_eq!(said("claude", r#"{"hook_event_name":"SessionStart"}"#), None);
    // Cursor runs Claude Code's settings hooks too, with its own events.
    assert_eq!(said("claude", r#"{"hook_event_name":"stop","cursor_version":"1"}"#), None);
}

#[test]
fn codex_events() {
    let event = translate(
        "codex",
        &json::parse(r#"{"hook_event_name":"UserPromptSubmit","session_id":"s1","cwd":"/src/app","prompt":"go"}"#)
            .unwrap(),
    );
    assert_eq!(
        event,
        Some(Event { said: Said::Working, message: None, session: Some("s1".into()), cwd: Some("/src/app".into()) })
    );
    assert_eq!(said("codex", r#"{"hook_event_name":"Interrupt"}"#), Some((Said::Stopped, None)));
    assert_eq!(said("codex", r#"{"hook_event_name":"Stop"}"#), Some((Said::Done, None)));
    // Its background memory agent runs the same hooks.
    assert_eq!(said("codex", r#"{"hook_event_name":"Stop","cwd":"/Users/a/.codex/memories"}"#), None);
}

#[test]
fn gemini_and_cursor_events() {
    assert_eq!(said("gemini", r#"{"hook_event_name":"BeforeAgent"}"#), Some((Said::Working, None)));
    assert_eq!(
        said(
            "gemini",
            r#"{"hook_event_name":"Notification","notification_type":"ToolPermission","message":"Run ls?"}"#
        ),
        Some((Said::Waiting, Some("Run ls?".into())))
    );
    assert_eq!(said("gemini", r#"{"hook_event_name":"AfterAgent"}"#), Some((Said::Done, None)));
    assert_eq!(said("cursor", r#"{"hook_event_name":"beforeSubmitPrompt"}"#), Some((Said::Working, None)));
    assert_eq!(said("cursor", r#"{"hook_event_name":"stop","status":"completed"}"#), Some((Said::Done, None)));
    assert_eq!(said("cursor", r#"{"hook_event_name":"stop","status":"aborted"}"#), Some((Said::Stopped, None)));
    let cursor = translate(
        "cursor",
        &json::parse(r#"{"hook_event_name":"stop","conversation_id":"c9","workspace_roots":["/w"]}"#).unwrap(),
    )
    .unwrap();
    assert_eq!((cursor.session.as_deref(), cursor.cwd.as_deref()), (Some("c9"), Some("/w")));
    assert_eq!(said("nobody", r#"{"hook_event_name":"Stop"}"#), None);
}

fn candidate(window: u32, pane: u64, cwd: &str, entered: Option<f64>) -> Candidate {
    Candidate { window, pane, cwd: cwd.into(), entered }
}

#[test]
fn codex_sessions_find_their_pane() {
    let panes =
        [candidate(1, 3, "/a", Some(400.0)), candidate(1, 5, "/a", Some(90_000.0)), candidate(2, 7, "/b", Some(200.0))];
    // A new turn: the pane in its folder you just pressed Enter in.
    assert_eq!(pick(&panes, Some("/a"), None, true), Some((1, 3)));
    assert_eq!(pick(&panes, Some("/b"), Some((1, 3)), true), Some((2, 7)));
    // Not a new turn, two in its folder: only the environment's pane, if
    // it's one of them, settles it.
    assert_eq!(pick(&panes, Some("/a"), None, false), None);
    assert_eq!(pick(&panes, Some("/a"), Some((1, 5)), false), Some((1, 5)));
    // A folder no pane is in: any pane running it.
    assert_eq!(pick(&panes[2..], Some("/elsewhere"), None, false), Some((2, 7)));
    assert_eq!(pick(&[], Some("/a"), Some((1, 3)), true), None);
}
