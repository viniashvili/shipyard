<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Shipyard">
</p>

<h1 align="center">Shipyard</h1>

<p align="center">
  A crew of AI agents for your codebase.<br>
  Describe a change. An orchestrator staffs it with your agents, they build and check it in parallel,<br>
  Shipyard runs your tests, and you merge. The crew gets better at your project with every run.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/macOS-11%2B-111?logo=apple&logoColor=white" alt="macOS 11+">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%20%7C%20Arch-111?logo=linux&logoColor=white" alt="Linux: Ubuntu, Arch">
  <img src="https://img.shields.io/badge/Rust-Tauri-111?logo=rust&logoColor=white" alt="Rust + Tauri">
  <img src="https://img.shields.io/badge/agents-Claude%20Code-111?logo=anthropic&logoColor=white" alt="Claude Code">
</p>

<p align="center">
  <img src="docs/screenshots/board.png" alt="Shipyard board: runs that are working, need you, are ready to merge, or are merged">
</p>

## Why Shipyard

- **A real team, not one prompt.** An orchestrator sizes the task and calls the agents it needs: a product manager for the spec, engineers to build (in parallel where they can), a reviewer and a tester to check, advisers when there's a decision to make. It sends work back until it's right, and it can't take shortcuts by editing files itself.
- **Nothing lands unchecked.** When the team is done, Shipyard runs your test suite on the result itself. Failures go back to the orchestrator to fix; a run that still fails can't be merged.
- **It learns your project.** Agents get a brief for each project (what they own, how to check their work, the rules to keep). After every run the orchestrator keeps lessons per agent and how-to guides for repeated kinds of change, and the next runs use them.
- **Your working copy stays yours.** Every run works on its own git branch and worktree. You review the result and press **Accept & merge**.
- **Runs on your machine.** A native app for macOS and Linux with a local server. Agents use your existing Claude Code login.

<p align="center">
  <img src="docs/screenshots/run.png" alt="A run: the request, each agent's report, the orchestrator's summary and a follow-up">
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
request → orchestrator → your agents (spec, build, review, test…) → commit → your tests → Accept & merge
```

The orchestrator is a Claude Code session; your agents are its subagents. There are no pipelines to define: it decides who does what for each task, small tasks get one agent and big ones a spec, a plan and parallel builders. The **Crew** view shows each working run live: the orchestrator in the middle, the agents it called around it.

<p align="center">
  <img src="docs/screenshots/crew.png" alt="Crew: the orchestrator in the middle and the agents it called around it">
</p>

**Agents** are Markdown files, the same format as Claude Code subagents, in groups: Engineering, Product & design, Quality, Leadership, C-level, Marketing & growth. A project starts with the first three; add a group or single agents in its **Team** tab, or write your own for one project or all of them. **Skills** live in a library shared by all your projects (**Library → Skills**): add one from GitHub or a folder, write one, or have one generated, then attach it to agents. Every run gives each agent its skills, already loaded, with nothing to install per project.

**The crew learns.** Per project, Shipyard keeps three things that every later run gets:

- **Briefs**: before the first run, each agent gets a short brief from a read-only look at the code: what it owns, the commands that check its work, the rules it must keep.
- **Lessons**: after each run, the orchestrator keeps short rules from what went wrong or had to be found out, for the whole team or for one agent, and drops the ones that proved wrong.
- **How-to guides**: for kinds of change that come up again (adding an endpoint, a migration), how they're done here, as project skills any agent loads.

Lessons and guides are saved after every run, merged or not, and written into the project's `.claude/skills/` when you merge. The Team tab shows all of it and removes anything you disagree with.

<p align="center">
  <img src="docs/screenshots/library.png" alt="The library: agents by group, built-in and your own">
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

- **[How Shipyard works](docs/how-shipyard-works.pdf)**: the whole flow on three pages, with an example run.
- **[Guide](docs/guide.md)**: chat, follow-ups, custom agents, what the crew learns, the API, where data lives.
- **[Spec](SPEC.md)**: the full requirements.

> [!WARNING]
> Agents with `Bash` can run any command as you, inside their worktree. The server binds to `127.0.0.1` with no auth. For untrusted code, run Shipyard in a VM or container.

## License

[MIT](LICENSE)
