# tersh

A small, fast terminal that can show rich content. You get images, video, markdown
with LaTeX, Plotly charts, SVG, HTML and whole Jupyter notebooks, drawn as
cards over the text grid and kept in step with it. tersh has no tabs or
splits; use tmux for those.

- **Fast core:** Rust PTY host (`portable-pty` and `alacritty_terminal`) with
  a canvas grid renderer in a Tauri webview, conforming to Unix TTY and VT stream protocols.
- **Rich cards:** programs send JSON over an escape sequence or a local
  socket, and tersh renders it as a card over the cells it names.
- **Ecosystem-wide colors:** 24-bit Truecolor and 256 colors with automatic `CLICOLOR`,
  comprehensive `LS_COLORS`, pager defaults (`LESS=-R`), and highlighted man pages out of the box.
- **Your terminal, your way:** a commented config with themes, keybindings,
  your own CSS and JavaScript plugins. Changes apply when you save.
- **Editor-aware:** a Neovim plugin pins cards to buffer lines and keeps them
  in place as you scroll, edit and split. It also works inside tmux.

## Install

One installer, [`install`](install), for every OS. It is both a shell script
and a PowerShell script:

```sh
# macOS and Linux (x86_64, arm64)
curl -fsSL https://raw.githubusercontent.com/shawal-mbalire/tersh/main/install | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/shawal-mbalire/tersh/main/install | iex
```

It installs everything for the current user:

- **The app:** an AppImage plus a desktop entry on Linux, `tersh.app` in
  Applications on macOS, a per-user installer and a Start menu entry on
  Windows. `tersh` is added to your PATH.
- **`tersh-show`**, the card CLI.
- **The Neovim plugin:** a lazy.nvim spec if you use lazy.nvim, a package
  otherwise. It's skipped if your config already has it.
- **tmux settings:** passthrough, focus events and `TERSH_SOCKET`, in a marked
  block. On macOS and Linux only.
- **carapace completions**, if you use carapace.

To skip parts, pass `--no-app`, `--no-nvim`, `--no-tmux` or `--no-completions`
(`… | sh -s -- --no-app`), or set `TERSH_NO_APP=1` and so on. Use
`TERSH_VERSION=vX.Y.Z` for a specific release. `tersh update` remembers what you
skipped. The platform scripts behind `install` are [`install.sh`](install.sh)
and [`install.ps1`](install.ps1).

### Updating

```sh
tersh update            # install the latest release
tersh update --check    # only check
```

Open tersh windows notice the new version and restart into it, keeping the
same directory and window size:

- **Shell idle at its prompt:** restarts straight away.
- **tmux or zellij running:** restarts straight away and re-attaches, since
  your sessions keep running.
- **Anything else running (an editor, a build):** waits until the shell is
  idle again, with a notification. The `restart` action
  (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F5</kbd>) restarts immediately.

Set `[update] auto_restart = false` to only be notified.

### Shell completions

tersh ships a [carapace](https://github.com/carapace-sh/carapace-bin) spec so
`tersh`, `tersh update --check`, `--cwd` (directories), `--size` and friends
complete in bash, zsh, fish, nushell and others. The installer drops it in
`~/.config/carapace/specs/tersh.yaml` when you have carapace set up; otherwise
copy `completions/tersh.yaml` there manually.

### Troubleshooting: blank or invisible window on Linux

tersh runs as a native Wayland client and uses WebKitGTK's DMA-BUF renderer.
That works on current compositors (tested on Hyprland), including hiding and
showing the window: tersh repaints whenever it is mapped again. Some GPU
drivers still mishandle DMA-BUF, which shows up as a blank, black or invisible
window. If that happens, turn the renderer off for tersh only:

```sh
WEBKIT_DISABLE_DMABUF_RENDERER=1 tersh
```

To make it stick, export the variable from your shell profile or your
compositor's environment (e.g. `env = WEBKIT_DISABLE_DMABUF_RENDERER,1` in
`hyprland.conf`) rather than editing `~/.local/bin/tersh`: the installer
rewrites that launcher on every install and update.

## Building from source

