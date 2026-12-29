# Temino

<img src="docs/icon.png" width="64" align="right" alt="">

An ADHD-friendly, GPU-accelerated modern terminal, designed for the AI age. Runs on [Haiku](https://www.haiku-os.org), Linux and macOS, drawn with Vulkan (Metal on macOS).

Temino works like [Warp](https://github.com/warpdotdev/warp): every command and
its output is a **block** you can select and copy, and commands are typed in a
real **editor** at the bottom of the window instead of the shell's line editor.
Full-screen programs (`less`, `vim`, `top`) get the whole window. On the
Haiku arm64 VM in UTM it renders on the Mac's GPU, through the Venus Vulkan
stack from [haiku-arm64-chromium](https://github.com/bluevisor/haiku-arm64-chromium/tree/main/gpu).

| Platform | Builds | Draws with |
|---|---|---|
| **Haiku** | arm64, x86_64 (`.hpkg`; 32-bit x86 from source) | Vulkan |
| **macOS** | Apple silicon, Intel (`.dmg`) | Metal |
| **Linux** | arm64, x86_64 (`.tar.gz`) | Vulkan |

Download the latest from [Releases](https://github.com/bluevisor/temino/releases/latest) or [temino.app](https://temino.app).

![The launch screen](docs/welcome.png)

![Blocks: a failed command, background output, a running loop](docs/blocks.png)

## What it does

- **Blocks.** Each command gets its own terminal grid, so output never mixes
  with prompts. A block's header shows where it ran (directory and git
  branch), how long it took and how it ended. Failed commands are marked red.
  Output that arrives while the prompt is idle (background jobs) gets its own
  block.
- **An editor for commands.** Syntax colors (known commands green, unknown
  red, flags, strings, variables), multi-line input (Shift+Enter), undo,
  word motions, selection, and fish-style **autosuggestions** from history.
- **AI mode.** Tab on an empty line switches the editor to plain words. Describe
  something to do ("rename example.jpg to example_backup.jpg") and the command
  lands in the editor to check before Enter runs it; ask a question and the
  answer shows in a block. It uses the model server in `llm_url`; with a
  [TypeSafe](https://typesafe.ai) key (`typesafe_key` in the settings file, or
  `TYPESAFE_API_KEY`) Jev decides command or answer first, from the request alone.
- **Completion and history.** Tab completes commands and paths in a menu;
  Ctrl+R searches history; Up/Down walks it.
- **A real terminal underneath.** The grid is
  [alacritty_terminal](https://crates.io/crates/alacritty_terminal): 256 and
  true colors, the alternate screen, mouse reporting, bracketed paste, OSC 52
  copy (not paste), color and size queries, and the
  [Kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/)
  for programs that ask for it (key presses; Temino doesn't see releases).
- **Desktop notifications.** When an agent starts waiting on you or
  finishes, or a program asks (OSC 9, 777 or 99), in a tab you can't see,
  the desktop says so. Settings ▸ Tabs turns them off.
- **Red when it costs.** The bar over a coding agent's pane is red while the
  agent pays per use with an API key instead of from a plan (Claude Code,
  Codex and Gemini CLI).
- **Titles that say what's going on.** With an AI provider on, each tab and
  each pane of a split is titled by what it's doing now, kept current as an
  agent or a long command moves along. Double-click a tab or a pane's row (or
  right-click ▸ Rename) to name it yourself: the box edits like any
  text field (click, drag, double-click a word, arrows, copy and paste). Your
  name stays, restarts included, until you clear it or right-click ▸ Use
  Automatic Tab Name.
- **Any monospaced font.** Settings ▸ Text ▸ Font steps through the ones
  installed; JetBrains Mono is built in.
- **Tabs and splits.** Each tab holds a tree of panes split side by side or
  stacked; drag a divider to resize or double-click it to give the panes
  equal room, zoom one pane to fill the tab, and new panes start in the
  current pane's directory. Tabs are listed down the left
  side once there is a second one, or across the top (Settings, or
  `TEMINO_TABS=top`).
- **Search the scrollback.** Cmd+F searches every block's output as you
  type (lowercase ignores case), marks the matches and scrolls to them;
  Enter or ↑ goes to the older match, Shift+Enter or ↓ to the newer one.
- **Themes from real machines.** Settings ▸ Theme steps through the screens
  of the Apple II, Macintosh, today's macOS, IBM PC, Commodore 64, Amiga 500, ZX Spectrum,
  DEC VT220, an SGI Indy, a NeXTstation and Windows PowerShell's console,
  each in its own palette. Ghostty theme files dropped into the
  `themes` folder (next to the settings) join the list.
- **Your own keys.** Every shortcut can be rebound in the `keys` file next to
  the settings (Settings ▸ Edit Key Bindings writes one listing each action):
  `ctrl+shift+t = new_tab`, `cmd+j = text:git status\r`, `cmd+k = ignore`.
  Saved changes apply at once.
- **Quick terminal** (macOS). A hotkey from any app brings Temino forward to
  the Space you're on, and hides it again: Settings ▸ Quick terminal, Ctrl+\`
  unless `quick_terminal=<keys>` in the settings file says otherwise.
- **Ligatures and images.** JetBrains Mono's ligatures (`->`, `!=`, `>=`, `===`),
  off in Settings ▸ Text if you'd rather not. Images print inline through the
  iTerm2 (`imgcat`) and Kitty graphics protocols, PNG, JPEG and GIF; on Vulkan
  (Linux, Haiku) they're drawn as a fine mosaic.
- **Output comes back.** Quitting keeps each pane's last 50 blocks, colors
  and all, and relaunching shows them above the new prompt
  (`restore_output=off` in the settings file turns that off). With several
  windows (Cmd+N), the first one's tabs come back; close it and the oldest
  one left keeps its tabs instead.
- **Settings in a tab.** Cmd+, opens them: theme, background color, text size,
  default shell, tab list position and updates; on macOS also how
  see-through the background is and whether the desktop behind it is
  blurred. On macOS frames render straight into the window's Metal layer.
- **GPU text.** Glyphs come from a 2048² atlas (fontdue) and are drawn as
  instanced quads; rounded rectangles, borders and shadows are a signed
  distance field shader. Box-drawing and block characters are drawn
  procedurally so they join across cells.

## Scripts and agents

The `temino` command drives the running Temino, from a shell, a script or a
coding agent. Inside a Temino pane it acts on that pane unless `--pane N`
(and `--window N`) say otherwise:

```sh
temino list                          # windows, tabs and panes, as JSON
temino new-tab --cwd ~/src/app npm test
temino split --down tail -f log.txt
temino run --wait make               # prints the output, exits with make's status
temino read --blocks 3               # the last three commands and their output
temino send 'git status'; temino keys Enter
temino keys ctrl+c
temino notify "Deploy" "finished"
```

`temino mcp` is the same as an [MCP](https://modelcontextprotocol.io) server
on stdin and stdout, so agents can open tabs and splits, run commands and read
their output, type and press keys, and notify you. For Claude Code:

```sh
claude mcp add temino -- temino mcp
# macOS: claude mcp add temino -- /Applications/Temino.app/Contents/MacOS/temino mcp
```

### Agents that tell Temino what they're doing

Temino reads what a coding agent is doing (working, waiting for you, done)
from its title and screen. Claude Code, Codex, Gemini CLI and Cursor's CLI can
tell it exactly instead, through their own hooks:

```sh
temino hooks install     # every one of them you have; `temino hooks` shows which are on
temino hooks uninstall   # and off again; name agents to pick: temino hooks install codex
```

Each hook runs `temino hook <agent>`, which tells the running Temino and
returns at once. Claude Code and Codex get it as a plugin, Gemini CLI as an
extension, Cursor in `~/.cursor/hooks.json`. Then:

- **Codex** runs no hook you haven't trusted: run `/hooks` in Codex once and
  trust Temino's. Its sessions run in a shared background server, so Temino
  finds a session's pane by the folder and the Enter you just pressed in it.
- **Cursor** has no hook for a question it asks you; its title says so instead,
  with `/status-indicators` on.
- Restart agents that are already running.

Notifications then say what the agent asks ("Wants to use Bash: rm -rf
build"), and a turn ends when the agent says so, not after a quiet spell.

### The API

Underneath is a Unix socket, `temino.sock` in the settings directory (or, when
that path is too long for a socket, in `$XDG_RUNTIME_DIR`), readable only by
you; each request is a line of JSON, `{"method": …, "params": {…}}`, and so
is each answer. `src/api.rs` lists the methods. As with tmux, anything running
as you can drive Temino; `api=off` in the settings file turns the socket off.

Settings ▸ Wall Display shows your Claude Code sessions on a screen on the
wall, through ssh, and finds the ones on your network (macOS;
[what it sends](docs/wall-display.md)).

## Keys

**Cmd** below is the shortcut modifier: Alt on Haiku (its Command key), ⌘ on
macOS, Ctrl+Shift (or Super) on Linux.

| Key | |
|---|---|
| Enter / Shift+Enter | run / new line |
| Tab on an empty line | switch between the shell and AI mode |
| Tab, Ctrl+Shift+Space, Ctrl+R, ↑ ↓ | complete, list every command, search history, browse history |
| → or End at the end of the line | accept the suggestion (Ctrl+→ one word) |
| Cmd+N, Cmd+T | new window (its tab opens where you are), new tab |
| Cmd+D / Cmd+E / Cmd+Shift+E | split the pane right / down / up |
| Option while dragging a divider | turn the split: side by side ↔ stacked |
| Double-click a divider | give the panes in that row or stack the same size |
| Cmd+W, Cmd+Q | close the pane (its tab with its last pane, the window with its last tab), quit |
| Cmd+[ / Cmd+], Cmd+Option+arrows | previous / next pane, the pane in that direction |
| Cmd+\` / Cmd+Shift+\` | the agent waiting on you longest / most recently; with none, the pane you were in before |
| Cmd+Enter | zoom the pane to the whole tab, and back |
| Cmd+Shift+I / Cmd+L / Cmd+Shift+L | mark the tab Important / Waiting / Later, or clear it (also in the tab's right-click menu); Cmd+\` skips Waiting and Later tabs, and typing in one clears its mark |
| Cmd+1…9 | the tab list's row with that number: a tab, or in the sidebar, where a split tab lists its panes, one of those panes (the numbers run on through each group); two quick presses pick 10 and up (Cmd+1 then Cmd+2 = 12). On Linux, where the desktop often keeps Super+1…9, it's Cmd+Alt+1…9 (Super+Alt, Command+Option on a Mac keyboard); Cmd+1…9 and Alt+1…9 also work |
| Cmd+B | hide / show the tab list |
| Cmd+\\ | the tab list compact (numbers only) or full, as the button at its bottom does |
| Ctrl+PageUp / PageDown, Ctrl+Tab / Ctrl+Shift+Tab | previous / next tab (on Haiku Ctrl+Tab stays the window switcher) |
| Cmd+C, Cmd+Shift+C, Cmd+V | copy (selection, else the selected block's output), copy the block's command, paste |
| Cmd+↑ / Cmd+↓ | select the previous / next block |
| Cmd+K, Ctrl+L | clear the blocks |
| Cmd+F, Cmd+G / Cmd+Shift+G | search the output, next / previous match |
| Cmd+= / Cmd+- / Cmd+0 | font size |
| Ctrl+C | interrupt the running program (at the prompt: clear the line) |
| Shift+PageUp / PageDown | scroll while a program runs |

Click a block to select it; drag over output to select text (double-click:
word, triple: line). Click a pane to focus it; middle-click a tab to close it.
On Linux a selection also goes to the primary selection, and middle-click
pastes it. Option (macOS) and Alt (Linux) are Meta for the shell.

Click a link in output to open it beside its pane, sliding in from the
right (macOS): a text file in an editor (Cmd+S saves, Cmd+F finds; RTF stays
rich), a web page in a browser, an image in a viewer (pinch to zoom).
Cmd+click opens it in the system's default app instead, as does a plain
click on Linux and Haiku. Folders and binaries always go to the system.

## How it works

```
 BWindow / BView  ──events──▶  core thread  ◀──bytes──  pty reader ◀── bash
 (src/haiku/shim.cpp)          (src/app/)                   │
        ▲                          │                        │ OSC 133 / 7 markers
        │ BBitmap copy             ▼                        ▼
        └──────────────  Vulkan offscreen frame  ◀──  blocks (one alacritty Term each)
                         (src/gpu.rs, Venus)            (src/session.rs)
```

- **Model, view, controller.** Each window's core thread keeps a model,
  draws views from it, and changes it only from controllers. The model is
  the tabs (`src/app/model.rs`, tested without a window), the panes'
  sessions and editors, and each pane's agent tracking
  (`src/pane/track.rs`). View state that can be thrown away and worked out
  again is kept apart: the window's `View`, `Size`, `Prefs` and
  `SettingsState` (`src/app/state.rs`), and each pane's `View`. The input
  handlers (`src/app/input.rs`, `src/pane/typing.rs`, `src/pane/mouse.rs`),
  the API and the phone remote are the controllers. A frame runs
  `App::update`, which brings up to date what changed on its own (agents'
  states, AI titles), and then `App::draw`, which changes nothing but view
  state. The window tests (`src/app/tests.rs`) run all of it with no GPU.
- **Shell integration.** bash starts with `--rcfile` pointing at
  [`src/shell/temino.bash`](src/shell/temino.bash). It sources the usual login
  files, then reduces the prompt to invisible OSC 133 markers (prompt start,
  prompt end, output start, done with exit status), OSC 7 for the working
  directory and OSC 6973 for PS2 continuations. Temino pulls these out of the
  byte stream and routes the bytes in between: output goes to the running
  block's grid, and the shell's echo of the command is dropped.
- **Sending commands.** Haiku's tty line discipline caps a canonical line at
  255 bytes (`MAX_CANON`), so commands go through readline in raw mode, bound
  so that Tab characters stay text.
- **Rendering.** Haiku has no Vulkan window-system integration, so each frame
  renders into an offscreen `B8G8R8A8` image, is copied into a host-visible
  buffer and handed to the window thread, which copies it into one of two
  `BBitmap`s and draws it. Linux and macOS use the same path, with a
  [winit](https://github.com/rust-windowing/winit) window and
  [softbuffer](https://github.com/rust-windowing/softbuffer) in place of the
  Be API (`src/platform/`); macOS draws the same scene through Metal
  (`src/metal.rs`, `src/macos/shim.m`) instead of Vulkan. On HiDPI screens the scene is drawn at the
  display's scale, glyphs rasterized at full resolution. Frames are drawn only when something changed (or a
  spinner or the caret blinks); a 980×640 frame takes about 1 ms on an M5 Pro
  through Venus.
- **No fork() on Haiku.** The shell is started with `load_image()`, through a
  `temino --pty-exec` helper that makes the session and controlling tty and
  then execs bash. On this Haiku build, fork() makes the parent's Venus memory
  mappings copy-on-write, which stalls the Venus command ring (Venus aborts)
  and hung the VM when the process exited. See the
  [driver note](https://github.com/bluevisor/haiku-arm64-chromium/blob/main/gpu/README.md).
  Linux and macOS start it the usual way, `openpty` and fork/exec.

## Building

### Linux and macOS

Rust, plus a Vulkan driver on Linux: Mesa or NVIDIA (tested on a Jetson AGX
Orin, Ubuntu 22.04, X11). macOS renders with Metal and needs only the Xcode
command-line tools; `macos/bundle.sh install` builds Temino.app and copies it
to /Applications.

```sh
cargo build --release
target/release/temino --selftest /tmp/frame.ppm
target/release/temino
```

On Linux, `linux/install.sh` (also in the release download, next to the
binary) puts Temino in `~/.local/bin` and adds it to the app menu with its
icon; `--system` installs to `/usr/local`, `--uninstall` removes it.

Settings live in `~/.config/temino` on Linux and `~/Library/Application
Support/Temino` on macOS. On macOS Temino prefers Homebrew's bash; the
system's bash 3.2 also works (the integration marks command output with a
DEBUG trap there, since PS0 needs bash 4.4).

### Haiku

On Haiku (tested on arm64, hrev60290) with Rust, a C++ compiler and a Vulkan driver
(`libvulkan.so.1` on the library path):

```sh
cargo build --release
target/release/temino --selftest /tmp/frame.ppm   # one offscreen frame, no window
target/release/temino
haiku/package.sh                                 # dist/temino-<version>-1-<arch>.hpkg
cp dist/temino-*.hpkg ~/config/packages/          # adds Temino to Deskbar
```

From a Mac, `haiku/deploy.sh` copies the tree to the VM (`HOST`, default
`haiku-dbg`), builds it there and starts it. For Intel Haiku, `haiku/cross.sh x86_64`
and `haiku/cross.sh x86` cross-compile in Docker (Haiku's R1/beta5 cross-compiler
image plus Rust nightly with `-Zbuild-std`, since the Haiku targets are tier 3) and
package on the VM: `dist/temino-<version>-1-x86_64.hpkg`, and
`dist/temino-<version>-1-x86_gcc2.hpkg` for 32-bit Haiku (built for its gcc 13 `x86`
secondary architecture). The Intel packages depend on the Vulkan loader and Mesa's
lavapipe software driver (`vulkan` + `mesa_lavapipe`, or `vulkan_x86` +
`mesa_x86_lavapipe` on 32-bit), since Haiku's repositories have no GPU Vulkan driver;
install them with `pkgman install temino-*.hpkg` so the dependencies come along.
Both were tested on R1/beta6 in QEMU. `haiku/keysend.cpp` posts key
presses to a window for scripted tests. After editing a shader, run
`shaders/build.sh` (needs `glslc`).

Set `TEMINO_TRACE=1` to log startup and frame stages to `trace.log` in the
settings directory (`~/config/settings/Temino` on Haiku). History, the shell
integration script and crash logs live in the same directory: `temino.log` notes each
launch, any failure, a frame the GPU lost (the window stays open and draws it again), a
crash (what killed it, with the stack on macOS) and a session that ended without quitting;
`crash.log` keeps the latest crash alone. A debug build also logs
window, tab and shell events there. `TEMINO_SHELL` picks another bash.
`TEMINO_CAPTURE=frame.ppm` saves every frame as it's drawn, for screenshots.

## Updates

Temino checks GitHub for a newer release once a day at launch, and from
Temino ▸ Check for Updates (Cmd+U). It downloads the build for your system and
swaps it in; the new version runs from the next launch. It replaces
Temino.app on macOS and the `temino` binary on Linux. On Haiku it replaces the
package in `~/config/packages` when you quit, because swapping the package
stops a running Temino. To turn off the daily check, switch it off in
Settings (or put `updates=off` in the `settings` file). Updates need `curl`.

## Releases

A release is tagged `v<version>` and titled `Temino <version>`. Its files:

| System | File | Built by |
|---|---|---|
| Mac, Apple silicon | `temino-<version>-macos-arm64.dmg` | `macos/bundle.sh` |
| Mac, Intel | `temino-<version>-macos-x86_64.dmg` | `macos/bundle.sh` |
| Linux, ARM64 | `temino-<version>-linux-arm64.tar.gz` | `linux/package.sh <binary> arm64` |
| Linux, x86_64 | `temino-<version>-linux-x86_64.tar.gz` | `linux/package.sh <binary> x86_64` |
| Haiku, arm64 | `temino-<version>-1-arm64.hpkg` | `haiku/package.sh` |
| Haiku, x86_64 | `temino-<version>-1-x86_64.hpkg` | `haiku/cross.sh x86_64` |

The updater picks its download by the end of these names (`src/update.rs`),
so a renamed file strands installed copies. The notes are one sentence on
what the release does for the user, a bullet per change, and a closing line
naming the files:

```
Temino <version> <does this for you>.

- **<Change>:** <what it does, in plain words>

**Downloads:** Mac (Apple silicon): `temino-<version>-macos-arm64.dmg`. Mac (Intel): `temino-<version>-macos-x86_64.dmg`. Linux: `temino-<version>-linux-x86_64.tar.gz` (x86_64), `temino-<version>-linux-arm64.tar.gz` (ARM64). Haiku: the `.hpkg` for your system.
```

## Analytics

The first time you run a build with analytics, Temino asks whether it may
share anonymous usage data to help improve the product. Nothing is counted
or sent before you answer yes, and you can change your mind at any time in
Settings ("Share anonymous usage data"). What a yes shares: a random
install id (hashed on the server, and gone after 40 days), the Temino
version, your OS, CPU architecture, default shell kind and GPU backend, and
counts of how features get used — launches, minutes in use, commands
finished, blocks, tabs and panes opened, AI questions, searches, viewer
opens, remote-control sessions, updates, settings changes and crashes.
Never commands, terminal content, file paths or file names, and nothing
tied to an account.

## Credits

- The rounded-rectangle and shadow shader math follows `rect_shader.wgsl`
  from Warp's UI framework (`warpui`, MIT).
- [alacritty_terminal](https://github.com/alacritty/alacritty) (Apache-2.0),
  [fontdue](https://github.com/mooman219/fontdue), [ash](https://github.com/ash-rs/ash),
  and on Linux and macOS winit, softbuffer and
  [arboard](https://github.com/1Password/arboard).
- [JetBrains Mono](https://www.jetbrains.com/lp/mono/) and
  [Noto Emoji](https://fonts.google.com/noto/specimen/Noto+Emoji) (SIL OFL 1.1), bundled;
  UI text uses the system's Noto Sans (Haiku), Ubuntu or DejaVu Sans (Linux)
  or Arial (macOS).

Temino is MIT licensed.
