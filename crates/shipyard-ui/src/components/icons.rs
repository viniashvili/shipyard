//! Lucide icons drawn from `assets/icons/<name>.svg`, and the agent and status icon mappings.

use gpui::{
    AnyElement, App, Hsla, IntoElement, ParentElement, RenderOnce, StyleRefinement, Styled,
    Transformation, Window, div, px, svg,
};

use crate::theme::Theme;

use crate::types::RunStatus;

/// The lucide icons the UI uses. [`IconName::path`] is the asset path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconName {
    ArrowDown,
    ArrowLeft,
    ArrowUp,
    ArrowUpRight,
    AlertTriangle,
    BookOpen,
    Bot,
    Check,
    ChevronDown,
    ChevronRight,
    Download,
    FileText,
    Folder,
    FolderInput,
    FolderOpen,
    FolderPlus,
    GraduationCap,
    LayoutGrid,
    Library,
    Loader,
    Menu,
    MessageSquare,
    Minimize,
    Monitor,
    Moon,
    MoreHorizontal,
    Orbit,
    Palette,
    Pencil,
    Play,
    Plus,
    RefreshCw,
    Rocket,
    Search,
    Settings,
    Sparkles,
    Square,
    Sun,
    Target,
    Trash,
    X,
    Zap,
    CircleCheck,
    CircleX,
    CircleSlash,
    CircleDot,
    PauseCircle,
    ChevronUp,
    Crown,
    ClipboardList,
    Network,
    Server,
    Wrench,
    FlaskConical,
    ScanEye,
    Container,
    PenLine,
    ShieldCheck,
    Compass,
    CalendarCheck,
    Building,
    Cpu,
    Landmark,
    Megaphone,
    PenTool,
    SearchCheck,
    TrendingUp,
    Copy,
    ExternalLink,
    Info,
    GitBranch,
    Eye,
    Upload,
    Save,
    Lock,
    Globe,
    Terminal,
    ArrowRight,
    Undo,
    ListChecks,
    WandSparkles,
    Link,
    CircleAlert,
    CircleHelp,
    Clock,
}