The repository has two halves: `backend/` is the Rust workspace (the terminal
core, its adapters, the desktop app and `tersh-show`) and `frontend/` is the
page, an Angular shell around a canvas renderer. [just](https://just.systems)
drives both. The frontend needs only [pnpm](https://pnpm.io) (12 or later;
its standalone install needs no Node.js): `pnpm install` also fetches the
pinned [bun](https://bun.sh), which runs the Angular compiler, Vite, Prettier,
the Tauri CLI and the tests (`bun test`). No Node.js is involved.

```sh
just setup               # pnpm install + cargo fetch
just dev                 # or: just build
just                     # every recipe, including clean, outdated, audit, version
```

Linux needs the WebKitGTK development packages. `scripts/setup-linux.sh`
installs them (dnf, apt or pacman); with `--toolbox` it sets up a Fedora
toolbox instead, for immutable systems or when you'd rather not install them on
the host, and prints how to build inside it. Install `tersh-show` with
`cargo install --path backend/show`.

### Profiling and memory

Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> (`toggle_profiler`) for an
overlay with paint time, key-to-screen latency, frames sent and skipped,
output throughput, parse and frame-build time, and the app's resident memory.
The same session counters are available over the socket
(`{"op":"stats"}`) and to plugins (`tersh.profile()`).

To profile the emulator alone, record a program's output and replay it:

```sh
script -q -f out.raw -c claude
cargo run --release -p tersh-adapters --example replay -- out.raw 120 40 --screen
```

It feeds the recording in 4 KiB reads with 10,000 lines of scrollback, as the
app does, so the time it prints includes scroll tracking once the scrollback
is full.

`cargo test -p tersh-adapters --test memory` checks for leaks: the heap stays
flat while scrollback churns, and returns to its baseline after many sessions
are opened and closed, even when the program ignores the hang-up and keeps
running. `frontend/src/__tests__/memory.test.ts` does the same for cards,
listeners and the profiler in the page.

## Configuration

On first run tersh writes `~/.config/tersh/config.toml`, a fully commented
template listing every option. To see or edit it, press
<kbd>Ctrl</kbd>+<kbd>,</kbd> in tersh (<kbd>Cmd</kbd>+<kbd>,</kbd> on macOS),
or open it directly:

```sh
$EDITOR ~/.config/tersh/config.toml      # macOS: ~/Library/Application Support/tersh/config.toml
```

Every key is optional. Everything hot-reloads, so there's nothing to restart:
saving `config.toml`, a theme, `style.css` or a plugin updates the open window
in place, and installing or removing a font is picked up too. Mistakes such
as a misspelled key, an unknown theme or a bad colour show up as a
notification instead of being silently ignored.

### Fonts

tersh bundles two fonts:

- **Sono:** the default text font.
- **Symbols Nerd Font Mono** (Nerd Fonts 3.4): used only for icon codepoints.

Nerd Font icons (Powerline, devicons, Material Design, codicons, ...) work
with any `font.family`, whether or not you have a Nerd Font installed, and
even if yours is an older v2 build that lacks the v3 icons. kitty does the
same thing.

```toml
shell = "/usr/bin/fish"
theme = "tokyo-night"

[font]
family = "'Sono Variable', monospace"           # Sono is bundled and the default
size = 13

[window]
padding = 12
opacity = 0.9

[cursor]
shape = "beam"
blink = true

[keybindings]
"ctrl+shift+k" = "none"                       # give the key back to programs
"alt+left" = { send = "\u001bb" }             # type text into the shell
"ctrl+shift+g" = { send = "git status\r" }
```

Colours, font, padding, opacity, cursor and keybindings change live. `shell`,
`args`, `env` and `scrollback` apply to new windows.

| File                               | Purpose                                                    |
| ---------------------------------- | ---------------------------------------------------------- |
| `~/.config/tersh/config.toml`      | settings                                                   |
| `~/.config/tersh/themes/NAME.toml` | your themes                                                |
| `~/.config/tersh/style.css`        | CSS over the built-in styles (cards, cursor, toasts, ...)  |
| `~/.config/tersh/plugins/`         | JavaScript plugins, see [docs/plugins.md](docs/plugins.md) |

### Themes

| Family      | Themes                                                                              |
| ----------- | ----------------------------------------------------------------------------------- |
| tersh       | `tersh` (default), `tersh-light`                                                    |
| Catppuccin  | `catppuccin-mocha`, `catppuccin-macchiato`, `catppuccin-frappe`, `catppuccin-latte` |
| Tokyo Night | `tokyo-night`, `tokyo-night-storm`, `tokyo-night-moon`, `tokyo-night-day`           |
| Rosé Pine   | `rose-pine`, `rose-pine-moon`, `rose-pine-dawn`                                     |
| Gruvbox     | `gruvbox-dark`, `gruvbox-light`                                                     |
| Solarized   | `solarized-dark`, `solarized-light`                                                 |
| GitHub      | `github-dark`, `github-light`                                                       |
| Others      | `nord`, `dracula`, `one-dark`, `kanagawa`, `everforest-dark`                        |

Names are forgiving: `tokyonight`, `TokyoNight` and `tokyo-night` are the same
theme, and a family name such as `catppuccin`, `gruvbox` or `rosepine` picks
its usual variant.

```toml
theme = "catppuccin-macchiato"
```

To adjust a theme, override some of its keys:

```toml
[theme]
name = "nord"
background = "#20242c"
palette = ["#3b4252", "#ff6b6b"]   # replaces ANSI 0 and 1 only
```

To make your own theme, create `themes/NAME.toml` with the same keys. Its
`name` key is the theme it extends. A file named after a built-in theme
restyles that theme.

```toml
# ~/.config/tersh/themes/midnight.toml
name = "tokyo-night"
background = "#0b0c10"
accent = "#ff9e64"
```

Cards, notebooks and ANSI-coloured output use the theme as well. These CSS
variables are available to `style.css` and to plugins: `--bg`, `--bg-solid`,
`--fg`, `--accent`, `--cursor`, `--selection`, `--ansi-0` to `--ansi-15`,
`--card-bg`, `--card-border`, `--code-bg`, `--font-family` and `--font-size`.
`<html data-theme-kind="light|dark">` lets you style light and dark themes
separately.

```css
/* style.css */
.card {
  border-radius: 10px;
  border-color: var(--accent);
}
#cursor.shape-block {
  border-radius: 2px;
}
```

### Keybindings and actions

| Default (macOS: <kbd>Cmd</kbd>)                              | Action                                |
| ------------------------------------------------------------ | ------------------------------------- |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> / <kbd>V</kbd> | `copy` / `paste`                      |
| <kbd>Ctrl</kbd>+<kbd>=</kbd> / <kbd>-</kbd> / <kbd>0</kbd>   | `zoom_in` / `zoom_out` / `zoom_reset` |
| <kbd>Shift</kbd>+<kbd>PageUp</kbd> / <kbd>PageDown</kbd>     | `scroll_page_up` / `scroll_page_down` |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd>                | `clear_cards`                         |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd>                | `reload_config`                       |
| <kbd>Ctrl</kbd>+<kbd>,</kbd>                                 | `open_config`                         |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>                | `toggle_profiler`                     |

`scroll_top` and `scroll_bottom` are also available. Plugins can add actions
(for example `myplugin.toggle`) that you bind the same way. Combos are written
as `ctrl+alt+shift+meta+KEY`, using the key's name: `enter`, `escape`,
`pageup`, `f5`, `plus`, and so on.

## Rich cards

From the shell:

```sh
tersh-show plot.png                 # inline, below the prompt
tersh-show --rows 20 notes.md       # reserve 20 rows
tersh-show analysis.ipynb           # notebooks float over the terminal
tersh-show --float fig.json         # a Plotly figure
some-command | tersh-show -k markdown -
```

Any program can do the same by writing `ESC ] 7701 ; <json or base64 json> BEL`,
or by sending JSON lines to `$TERSH_SOCKET`. See
[docs/protocol.md](docs/protocol.md).

### Neovim

The plugin in `nvim/` attaches cards to buffer lines. They reserve
blank virtual lines and follow the line through scrolling, edits, folds,
splits and tmux panes. Notebooks open as Jupyter-style cells: code you
edit with its outputs below, rendered markdown, `In`/`Out` prompts and
Jupyter's command-mode keys (Esc, then `a`, `b`, `dd`, `m`, `y`, …).
Shift-Enter runs cells on a Jupyter kernel (found in your project, or
provided by `uv`), with outputs streaming in. Markdown
files get a live preview beside the source, and images, video, SVG and HTML
open rendered.

```lua
-- lazy.nvim
{ "shawal-mbalire/tersh", main = "tersh", lazy = false, opts = {} }
```

`:checkhealth tersh` reports whether Neovim can reach tersh.

| Command                | What it does                                                    |
| ---------------------- | --------------------------------------------------------------- |
| `:[N]TershShow [file]` | show a file (default: the one under the cursor) below this line |
| `:TershPreview`        | toggle a live rendered preview of the buffer                    |
| `:TershClose[!]`       | close cards on this line (`!`: all)                             |

Opening a markdown, image, video, SVG or HTML file renders it straight
away; `:TershPreview` toggles back to the source. Turn this off
with `auto_preview = {}`. Other plugins can use the Lua API
(`require("tersh").attach{...}`, `update`, `close`, `attach_window`), for
example to show cell outputs under code. See [docs/neovim.md](docs/neovim.md).

### Building on tersh

Other programs can use the cards too: Neovim plugins through the Lua API, web
servers and any language through `tersh-show --serve` (HTTP), and web pages
through [`@tersh/cards`](frontend/packages/cards), the renderers as a standalone
package. See [docs/building-on-tersh.md](docs/building-on-tersh.md), and
[`examples/demos`](examples/demos) for a video in a tmux pane and a notebook
in Neovim.

### tmux

tersh relies on tmux for tabs, panes and sessions. Add this to `tmux.conf`:

```tmux
set -g allow-passthrough on                  # let card escape sequences through
set -g focus-events on                       # hide cards of panes in background windows
set -ga update-environment " TERSH_SOCKET"   # use the faster socket in new panes
```

## Development

[FEATURES.md](FEATURES.md) lists every feature with its status on Linux, macOS
and Windows. It is the checklist the cross-platform test suite is built from.

The code uses a hexagonal (ports and adapters) layout: a pure domain
(`backend/domain`, `frontend/src/domain`), use cases and ports
(`backend/application`, `frontend/src/ports`), and adapters for the PTY, emulator, socket,
filesystem, Angular and Tauri (`backend/adapters`, `frontend/src/adapters`, `backend/desktop`).
Each side picks its adapters in one place (`backend/desktop/src/compose.rs`,
`frontend/src/providers.ts`), so any of them can be swapped.
See [docs/architecture.md](docs/architecture.md).

```sh
just check          # typecheck, all tests (page, Rust, Neovim plugin), Prettier and clippy
just clean          # remove build output; `just distclean` also drops node_modules
```

## Credits

tersh is built on the work of these projects. Thank you to their authors and
contributors. [Alacritty](https://github.com/alacritty/alacritty),
[Tauri](https://tauri.app), [Angular](https://angular.dev) and
[kitty](https://sw.kovidgoyal.net/kitty/) are its major inspirations; kitty
contributes no code, but tersh speaks its keyboard protocol and borrows its
idea of a terminal that shows more than text.

| Component                                                                                                                | Used for                                                      | License                             |
| ------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------- | ----------------------------------- |
| [alacritty_terminal](https://github.com/alacritty/alacritty) and [vte](https://github.com/alacritty/vte)                 | Terminal emulation: escape-sequence parsing, grid, scrollback | Apache-2.0 (vte: Apache-2.0 or MIT) |
| [portable-pty](https://github.com/wezterm/wezterm) from WezTerm                                                          | Pseudo-terminals on Linux, macOS and Windows                  | MIT                                 |
| [Tauri](https://github.com/tauri-apps/tauri)                                                                             | The desktop window, webview and IPC                           | Apache-2.0 or MIT                   |
| [Angular](https://github.com/angular/angular)                                                                            | The page's shell and dependency injection                     | MIT                                 |
| [Sono](https://github.com/sursly/sono) by the Sono Project Authors, via [Fontsource](https://fontsource.org)             | The bundled default font                                      | SIL OFL 1.1                         |
| [marked](https://github.com/markedjs/marked)                                                                             | Markdown cards                                                | MIT                                 |
| [KaTeX](https://github.com/KaTeX/KaTeX) with [marked-katex-extension](https://github.com/UziTech/marked-katex-extension) | Maths in cards                                                | MIT                                 |
| [highlight.js](https://github.com/highlightjs/highlight.js)                                                              | Syntax highlighting in code cards                             | BSD-3-Clause                        |
| [Plotly.js](https://github.com/plotly/plotly.js)                                                                         | Plot cards                                                    | MIT                                 |
| [DOMPurify](https://github.com/cure53/DOMPurify)                                                                         | Sanitising HTML in cards                                      | MPL-2.0 or Apache-2.0               |

tersh also uses [serde](https://serde.rs), [toml](https://github.com/toml-rs/toml),
[anyhow](https://github.com/dtolnay/anyhow) and other crates and npm packages
listed in `backend/Cargo.lock` and `frontend/pnpm-lock.yaml`, each under its own license.
tersh itself is [MIT licensed](LICENSE.txt); third-party notices are in [THIRD-PARTY.txt](THIRD-PARTY.txt).
