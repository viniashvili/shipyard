//! Native folder picker and link opener for the API server thread.

use std::sync::{Arc, OnceLock};

use crew::api::DesktopHooks;
use gpui::{App, PathPromptOptions};

type PickReply = std::sync::mpsc::Sender<Option<String>>;

fn picker() -> &'static (
    async_channel::Sender<PickReply>,
    async_channel::Receiver<PickReply>,
) {
    static PICKER: OnceLock<(
        async_channel::Sender<PickReply>,
        async_channel::Receiver<PickReply>,
    )> = OnceLock::new();
    PICKER.get_or_init(async_channel::unbounded)
}

/// Native folder picker and link opener for the API's desktop hooks. The picker runs on the UI thread
/// (macOS requires it); the server thread waits for the answer.
pub fn desktop_hooks() -> Arc<DesktopHooks> {
    Arc::new(DesktopHooks {
        pick_folder: Box::new(|| {
            let (reply, answer) = std::sync::mpsc::channel();
            picker().0.send_blocking(reply).ok()?;
            answer
                .recv_timeout(std::time::Duration::from_secs(600))
                .ok()
                .flatten()
        }),
        open_url: Box::new(|url| {
            if let Err(e) = open::that(url) {
                eprintln!("[ui] could not open {url}: {e}");
            }
        }),
    })
}

/// Serve folder-picker requests from the server thread on the UI thread.
pub(super) fn serve_pick_requests(cx: &mut App) {
    let requests = picker().1.clone();
    cx.spawn(async move |cx| {
        while let Ok(reply) = requests.recv().await {
            let asked = cx.update(|cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: None,
                })
            });
            let chosen = match asked.await {
                Ok(Ok(Some(paths))) => paths.first().map(|p| p.display().to_string()),
                _ => None,
            };
            reply.send(chosen).ok();
        }
    })
    .detach();
}