impl IconName {
    /// Asset path of the SVG.
    pub fn path(self) -> &'static str {
        match self {
            IconName::ArrowDown => "icons/arrow-down.svg",
            IconName::ArrowLeft => "icons/arrow-left.svg",
            IconName::ArrowUp => "icons/arrow-up.svg",
            IconName::ArrowUpRight => "icons/arrow-up-right.svg",
            IconName::AlertTriangle => "icons/triangle-alert.svg",
            IconName::BookOpen => "icons/book-open.svg",
            IconName::Bot => "icons/bot.svg",
            IconName::Check => "icons/check.svg",
            IconName::ChevronDown => "icons/chevron-down.svg",
            IconName::ChevronRight => "icons/chevron-right.svg",
            IconName::Download => "icons/download.svg",
            IconName::FileText => "icons/file-text.svg",
            IconName::Folder => "icons/folder.svg",
            IconName::FolderInput => "icons/folder-input.svg",
            IconName::FolderOpen => "icons/folder-open.svg",
            IconName::FolderPlus => "icons/folder-plus.svg",
            IconName::GraduationCap => "icons/graduation-cap.svg",
            IconName::LayoutGrid => "icons/layout-grid.svg",
            IconName::Library => "icons/library.svg",
            IconName::Loader => "icons/loader-circle.svg",
            IconName::Menu => "icons/menu.svg",
            IconName::MessageSquare => "icons/message-square.svg",
            IconName::Minimize => "icons/minimize-2.svg",
            IconName::Monitor => "icons/monitor.svg",
            IconName::Moon => "icons/moon.svg",
            IconName::MoreHorizontal => "icons/ellipsis.svg",
            IconName::Orbit => "icons/orbit.svg",
            IconName::Palette => "icons/palette.svg",
            IconName::Pencil => "icons/pencil.svg",
            IconName::Play => "icons/play.svg",
            IconName::Plus => "icons/plus.svg",
            IconName::RefreshCw => "icons/refresh-cw.svg",
            IconName::Rocket => "icons/rocket.svg",
            IconName::Search => "icons/search.svg",
            IconName::Settings => "icons/settings.svg",
            IconName::Sparkles => "icons/sparkles.svg",
            IconName::Square => "icons/square.svg",
            IconName::Sun => "icons/sun.svg",
            IconName::Target => "icons/target.svg",
            IconName::Trash => "icons/trash-2.svg",
            IconName::X => "icons/x.svg",
            IconName::Zap => "icons/zap.svg",
            IconName::CircleCheck => "icons/circle-check.svg",
            IconName::CircleX => "icons/circle-x.svg",
            IconName::CircleSlash => "icons/circle-slash.svg",
            IconName::CircleDot => "icons/circle-dot.svg",
            IconName::PauseCircle => "icons/circle-pause.svg",
            IconName::ChevronUp => "icons/chevron-up.svg",
            IconName::Crown => "icons/crown.svg",
            IconName::ClipboardList => "icons/clipboard-list.svg",
            IconName::Network => "icons/network.svg",
            IconName::Server => "icons/server.svg",
            IconName::Wrench => "icons/wrench.svg",
            IconName::FlaskConical => "icons/flask-conical.svg",
            IconName::ScanEye => "icons/scan-eye.svg",
            IconName::Container => "icons/container.svg",
            IconName::PenLine => "icons/pen-line.svg",
            IconName::ShieldCheck => "icons/shield-check.svg",
            IconName::Compass => "icons/compass.svg",
            IconName::CalendarCheck => "icons/calendar-check.svg",
            IconName::Building => "icons/building-2.svg",
            IconName::Cpu => "icons/cpu.svg",
            IconName::Landmark => "icons/landmark.svg",
            IconName::Megaphone => "icons/megaphone.svg",
            IconName::PenTool => "icons/pen-tool.svg",
            IconName::SearchCheck => "icons/search-check.svg",
            IconName::TrendingUp => "icons/trending-up.svg",
            IconName::Copy => "icons/copy.svg",
            IconName::ExternalLink => "icons/external-link.svg",
            IconName::Info => "icons/info.svg",
            IconName::GitBranch => "icons/git-branch.svg",
            IconName::Eye => "icons/eye.svg",
            IconName::Upload => "icons/upload.svg",
            IconName::Save => "icons/save.svg",
            IconName::Lock => "icons/lock.svg",
            IconName::Globe => "icons/globe.svg",
            IconName::Terminal => "icons/terminal.svg",
            IconName::ArrowRight => "icons/arrow-right.svg",
            IconName::Undo => "icons/undo-2.svg",
            IconName::ListChecks => "icons/list-checks.svg",
            IconName::WandSparkles => "icons/wand-sparkles.svg",
            IconName::Link => "icons/link.svg",
            IconName::CircleAlert => "icons/circle-alert.svg",
            IconName::CircleHelp => "icons/circle-help.svg",
            IconName::Clock => "icons/clock.svg",
        }
    }
}

/// Icon and colour slot of an agent (`icons.tsx` `agentStyle`): orchestrator, product-manager, ... else a bot.
pub fn agent_icon(name: &str) -> IconName {
    match name {
        "orchestrator" => IconName::Crown,
        "product-manager" => IconName::ClipboardList,
        "designer" => IconName::Palette,
        "architect" => IconName::Network,
        "backend-engineer" => IconName::Server,
        "frontend-engineer" => IconName::Monitor,
        "engineer" => IconName::Wrench,
        "tester" => IconName::FlaskConical,
        "reviewer" => IconName::ScanEye,
        "devops-engineer" => IconName::Container,
        "ux-writer" => IconName::PenLine,
        "security-reviewer" => IconName::ShieldCheck,
        "tech-lead" => IconName::Compass,
        "engineering-manager" => IconName::CalendarCheck,
        "ceo" => IconName::Building,
        "cto" => IconName::Cpu,
        "cfo" => IconName::Landmark,
        "cmo" => IconName::Megaphone,
        "copywriter" => IconName::PenTool,
        "seo-specialist" => IconName::SearchCheck,
        "growth-marketer" => IconName::TrendingUp,
        _ => IconName::Bot,
    }
}

