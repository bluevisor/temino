# The wall display

Settings ▸ Wall Display, `temino display user@host`, or `display=user@host` in
the settings file sends the state of this Mac's Claude Code, Codex and OpenCode sessions
to another machine over ssh, for a screen on the wall. macOS only, off unless set, and only while Temino runs.
`temino display off` stops it.

On the other side, ssh runs a program called `temino-display`, which you provide:
it gets one line of JSON on stdin whenever something changes, and at least every
3 seconds, and keeps the newest. Treat a line as data, never as shell text. Best
is a key that can do only that (`command="…"` and `restrict` in
`authorized_keys`). See a line with `temino display-feed --once`;
`display-feed --send` sends without a window.

**Being found:** a display that announces itself with Bonjour as
`_temino-display._tcp`, with its ssh port, shows up in Settings and in
`temino display find`; `user=` in its TXT record says who to sign in as. On a
Pi, that is one file, `/etc/avahi/services/temino-display.service`:

```xml
<?xml version="1.0" standalone='no'?>
<!DOCTYPE service-group SYSTEM "avahi-service.dtd">
<service-group>
  <name replace-wildcards="yes">Wall display (%h)</name>
  <service>
    <type>_temino-display._tcp</type>
    <port>22</port>
    <txt-record>user=me</txt-record>
  </service>
</service-group>
```

Anyone on the network can announce one, so nothing is sent until you pick it,
and picking it trusts it: the first connection keeps its ssh host key, and one
that changes later is refused. To check the key first, connect once with `ssh`
yourself; an address you type in has to be one `ssh` already knows.

| Setting | |
|---|---|
| `display` | `user@host`; empty or `off` for none |
| `display_picked` | the address picked in Settings from the ones found |
| `display_last` | the address turned off, for turning it on again |
| `display_key` | a private key used for this alone, e.g. `~/.ssh/wall`; else ssh's own setup |
| `display_wifi` | `on` sends the name of the Wi-Fi network. macOS tells it only to an app with Location permission, so Temino asks for that; programs you run in Temino then have it too |
| `display_github` | a GitHub account `gh` is signed in to: its year of squares, asked hourly |
| `display_ci` | a GitHub account whose self-hosted runners to show, asked every minute |
| `display_ci_boxes` | `NAME=prefix,…`: the machines, by how their runners' names start |
| `display_ci_vm` | `NAME=key file,user@host,port`: a machine that is on when that port is open |
| `display_ci_load` | `NAME=key file,user@host,command;…`: how to ask those machines for their CPU, memory and disk. One without a runner is shown too, by whether it answers; one that answers but wants a person to log in (a Tailscale check, a refused key) says NEEDS LOGIN, not DOWN |

**Sent:** session titles, project names, tool names, short descriptions, file
names, model and effort, your plan's name, token counts, an estimated API cost, plan limits, a
GitHub count per day, whether CI machines are up, the repositories, jobs and steps
they are busy with and whether they build, render or copy besides, which long jobs are
going on (the tool, the project, the times and how many tests are done), and the Mac's
CPU, memory, disk, network speed, temperature and fans, with an hour of history, the
Mac's name, and the Wi-Fi network's name if you turn that on. **Never sent:** prompts,
commands, tool output, full paths or keys.

**Which sessions:** every open one, up to 12, the newest prompt first; over that,
working ones are kept, then the newest. `active` counts those at work or done within
the hour. One that finished longer ago says IDLE instead of YOUR TURN.

**Codex and OpenCode:** each keeps its own records, and none says which window shows
what. `codex.rs` finds a window's transcript (`~/.codex/sessions`) by the process that
holds it open: the window, or the server that windows share, and then by folder.
`opencode.rs` reads OpenCode 2's database with `/usr/bin/sqlite3`, read-only, and takes
the session last looked at in the window's folder; two windows in one folder can so be
swapped. If the database can't be read, the window still gets a row. Their subagents
have no boxes, and their tokens are not in the usage panel, which is about the Claude
plan. Codex names its plan; who pays for OpenCode is not claimed.

**Long jobs:** test runs, builds, lint, installs, big copies and renders with the usual
tools (cargo, xcodebuild, swift, vitest, playwright, next, npm, docker, rsync, ffmpeg and
more), started by a session or not; nothing that serves or watches. Few tools say how far
they are, so the bar goes by how long the same job took the last few times. A test run
whose output goes to a file is read to count the tests done and failed; into a pipe,
that can't be seen.

**Plan or API:** Claude Code notes with each request whether it went by the account
you signed in to or by a key or token; the newest one decides, and an account
without a plan counts as billed by use. Before a session's first request, a key or a
cloud provider's switch in its environment decides. When it can't be told, nothing
is claimed. Use paid for beyond the plan's limits still shows as the plan.

**Context:** the percentage is of the size at which Claude Code compacts the
conversation, the same as in its own status line: 400K on current models unless you
set another with `/autocompact`, not the 1M they can hold. A size given for one launch
(`--autocompact`, `CLAUDE_CODE_AUTO_COMPACT_WINDOW`) or in a project's own settings is
not seen. The sizes per model come from a table Claude Code keeps in `~/.claude.json`
(`window.rs`).

**How it works:** `src/display/mod.rs` watches the setting and starts
`temino display-feed` (`feed.rs`) and ssh; a dropped connection is tried again
after 10 seconds, and `display.lock` keeps a second Temino from sending too.
Claude Code's transcripts are read from `~/.claude/projects`, only what was appended.
API prices are in `price.rs`: update them when they change.
