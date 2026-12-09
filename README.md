<p align="center">
  <img src="crates/shipyard-ui/packaging/256x256.png" width="96" alt="Shipyard">
</p>

<h1 align="center">Shipyard</h1>

<p align="center">
  A crew of AI agents for your codebase.<br>
  Describe a change. An orchestrator staffs it with your agents, they build and check it in parallel,<br>
  Shipyard runs your tests, and you merge. The crew gets better at your project with every run.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/macOS-11%2B-111?logo=apple&logoColor=white" alt="macOS 11+">
  <img src="https://img.shields.io/badge/Linux-Arch-111?logo=linux&logoColor=white" alt="Linux: Arch">
  <img src="https://img.shields.io/badge/Rust-GPUI-111?logo=rust&logoColor=white" alt="Rust + GPUI">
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
- **Runs on your machine.** A native (GPUI) app for macOS and Linux with a local server. Agents use your existing Claude Code login.

<p align="center">
  <img src="docs/screenshots/run.png" alt="A run: the request and each agent's report">
</p>

## Install

You need **git** and the **[Claude Code](https://docs.anthropic.com/en/docs/claude-code) CLI**, logged in.

### macOS app

1. Download `Shipyard_<version>_aarch64.dmg` from [Releases](https://github.com/viniashvili/shipyard/releases/latest) and drag **Shipyard** to Applications.
2. On first launch, **right-click → Open**. The app is signed ad hoc, not notarized.

The app bundles the server, the UI and the CLI (`Shipyard.app/Contents/MacOS/shipyard`). Apple silicon, macOS 11 or later.

### Linux app

New and still experimental: Arch-based distros (including Omarchy) and other distros from source. Packages are on [Releases](https://github.com/viniashvili/shipyard/releases/latest).

- **Tarball:** `shipyard-<version>-linux-x86_64.tar.gz` holds `shipyard-app`, `shipyard`, `library/` and the desktop entry; keep `library/` next to the binaries (or under `../lib/Shipyard`).
- **Arch / Omarchy:** `sudo pacman -U shipyard-desktop-<version>-1-x86_64.pkg.tar.zst`, or build it: `git clone https://github.com/viniashvili/shipyard.git && cd shipyard/packaging/arch && makepkg -si`
- **From a checkout:** `sh scripts/install-app-linux.sh` runs makepkg on Arch-based distros and installs into `~/.local` elsewhere.

The app is GPUI, drawn with Vulkan, on Wayland or X11. Build prerequisites (plus Rust):

```bash
# Ubuntu / Debian
sudo apt install build-essential cmake clang pkg-config libssl-dev libfontconfig-dev libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev libx11-xcb-dev libvulkan-dev
# Arch / Omarchy
sudo pacman -S --needed base-devel cmake clang pkgconf openssl fontconfig freetype2 libxkbcommon libxkbcommon-x11 wayland libxcb vulkan-icd-loader rust
```

Data lives in `~/.agents-orchestrator`, as on macOS.

### Command line

The macOS app bundles `shipyard`; link it with `ln -s /Applications/Shipyard.app/Contents/MacOS/shipyard /usr/local/bin/shipyard`. The Linux packages install it on PATH.

Or build it from source (Rust):

```bash
git clone https://github.com/viniashvili/shipyard.git && cd shipyard
cargo install --path crates/shipyard-cli
```

`shipyard start` runs the API server only; the window is `shipyard app` (or `shipyard-app`).

The server listens on port `4317`: the app runs it inside itself (on a free port only if 4317 is taken), and `shipyard start` runs it on its own. Both use one data folder, `~/.agents-orchestrator`.

Running the app and `shipyard start` at the same time on the same `ORCH_HOME` is unsupported; use one, or give each its own `ORCH_HOME`.

## Quick start

```bash
cd ~/code/my-app
shipyard init                                # register the project
shipyard run "Add password reset by email"   # start a run
shipyard app                                 # watch it in the app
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
cargo run -p shipyard-ui --bin shipyard-app   # desktop app from source
sh scripts/bundle-macos.sh                    # → target/release/bundle/Shipyard.app
sh scripts/install-app.sh                     # rebuild and install into /Applications
sh scripts/install-app-linux.sh               # install on Linux
```

GPUI compiles its Metal shaders at runtime by default (`runtime_shaders` feature). With the Xcode Metal toolchain installed, build with `--no-default-features` (`CARGO_FLAGS=--no-default-features sh scripts/bundle-macos.sh`).

## Learn more

- **[How Shipyard works](docs/how-shipyard-works.pdf)**: the whole flow on three pages, with an example run.
- **[Before and after the Rust UI rewrite](docs/gpui-rewrite-benchmark.pdf)**: code, size, memory and processes, measured.
- **[Guide](docs/guide.md)**: chat, follow-ups, custom agents, what the crew learns, the API, where data lives.
- **[Spec](SPEC.md)**: the full requirements.

> [!WARNING]
> Agents with `Bash` can run any command as you, inside their worktree. The server binds to `127.0.0.1` with no auth. For untrusted code, run Shipyard in a VM or container.

## License

[MIT](LICENSE)