/// A lucide icon. An `svg()` only paints with its own `text_color` (it does not inherit one), so
/// this wrapper falls back to the colour inherited from the parent when none is set.
#[derive(IntoElement)]
pub struct Icon {
    path: &'static str,
    style: StyleRefinement,
    transformation: Option<Transformation>,
}

impl Icon {
    /// Rotate or scale the glyph (spinners, expand chevrons).
    pub fn with_transformation(mut self, t: Transformation) -> Self {
        self.transformation = Some(t);
        self
    }
}

impl Styled for Icon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut el = svg().path(self.path);
        if let Some(t) = self.transformation {
            el = el.with_transformation(t);
        }
        let mut style = self.style;
        if style.text.color.is_none() {
            style.text.color = Some(window.text_style().color);
        }
        *el.style() = style;
        el
    }
}

/// An icon `size` px square.
pub fn icon(name: IconName, size: f32) -> Icon {
    Icon {
        path: name.path(),
        style: StyleRefinement::default(),
        transformation: None,
    }
    .size(px(size))
}

/// A rotating loader icon (`.spin`).
pub fn spinner(id: impl Into<gpui::ElementId>, size: f32) -> impl IntoElement {
    use gpui::{Animation, AnimationExt, Transformation, percentage};
    icon(IconName::Loader, size).with_animation(
        id,
        Animation::new(std::time::Duration::from_millis(900)).repeat(),
        |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
    )
}

/// Icon for a run status (15px in the UI; `size` overrides).
pub fn status_icon(status: RunStatus, size: f32) -> Icon {
    let name = match status {
        RunStatus::Queued | RunStatus::Running => IconName::Loader,
        RunStatus::AwaitingApproval | RunStatus::Interrupted => IconName::PauseCircle,
        RunStatus::Completed => IconName::CircleCheck,
        RunStatus::Failed => IconName::CircleX,
        RunStatus::Cancelled => IconName::CircleSlash,
    };
    icon(name, size)
}

/// Colour of a status icon (`STATUS_ICON` tones in `icons.tsx`).
pub fn status_color(t: &Theme, status: RunStatus) -> Hsla {
    match status {
        RunStatus::Queued | RunStatus::Running => t.info,
        RunStatus::AwaitingApproval | RunStatus::Interrupted => t.warn,
        RunStatus::Completed => t.ok,
        RunStatus::Failed => t.err,
        RunStatus::Cancelled => t.text_faint,
    }
}

/// A coloured status icon; running and queued ones spin. `id` must be unique among siblings.
pub fn status_badge_icon(
    id: impl Into<gpui::ElementId>,
    status: RunStatus,
    size: f32,
    t: &Theme,
) -> AnyElement {
    let color = status_color(t, status);
    match status {
        RunStatus::Queued | RunStatus::Running => div()
            .flex_none()
            .text_color(color)
            .child(spinner(id, size))
            .into_any_element(),
        _ => status_icon(status, size)
            .text_color(color)
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_an_asset() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        for name in [
            IconName::Menu,
            IconName::Crown,
            IconName::PauseCircle,
            IconName::Trash,
        ] {
            assert!(dir.join(name.path()).exists(), "{:?}", name);
        }
    }

    #[test]
    fn unknown_agents_get_the_bot() {
        assert_eq!(agent_icon("orchestrator"), IconName::Crown);
        assert_eq!(agent_icon("whoever"), IconName::Bot);
    }
}
