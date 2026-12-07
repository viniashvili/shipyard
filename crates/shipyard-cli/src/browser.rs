//! `shipyard browser …`: drive the headless Chrome Shipyard starts for a tester, one command per action,
//! over the DevTools protocol. The page stays open between commands; viewport and media settings are
//! remembered in a small state file and re-applied on every connection (Chrome resets them on disconnect).

use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::Subcommand;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

#[derive(Subcommand)]
pub enum BrowserCmd {
    /// Load a URL, or a /path relative to the app Shipyard started, and wait until it's loaded
    Open { target: String },
    /// Visible text of the page, or of the first element matching a CSS selector
    Text { selector: Option<String> },
    /// Computed styles, size and position of the first element matching a CSS selector
    Style {
        selector: String,
        /// CSS properties to show (default: a common set)
        props: Vec<String>,
    },
    /// Run JavaScript in the page and print the result as JSON
    Eval { js: String },
    /// Click the first element matching a CSS selector
    Click { selector: String },
    /// Focus an element and type text into it
    Type { selector: String, text: String },
    /// Press a key: Tab, Enter, Escape, ArrowDown, Home, a letter…
    Key {
        key: String,
        #[arg(long)]
        shift: bool,
    },
    /// Set the viewport size (kept for later commands)
    Viewport { width: u32, height: u32 },
    /// Emulate media features, e.g. prefers-color-scheme=dark; no arguments resets
    Media { features: Vec<String> },
    /// Save a PNG screenshot and print its path
    Shot {
        file: Option<PathBuf>,
        /// The whole page, not just the viewport
        #[arg(long)]
        full: bool,
    },
}

const DEFAULT_PROPS: [&str; 15] = [
    "display", "visibility", "opacity", "color", "background-color", "font-family", "font-size", "font-weight", "border-radius",
    "border", "padding", "margin", "box-shadow", "backdrop-filter", "transition",
];

struct Page {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    next: u64,
}

impl Page {
    fn connect(port: u16) -> Result<Self> {
        let base = format!("http://127.0.0.1:{port}");
        let targets: Value = ureq::get(&format!("{base}/json/list"))
            .timeout(Duration::from_secs(5))
            .call()
            .map_err(|e| anyhow!("no browser on port {port} ({e}); it only runs while Shipyard verifies"))?
            .into_json()?;
        let page = targets.as_array().into_iter().flatten().find(|t| t["type"] == "page").cloned();
        let page = match page {
            Some(p) => p,
            None => ureq::put(&format!("{base}/json/new?about:blank")).call()?.into_json()?,
        };
        let url = page["webSocketDebuggerUrl"].as_str().ok_or_else(|| anyhow!("the browser gave no page to connect to"))?;
        let (ws, _) = tungstenite::connect(url).context("connecting to the browser")?;
        let mut p = Self { ws, next: 0 };
        p.apply_state(port)?;
        Ok(p)
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        self.ws.send(Message::text(json!({ "id": id, "method": method, "params": params }).to_string()))?;
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if Instant::now() > deadline {
                bail!("{method} timed out");
            }
            let msg = self.ws.read()?;
            let Ok(text) = msg.to_text() else { continue };
            let v: Value = serde_json::from_str(text).unwrap_or_default();
            if v["id"].as_u64() != Some(id) {
                continue; // an event
            }
            if let Some(err) = v.get("error") {
                bail!("{method}: {}", err["message"].as_str().unwrap_or("failed"));
            }
            return Ok(v["result"].clone());
        }
    }

    /// Evaluate JavaScript; a thrown error becomes Err with its message.
    fn eval(&mut self, js: &str) -> Result<Value> {
        let r = self.call("Runtime.evaluate", json!({ "expression": js, "returnByValue": true, "awaitPromise": true, "userGesture": true }))?;
        if let Some(ex) = r.get("exceptionDetails") {
            let msg = ex["exception"]["description"].as_str().or(ex["text"].as_str()).unwrap_or("error");
            let first = msg.lines().next().unwrap_or(msg);
            bail!("{}", first.strip_prefix("Error: ").unwrap_or(first));
        }
        Ok(r["result"]["value"].clone())
    }

    /// Wait for the load to finish and the page to stop changing (SPAs render after load).
    fn settle(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(15);
        while self.eval("document.readyState").unwrap_or_default() != "complete" && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let (mut last, mut stable) = (Value::Null, 0);
        let quiet = Instant::now() + Duration::from_secs(4);
        while stable < 2 && Instant::now() < quiet {
            std::thread::sleep(Duration::from_millis(150));
            let now = self.eval("document.body ? document.body.innerHTML.length : 0").unwrap_or_default();
            stable = if now == last { stable + 1 } else { 0 };
            last = now;
        }
        Ok(())
    }

    fn apply_state(&mut self, port: u16) -> Result<()> {
        let state = load_state(port);
        if let Some([w, h]) = state["viewport"].as_array().map(|v| [v[0].as_u64().unwrap_or(1440), v[1].as_u64().unwrap_or(1000)]) {
            self.call("Emulation.setDeviceMetricsOverride", json!({ "width": w, "height": h, "deviceScaleFactor": 1, "mobile": false }))?;
        }
        if let Some(features) = state.get("media").filter(|m| m.is_array()) {
            self.call("Emulation.setEmulatedMedia", json!({ "features": features }))?;
        }
        Ok(())
    }
}

