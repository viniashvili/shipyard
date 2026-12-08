<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Shipyard">
</p>

<h1 align="center">Shipyard</h1>

<p align="center">
  A crew of AI agents for your codebase.<br>
  Describe a change. Shipyard specs it, plans it, builds it in parallel and proves it works.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/macOS-11%2B-111?logo=apple&logoColor=white" alt="macOS 11+">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%20%7C%20Arch-111?logo=linux&logoColor=white" alt="Linux: Ubuntu, Arch">
  <img src="https://img.shields.io/badge/Rust-Tauri-111?logo=rust&logoColor=white" alt="Rust + Tauri">
  <img src="https://img.shields.io/badge/agents-Claude%20Code-111?logo=anthropic&logoColor=white" alt="Claude Code">
</p>

<p align="center">
  <img src="docs/screenshots/board.png" alt="Shipyard board: runs on the slipway, awaiting inspection, ready to launch and launched">
</p>

## Why Shipyard

- **A real team, not one prompt.** A product manager writes the spec and acceptance criteria. An architect splits the work. Engineers build in parallel. A tester verifies every criterion with evidence.
- **Nothing lands without proof.** Each criterion passes, gets fixed and re-checked, or comes back to you. You confirm, waive or send it back.
- **Your working copy stays yours.** Every run works on its own git branch and worktrees. You review the result and press **Launch** to merge it.
- **Runs on your machine.** A native app for macOS and Linux with a local server. Agents use your existing Claude Code login.

<p align="center">
  <img src="docs/screenshots/run.png" alt="A run: agent calls, the pipeline from spec to verify, and verified acceptance criteria">
</p>

## Install

You need **git** and the **[Claude Code](https://docs.anthropic.com/en/docs/claude-code) CLI**, logged in.

### macOS app

1. Download `Shipyard_<version>_aarch64.dmg` from [Releases](https://github.com/viniashvili/shipyard/releases/latest) and drag **Shipyard** to Applications.
2. On first launch, **right-click → Open**. The app is signed ad hoc, not notarized.

The app bundles the server, the UI and the CLI. Apple silicon, macOS 11 or later.

### Linux app

New and still experimental: Ubuntu 22.04/24.04 and Arch-based distros (including Omarchy). Packages are on [Releases](https://github.com/viniashvili/shipyard/releases/latest).

- **Ubuntu / Debian:** `sudo apt install ./Shipyard_<version>_amd64.deb`
- **AppImage:** `chmod +x Shipyard_<version>_amd64.AppImage && ./Shipyard_<version>_amd64.AppImage`
- **Arch / Omarchy:** `sudo pacman -U shipyard-desktop-<version>-1-x86_64.pkg.tar.zst`, or build it: `git clone https://github.com/viniashvili/shipyard.git && cd shipyard/packaging/arch && makepkg -si`
- **From a checkout, any of the above:** `sh scripts/install-app-linux.sh` picks the right package type for your distro.

Build prerequisites (plus Rust and Node 20+):

```bash
# Ubuntu / Debian
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
# Arch / Omarchy
sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg xdotool rust nodejs npm
```

Notes:

- Data lives in `~/.agents-orchestrator`, as on macOS.
- `shipyard browser` needs Chrome, Chromium, Edge or Brave on your PATH.
- **Shipyard menu → Install Command Line Tool…** links `shipyard` into `~/.local/bin` on Linux (no root needed).
- **Wayland / Hyprland:** the app sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` automatically under Wayland unless you already set it (set it to `0` to opt out). If the window is still blank, launch with `GDK_BACKEND=x11 shipyard-desktop`. The app never sets `GDK_BACKEND` itself.

### Command line

From the app: **Shipyard menu → Install Command Line Tool…** links `shipyard` into `/usr/local/bin` (`~/.local/bin` on Linux).

Or build it from source (Rust and Node 20+):

```bash
git clone https://github.com/viniashvili/shipyard.git && cd shipyard
npm install && npm run build
cargo install --path crates/shipyard-cli
```

The app and the CLI share one server on port `4317` and one data folder, `~/.agents-orchestrator`.

## Quick start

```bash
cd ~/code/my-app
shipyard init                                # register the project
shipyard run "Add password reset by email"   # start a run
shipyard open                                # watch it in the UI
```

Or add the folder in the app and describe the change in the project's chat. The assistant answers questions from the code and proposes runs. Nothing starts until you press **Start**.

## How a run works

```
request → triage → spec → design → architecture → build ×N → integrate → review → verify → launch
                   ⏸ you approve                    parallel worktrees          ↻ fix until every criterion passes
```

Workflows are YAML and agents are Markdown, in the same format as Claude Code subagents. Use the built-ins, or write your own for a single project or for all of them.

<p align="center">
  <img src="docs/screenshots/library.png" alt="The library: built-in agents with model, effort, tools and role prompt">
</p>

## Build from source

```bash
npm install
npm run app:dev        # desktop app from source
npm run dist:mac       # → target/release/bundle/dmg/
npm run install:mac    # rebuild and install into /Applications
npm run dist:linux     # → target/release/bundle/{deb,appimage}/ (on Linux)
```

## Learn more

- **[Guide](docs/guide.md)**: chat, follow-ups, custom agents and workflows, the API, where data lives.
- **[Spec](SPEC.md)**: the full requirements.

> [!WARNING]
> Agents with `Bash` can run any command as you, inside their worktree. The server binds to `127.0.0.1` with no auth. For untrusted code, run Shipyard in a VM or container.

## License

[MIT](LICENSE)