fn state_file(port: u16) -> PathBuf {
    std::env::temp_dir().join(format!("shipyard-browser-{port}.json"))
}

fn load_state(port: u16) -> Value {
    std::fs::read_to_string(state_file(port)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}))
}

fn save_state(port: u16, key: &str, value: Value) -> Result<()> {
    let mut state = load_state(port);
    state[key] = value;
    std::fs::write(state_file(port), state.to_string())?;
    Ok(())
}

fn port() -> Result<u16> {
    std::env::var("SHIPYARD_CDP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .ok_or_else(|| anyhow!("SHIPYARD_CDP_PORT is not set: the browser is only available to testers while Shipyard verifies"))
}

fn print(v: &Value) {
    match v {
        Value::String(s) => println!("{s}"),
        Value::Null => println!("(no value)"),
        v => println!("{}", serde_json::to_string_pretty(v).unwrap_or_default()),
    }
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// JS for the first element matching `selector`, throwing a clear error when nothing matches.
fn element(selector: &str) -> String {
    format!("(() => {{ const e = document.querySelector({0}); if (!e) throw new Error('no element matches ' + {0}); return e; }})()", js_str(selector))
}

fn key_info(key: &str) -> (String, String, u32, Option<String>) {
    let named = [
        ("Tab", 9), ("Enter", 13), ("Escape", 27), ("Backspace", 8), ("Delete", 46), ("Space", 32), ("ArrowLeft", 37), ("ArrowUp", 38),
        ("ArrowRight", 39), ("ArrowDown", 40), ("Home", 36), ("End", 35), ("PageUp", 33), ("PageDown", 34),
    ];
    if let Some((name, code)) = named.iter().find(|(n, _)| n.eq_ignore_ascii_case(key)) {
        let (k, text) = if *name == "Space" { (" ".to_string(), Some(" ".to_string())) } else { (name.to_string(), (*name == "Enter").then(|| "\r".to_string())) };
        return (k, name.to_string(), *code, text);
    }
    let c = key.chars().next().unwrap_or(' ');
    let upper = c.to_ascii_uppercase();
    let code = if c.is_ascii_alphabetic() { format!("Key{upper}") } else if c.is_ascii_digit() { format!("Digit{c}") } else { String::new() };
    (key.to_string(), code, upper as u32, Some(key.to_string()))
}

pub fn run(cmd: BrowserCmd) -> Result<()> {
    let port = port()?;
    match cmd {
        BrowserCmd::Viewport { width, height } => {
            save_state(port, "viewport", json!([width, height]))?;
            Page::connect(port)?;
            println!("viewport {width}×{height}");
        }
        BrowserCmd::Media { features } => {
            let list: Vec<Value> = features
                .iter()
                .map(|f| f.split_once('=').map(|(n, v)| json!({ "name": n.trim(), "value": v.trim() })).ok_or_else(|| anyhow!("expected name=value, got {f}")))
                .collect::<Result<_>>()?;
            save_state(port, "media", Value::Array(list))?;
            Page::connect(port)?;
            println!("{}", if features.is_empty() { "media reset".to_string() } else { format!("media {}", features.join(" ")) });
        }
        cmd => {
            let mut page = Page::connect(port)?;
            match cmd {
                BrowserCmd::Open { target } => {
                    let url = if target.starts_with('/') {
                        let app = std::env::var("SHIPYARD_APP_URL").map_err(|_| anyhow!("no app URL: pass a full URL"))?;
                        format!("{}{target}", app.trim_end_matches('/'))
                    } else {
                        target
                    };
                    let r = page.call("Page.navigate", json!({ "url": url }))?;
                    if let Some(err) = r["errorText"].as_str() {
                        bail!("couldn't open {url}: {err}");
                    }
                    page.settle()?;
                    print(&page.eval("location.href + '  —  ' + document.title")?);
                }
                BrowserCmd::Text { selector } => {
                    let js = match selector {
                        Some(s) => format!("{}.innerText", element(&s)),
                        None => "document.body.innerText".into(),
                    };
                    let text = page.eval(&js)?;
                    let text = text.as_str().unwrap_or_default();
                    let clipped: String = text.chars().take(8000).collect();
                    println!("{clipped}{}", if clipped.len() < text.len() { "\n…(clipped)" } else { "" });
                }
                BrowserCmd::Style { selector, props } => {
                    let props = if props.is_empty() { DEFAULT_PROPS.iter().map(|p| p.to_string()).collect() } else { props };
                    let js = format!(
                        "(() => {{ const e = {}; const s = getComputedStyle(e); const r = e.getBoundingClientRect(); \
                         const styles = {{}}; for (const p of {}) styles[p] = s.getPropertyValue(p); \
                         return {{ matches: document.querySelectorAll({}).length, rect: {{ x: r.x, y: r.y, width: r.width, height: r.height }}, styles }}; }})()",
                        element(&selector),
                        serde_json::to_string(&props)?,
                        js_str(&selector)
                    );
                    print(&page.eval(&js)?);
                }
                BrowserCmd::Eval { js } => print(&page.eval(&js)?),
                BrowserCmd::Click { selector } => {
                    let js = format!("(() => {{ const e = {}; e.scrollIntoView({{ block: 'center' }}); e.click(); return (e.innerText || e.getAttribute('aria-label') || e.tagName).trim().slice(0, 80); }})()", element(&selector));
                    let label = page.eval(&js)?;
                    page.settle()?;
                    println!("clicked {}", label.as_str().unwrap_or_default());
                }
                BrowserCmd::Type { selector, text } => {
                    page.eval(&format!("(() => {{ const e = {}; e.focus(); if (e.select) e.select(); return true; }})()", element(&selector)))?;
                    page.call("Input.insertText", json!({ "text": text }))?;
                    println!("typed into {selector}");
                }
                BrowserCmd::Key { key, shift } => {
                    let (k, code, vk, text) = key_info(&key);
                    let modifiers = if shift { 8 } else { 0 };
                    let mut down = json!({ "type": if text.is_some() { "keyDown" } else { "rawKeyDown" }, "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": modifiers });
                    if let Some(t) = &text {
                        down["text"] = json!(t);
                    }
                    page.call("Input.dispatchKeyEvent", down)?;
                    page.call("Input.dispatchKeyEvent", json!({ "type": "keyUp", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": modifiers }))?;
                    std::thread::sleep(Duration::from_millis(150));
                    let focus = page.eval("(() => { const e = document.activeElement; if (!e || e === document.body) return 'body'; return e.tagName.toLowerCase() + (e.id ? '#' + e.id : '') + (e.className && typeof e.className === 'string' ? '.' + e.className.trim().split(/\\s+/).join('.') : '') + ' ' + JSON.stringify((e.innerText || e.getAttribute('aria-label') || '').trim().slice(0, 60)); })()")?;
                    println!("pressed {key}; focus is on {}", focus.as_str().unwrap_or_default());
                }
                BrowserCmd::Shot { file, full } => {
                    let mut params = json!({ "format": "png" });
                    if full {
                        let m = page.call("Page.getLayoutMetrics", json!({}))?;
                        let size = &m["cssContentSize"];
                        params["captureBeyondViewport"] = json!(true);
                        params["clip"] = json!({ "x": 0, "y": 0, "width": size["width"], "height": size["height"], "scale": 1 });
                    }
                    let shot = page.call("Page.captureScreenshot", params)?;
                    let data = data_encoding::BASE64.decode(shot["data"].as_str().unwrap_or_default().as_bytes()).context("decoding the screenshot")?;
                    let path = file.unwrap_or_else(|| {
                        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default();
                        std::env::temp_dir().join(format!("shipyard-shot-{ms}.png"))
                    });
                    std::fs::write(&path, data)?;
                    println!("{}", path.display());
                }
                BrowserCmd::Viewport { .. } | BrowserCmd::Media { .. } => unreachable!(),
            }
        }
    }
    Ok(())
}
