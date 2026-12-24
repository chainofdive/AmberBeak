//! A key browser scoped to one connection tab. Neither Redis contents nor
//! unsent edits enter SQL history, session restoration, MCP or the assistant.
use super::{
    button, caption,
    text_field::{text_field, InputTarget},
};
use crate::{
    root::{DbUi, Status},
    text_input::TextInput,
    theme::{metrics, Theme},
};
use dbui_app::{
    domain::{ConnectionId, Driver},
    keyspace::{Browser, Change, Detail, Item, Page, Position, MAX_EDIT_BYTES},
    ConnectionStatus, Outcome,
};
use gpui::{div, prelude::*, px, AnyElement, Context, FontWeight, Keystroke, ScrollHandle};
use std::sync::Arc;

const SEARCH: usize = 0;
const NAME: usize = 1;
const VALUE: usize = 2;
const TTL: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Editor {
    Create,
    Add,
    Change(usize),
}

enum Mutation {
    Create(Vec<u8>, Vec<u8>, Option<u32>),
    Key(Change),
}

struct Pending {
    description: String,
    action: Mutation,
}

pub(crate) struct RedisView {
    inputs: [TextInput; 4],
    focused: Option<usize>,
    pattern: String,
    pub(crate) page: Option<Page>,
    pages: Vec<u64>,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    refreshing_change: bool,
    pub(crate) detail: Option<Detail>,
    positions: Vec<Position>,
    editor: Option<Editor>,
    pending: Option<Pending>,
    pub(crate) working: bool,
    message: Option<String>,
    failed: bool,
}

impl Default for RedisView {
    fn default() -> Self {
        Self {
            inputs: [
                TextInput::with_text("*", false),
                TextInput::new(false),
                TextInput::new(true),
                TextInput::new(false),
            ],
            focused: None,
            pattern: "*".into(),
            page: None,
            pages: vec![],
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            refreshing_change: false,
            detail: None,
            positions: vec![],
            editor: None,
            pending: None,
            working: false,
            message: None,
            failed: false,
        }
    }
}

fn plain(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok().filter(|s| {
        !s.chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    })
}

fn display(bytes: &[u8]) -> String {
    if let Some(text) = plain(bytes) {
        text.to_owned()
    } else {
        let mut encoded = String::from("0x");
        use std::fmt::Write;
        for b in bytes {
            let _ = write!(encoded, "{b:02x}");
        }
        encoded
    }
}

fn short(bytes: &[u8]) -> String {
    // A byte cutoff in a Korean or emoji label must not turn the preview into hex.
    let sample = &bytes[..bytes.len().min(512)];
    let sample = match std::str::from_utf8(sample) {
        Err(e) if bytes.len() > sample.len() && e.error_len().is_none() => {
            &sample[..e.valid_up_to()]
        }
        _ => sample,
    };
    let mut s = display(sample).replace('\n', "↵").replace('\t', "⇥");
    if bytes.len() > 512 {
        s.push('…');
    }
    if s.is_empty() {
        "(empty)".into()
    } else {
        s
    }
}

// Show the whole identifier on the confirmation screen. Quotes distinguish
// empty, whitespace, and literal hex-looking UTF-8 names from binary names.
fn review_name(bytes: &[u8]) -> String {
    match plain(bytes) {
        Some(s) => format!("{s:?}"),
        None => format!("hex {}", display(bytes)),
    }
}

fn count(n: usize) -> String {
    format!("{n} {}", if n == 1 { "key" } else { "keys" })
}

fn ttl(ms: i64) -> String {
    match ms {
        -1 => "Persistent".into(),
        ..=-2 => "Expired".into(),
        0..=999 => "< 1 s".into(),
        1000..=59999 => format!("{} s", ms / 1000),
        60000..=3599999 => format!("{}m {}s", ms / 60000, ms % 60000 / 1000),
        3600000..=86399999 => format!("{}h {}m", ms / 3600000, ms % 3600000 / 60000),
        _ => format!("{}d {}h", ms / 86400000, ms % 86400000 / 3600000),
    }
}

fn seconds(text: &str) -> Result<u32, &'static str> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or("Enter a positive whole number of seconds.")
}

fn edit_bytes(input: &TextInput) -> Result<Vec<u8>, &'static str> {
    if input.text().len() > MAX_EDIT_BYTES {
        Err("Limit each field to 64 KiB.")
    } else {
        Ok(input.text().as_bytes().to_owned())
    }
}

impl RedisView {
    fn blocked(&self) -> bool {
        self.working || self.pending.is_some()
    }
    pub(crate) fn can_navigate(&self) -> bool {
        !self.blocked() && self.editor.is_none()
    }
    fn can_edit(&self) -> bool {
        self.detail.as_ref().is_some_and(|d| d.guard.is_some())
    }
    fn kind(&self) -> &str {
        self.detail
            .as_ref()
            .map(|d| d.key.kind.as_str())
            .unwrap_or("")
    }

    fn reset_edit(&mut self) {
        self.editor = None;
        self.detail_scroll.set_offset(Default::default());
        self.message = None;
        self.failed = false;
        self.pending = None;
        self.focused = None;
        for i in [NAME, VALUE, TTL] {
            self.inputs[i] = TextInput::new(i == VALUE);
        }
    }

    fn start_edit(&mut self, editor: Editor) {
        if !self.can_navigate() || (editor != Editor::Create && !self.can_edit()) {
            return;
        }
        self.reset_edit();
        let mut focus = VALUE;
        if let Editor::Change(index) = editor {
            let Some(item) = self.detail.as_ref().and_then(|d| d.items.get(index)) else {
                return;
            };
            if item.truncated {
                return;
            }
            let Some(text) = plain(&item.value) else {
                return;
            };
            self.inputs[VALUE] = TextInput::with_text(text, true);
        } else if editor == Editor::Create || self.kind() != "list" {
            focus = NAME;
        }
        self.editor = Some(editor);
        self.focused = Some(focus);
        self.message = None;
    }

    fn prepare(&self) -> Result<Pending, &'static str> {
        let value = edit_bytes(&self.inputs[VALUE])?;
        let editor = self.editor.ok_or("Choose an item first.")?;
        let mut name = edit_bytes(&self.inputs[NAME])?;
        if editor == Editor::Create {
            if name.is_empty() {
                return Err("Enter a new key name.");
            }
            let text = self.inputs[TTL].text().trim();
            let expire = if text.is_empty() {
                None
            } else {
                Some(seconds(text)?)
            };
            let life = expire
                .map(|n| format!("{n} seconds"))
                .unwrap_or_else(|| "no expiry".into());
            return Ok(Pending {
                description: format!("Create a string with {} bytes and {life}", value.len()),
                action: Mutation::Create(name, value, expire),
            });
        }
        let detail = self.detail.as_ref().ok_or("Select a Redis key.")?;
        if let Editor::Change(i) = editor {
            let row = detail
                .items
                .get(i)
                .filter(|r| !r.truncated)
                .ok_or("Refresh this key first.")?;
            name = row.name.clone();
        } else if self.kind() != "list" && name.is_empty() {
            return Err("Enter a field or member name.");
        }
        let label = review_name(&name);
        let n = value.len();
        let (description, change) = match (self.kind(), editor) {
            ("string", Editor::Change(_)) => (
                format!("Replace the string with {n} bytes and retain its expiry"),
                Change::Set(value),
            ),
            ("hash", Editor::Change(_)) => (
                format!("Update field {label} with {n} bytes"),
                Change::HashSet(name, value),
            ),
            ("hash", Editor::Add) => (
                format!("Add field {label} with {n} bytes"),
                Change::HashAdd(name, value),
            ),
            ("list", Editor::Change(_)) => {
                let index = plain(&name)
                    .and_then(|s| s.parse().ok())
                    .ok_or("Invalid list index.")?;
                (
                    format!("Replace list item {index}"),
                    Change::ListSet(index, value),
                )
            }
            ("list", Editor::Add) => ("Append one list item".into(), Change::ListAppend(value)),
            ("set", Editor::Add) => (format!("Add member {label}"), Change::SetAdd(name)),
            ("zset", _) => {
                let score = self.inputs[VALUE]
                    .text()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or("Enter a finite numeric score.")?;
                (
                    format!("Set the score of {label} to {score}"),
                    if editor == Editor::Add {
                        Change::ScoreAdd(name, score)
                    } else {
                        Change::Score(name, score)
                    },
                )
            }
            _ => return Err("This value cannot be changed here."),
        };
        Ok(Pending {
            description,
            action: Mutation::Key(change),
        })
    }

    fn ask(&mut self, pending: Result<Pending, &'static str>) {
        if self.blocked() {
            return;
        }
        match pending {
            Ok(p) => {
                self.detail_scroll.set_offset(Default::default());
                self.pending = Some(p);
                self.focused = None;
                self.message = None;
            }
            Err(e) => {
                self.message = Some(e.into());
                self.failed = true;
            }
        }
    }

    fn review_remove(&mut self, i: usize) {
        if !self.can_navigate() || !self.can_edit() {
            return;
        }
        let Some(d) = &self.detail else {
            return;
        };
        let Some(item) = d.items.get(i).filter(|v| !v.truncated) else {
            return;
        };
        let name = item.name.clone();
        let label = review_name(&name);
        let change = match self.kind() {
            "hash" => Change::HashRemove(name),
            "set" => Change::SetRemove(name),
            "zset" => Change::SortedRemove(name),
            _ => return,
        };
        let last = if d.size == Some(1) {
            " and delete the now-empty key"
        } else {
            ""
        };
        self.ask(Ok(Pending {
            description: format!("Remove {label}{last}"),
            action: Mutation::Key(change),
        }));
    }
}

enum Request {
    Scan(String, Vec<u64>),
    Inspect(Vec<u8>, Vec<Position>),
    Write(Mutation),
}
enum Reply {
    Scanned(String, Vec<u64>, Page),
    Opened(Vec<Position>, Detail),
    Changed(Option<Vec<u8>>),
}

async fn run(
    browser: Arc<Browser>,
    job: Request,
    guard: Option<dbui_app::keyspace::Watch>,
) -> Outcome<Reply> {
    Ok(match job {
        Request::Scan(pattern, pages) => {
            let page = browser.scan(&pattern, *pages.last().unwrap_or(&0)).await?;
            Reply::Scanned(pattern, pages, page)
        }
        Request::Inspect(key, positions) => {
            let current = positions.last().cloned().unwrap_or_default();
            let detail = browser.inspect(&key, current).await?;
            Reply::Opened(positions, detail)
        }
        Request::Write(Mutation::Create(key, value, seconds)) => {
            browser.create(&key, &value, seconds).await?;
            Reply::Changed(Some(key))
        }
        Request::Write(Mutation::Key(change)) => {
            let guard = guard.ok_or(dbui_app::DriverError::Closed)?;
            let key = guard.name().to_vec();
            let removed = matches!(change, Change::Delete)
                || (guard.size() == Some(1)
                    && matches!(
                        change,
                        Change::HashRemove(_) | Change::SetRemove(_) | Change::SortedRemove(_)
                    ));
            browser.apply(guard, change).await?;
            Reply::Changed((!removed).then_some(key))
        }
    })
}

impl DbUi {
    pub(crate) fn redis_active(&self) -> bool {
        self.workspace
            .active()
            .is_some_and(|e| e.config.driver == Driver::Redis)
    }
    fn redis_view(&self) -> Option<&RedisView> {
        self.redis_views.get(&self.workspace.active_id()?)
    }
    fn redis_mut(&mut self) -> Option<&mut RedisView> {
        self.redis_views.get_mut(&self.workspace.active_id()?)
    }
    pub(crate) fn redis_focused(&self) -> Option<usize> {
        let view = self.redis_view()?;
        if view.blocked() {
            return None;
        }
        view.focused
    }
    pub(crate) fn redis_inputs_mut(&mut self) -> Option<&mut [TextInput; 4]> {
        let view = self.redis_mut()?;
        if view.blocked() {
            return None;
        }
        Some(&mut view.inputs)
    }
    pub(crate) fn redis_focus(&mut self, index: usize) {
        if let Some(view) = self
            .redis_mut()
            .filter(|v| !v.blocked() && v.fields().contains(&index))
        {
            view.focused = Some(index);
        }
    }
    pub(crate) fn redis_focus_search(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.redis_mut().filter(|v| v.can_navigate()) {
            view.focused = Some(SEARCH);
            view.inputs[SEARCH].select_all();
            cx.notify();
        }
    }

    pub(crate) fn redis_key(&mut self, k: &Keystroke, command: bool, cx: &mut Context<Self>) {
        let Some(id) = self.workspace.active_id() else {
            return;
        };
        if command {
            match k.key.as_str() {
                "f" | "p" if !k.modifiers.shift => {
                    self.redis_focus_search(cx);
                    return;
                }
                "r" => {
                    self.redis_search(id, 0, cx);
                    return;
                }
                "n" => {
                    self.open_new_connection(cx);
                    return;
                }
                "w" => {
                    self.close_connection_tab(id, cx);
                    return;
                }
                "p" if k.modifiers.shift => {
                    self.open_palette(super::palette::PaletteKind::Actions, cx);
                    return;
                }
                _ => {}
            }
        }
        let Some(view) = self.redis_mut() else {
            return;
        };
        if k.key == "escape" {
            if view.pending.take().is_none() && !view.working {
                view.reset_edit();
            }
            cx.notify();
            return;
        }
        if view.blocked() {
            return;
        }
        if (k.key == "enter" && view.focused == Some(SEARCH)) && view.can_navigate() {
            self.redis_search(id, 0, cx);
            return;
        }
        if k.key == "tab" {
            let fields = view.fields();
            let at = fields.iter().position(|f| Some(*f) == view.focused);
            let index = at
                .map(|i| {
                    if k.modifiers.shift {
                        (i + fields.len() - 1) % fields.len()
                    } else {
                        (i + 1) % fields.len()
                    }
                })
                .unwrap_or(0);
            view.focused = fields.get(index).copied();
            cx.notify();
        } else if let Some(index) = view.focused {
            if view.inputs[index].handle_key(k, cx) {
                view.inputs[index].ensure_caret_visible();
                cx.notify();
            }
        }
    }

    pub(crate) fn redis_search(&mut self, id: ConnectionId, step: i32, cx: &mut Context<Self>) {
        let Some(view) = self.redis_views.get(&id).filter(|v| v.can_navigate()) else {
            return;
        };
        let pattern = view.inputs[SEARCH].text().to_owned();
        let mut pages = view.pages.clone();
        if pattern != view.pattern || step == 0 {
            pages = vec![0];
        } else if step < 0 {
            if pages.len() < 2 {
                return;
            }
            pages.pop();
        } else if let Some(next) = view
            .page
            .as_ref()
            .map(|page| page.cursor)
            .filter(|n| *n != 0)
        {
            pages.push(next);
        } else {
            return;
        }
        self.redis_dispatch(id, Request::Scan(pattern, pages), cx);
    }

    pub(crate) fn redis_open_key(
        &mut self,
        id: ConnectionId,
        key: Vec<u8>,
        step: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.redis_views.get(&id).filter(|v| v.can_navigate()) else {
            return;
        };
        let mut positions = view.positions.clone();
        if step == 0 {
            positions = vec![Position::Start];
        } else if step < 0 {
            if positions.len() < 2 {
                return;
            }
            positions.pop();
        } else if let Some(next) = view.detail.as_ref().and_then(|d| d.next.clone()) {
            positions.push(next);
        } else {
            return;
        }
        self.redis_dispatch(id, Request::Inspect(key, positions), cx);
    }

    pub(crate) fn redis_confirm(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        if self.workspace.active_id() != Some(id) || self.is_read_only() {
            return;
        }
        let Some(view) = self.redis_views.get_mut(&id).filter(|v| !v.working) else {
            return;
        };
        if let Some(p) = view.pending.take() {
            self.redis_dispatch(id, Request::Write(p.action), cx);
        }
    }

    fn redis_dispatch(&mut self, id: ConnectionId, job: Request, cx: &mut Context<Self>) {
        let Some(entry) = self.workspace.get(id) else {
            return;
        };
        let ConnectionStatus::Redis(browser) = &entry.status else {
            return;
        };
        let browser = browser.clone();
        let Some(view) = self.redis_views.get_mut(&id).filter(|v| !v.working) else {
            return;
        };
        let write = matches!(job, Request::Write(_));
        if write && entry.config.read_only {
            return;
        }
        let guard = if matches!(job, Request::Write(Mutation::Key(_))) {
            let Some(guard) = view.detail.as_mut().and_then(|d| d.guard.take()) else {
                return;
            };
            Some(guard)
        } else {
            None
        };
        view.working = true;
        view.focused = None;
        view.failed = false;
        view.message = None;
        let task = self.runtime.spawn(run(browser.clone(), job, guard));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or(Err(dbui_app::DriverError::Closed));
            this.update(cx, |this, cx| {
                // A late reply cannot replace a reconnected or closed session.
                if this.workspace.get(id).is_some_and(|entry| {
                    matches!(&entry.status, ConnectionStatus::Redis(b) if Arc::ptr_eq(b, &browser))
                }) {
                    this.redis_replied(id, result, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn redis_replied(&mut self, id: ConnectionId, result: Outcome<Reply>, cx: &mut Context<Self>) {
        let Some(view) = self.redis_views.get_mut(&id) else {
            return;
        };
        view.working = false;
        let saved = std::mem::take(&mut view.refreshing_change);
        let status = match result {
            Ok(Reply::Scanned(pattern, pages, page)) => {
                let n = page.keys.len();
                view.reset_edit();
                view.list_scroll.set_offset(Default::default());
                view.page = Some(page);
                view.pattern = pattern;
                view.pages = pages;
                view.detail = None;
                view.positions.clear();
                Status::info(format!("Redis  ·  {} on this page", count(n)))
            }
            Ok(Reply::Opened(positions, detail)) => {
                view.reset_edit();
                if let Some(page) = view.page.as_mut() {
                    match page.keys.binary_search_by(|k| k.name.cmp(&detail.key.name)) {
                        Ok(i) => page.keys[i] = detail.key.clone(),
                        Err(i)
                            if saved
                                && matches!(view.pattern.as_str(), "" | "*")
                                && page.cursor == 0
                                && view.pages.len() == 1 =>
                        {
                            page.keys.insert(i, detail.key.clone());
                        }
                        Err(_) if saved => {
                            view.message =
                                Some("Saved outside this page. Scan to update the list.".into());
                        }
                        _ => {}
                    }
                }
                view.detail = Some(detail);
                view.positions = positions;
                Status::info("Redis  ·  Key loaded")
            }
            Ok(Reply::Changed(key)) => {
                view.reset_edit();
                view.detail = None;
                view.refreshing_change = true;
                if let Some(key) = key {
                    self.redis_open_key(id, key, 0, cx);
                } else {
                    self.redis_search(id, 0, cx);
                }
                return;
            }
            Err(error) => {
                // Leave a draft available for copying. A lost WATCH cannot be
                // silently retried or applied against a different version.
                view.failed = true;
                view.message = Some(if saved {
                    format!("Change saved. Refresh failed. {error}")
                } else {
                    error.to_string()
                });
                if let Some(detail) = &mut view.detail {
                    detail.guard = None;
                }
                Status::error(if saved {
                    "Redis change saved. Refresh failed."
                } else {
                    "Redis operation failed"
                })
            }
        };
        if self.workspace.active_id() == Some(id) {
            self.status = if saved && !view.failed {
                Status::info("Redis change saved")
            } else {
                status
            };
        }
        cx.notify();
    }
}

impl RedisView {
    fn fields(&self) -> Vec<usize> {
        match self.editor {
            Some(Editor::Create) => vec![NAME, VALUE, TTL],
            Some(Editor::Add) if self.kind() == "set" => vec![NAME],
            Some(Editor::Add) if self.kind() != "list" => vec![NAME, VALUE],
            Some(_) => vec![VALUE],
            None if self.can_edit() => vec![SEARCH, TTL],
            None => vec![SEARCH],
        }
    }

    fn field(&self, i: usize, hint: &str, t: &Theme, cx: &mut Context<DbUi>) -> AnyElement {
        text_field(
            ("redis-field", i),
            &self.inputs[i],
            InputTarget::Redis(i),
            self.focused == Some(i),
            Some(hint),
            t,
            cx,
        )
    }
}

fn control(
    id: &'static str,
    (label, help): (&'static str, &'static str),
    t: &Theme,
    enabled: bool,
    primary: bool,
    f: impl Fn(&mut DbUi, &mut Context<DbUi>) + 'static,
    cx: &mut Context<DbUi>,
) -> AnyElement {
    if enabled {
        button(id, label, t, primary)
            .tooltip(super::hint(help, t))
            .debug_selector(move || id.into())
            .on_click(cx.listener(move |this, _, _, cx| f(this, cx)))
            .into_any_element()
    } else {
        div()
            .id(id)
            .tooltip(super::hint(help, t))
            .px_3()
            .h(metrics::control_height())
            .flex()
            .items_center()
            .rounded_md()
            .text_color(t.text_faint)
            .child(label)
            .into_any_element()
    }
}

fn badge(text: impl Into<gpui::SharedString>, color: gpui::Rgba) -> gpui::Div {
    div()
        .px_1p5()
        .py_0p5()
        .rounded(px(4.))
        .flex_shrink_0()
        .text_size(metrics::scaled(11.))
        .text_color(color)
        .bg(gpui::Rgba { a: 0.12, ..color })
        .child(text.into())
}
fn action(
    id: &'static str,
    label: (&'static str, &'static str),
    t: &Theme,
    primary: bool,
    cb: impl Fn(&mut RedisView) + 'static,
    cx: &mut Context<DbUi>,
) -> AnyElement {
    control(
        id,
        label,
        t,
        true,
        primary,
        move |this, cx| {
            if let Some(v) = this.redis_mut().filter(|v| !v.working) {
                cb(v);
            }
            cx.notify();
        },
        cx,
    )
}

impl DbUi {
    pub(crate) fn render_redis(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let Some(entry) = self.workspace.active() else {
            return div().into_any_element();
        };
        let id = entry.id();
        let db = entry.config.database.clone();
        let read_only = entry.config.read_only;
        let name = entry.config.name.clone();
        let configure = button("redis-settings", "Connection…", t, false)
            .on_click(cx.listener(move |this, _, _, cx| this.edit_connection(id, cx)));
        let bg = div()
            .id("redis-browser")
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(t.background);
        let Some(view) = self.redis_views.get(&id) else {
            let (message, busy) = match &entry.status {
                ConnectionStatus::Failed(msg) => (msg.clone(), false),
                ConnectionStatus::Connecting => ("Connecting…".into(), true),
                _ => ("Open this connection to browse Redis keys.".into(), false),
            };
            return bg
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(metrics::scaled(18.))
                        .child(name),
                )
                .child(caption(message, t))
                .child(div().flex().gap_2().child(configure).when(!busy, |d| {
                    d.child(
                        button("redis-retry", "Connect", t, true)
                            .on_click(cx.listener(move |this, _, _, cx| this.connect(id, cx))),
                    )
                }))
                .into_any_element();
        };
        let keys = view
            .page
            .as_ref()
            .map(|p| p.keys.as_slice())
            .unwrap_or_default();
        let enabled = view.can_navigate();
        let next = view.page.as_ref().is_some_and(|p| p.cursor != 0);
        let mut list = div()
            .id(("redis-key-list", id.0 as usize))
            .track_scroll(&view.list_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if keys.is_empty() {
            list = list.child(
                caption(
                    if view.working {
                        "Scanning…"
                    } else if next {
                        "No matches here. Choose Next to keep scanning."
                    } else {
                        "No matching keys."
                    },
                    t,
                )
                .p_4(),
            );
        }
        for (i, key) in keys.iter().enumerate() {
            let active = view.detail.as_ref().is_some_and(|d| d.key.name == key.name);
            let color = match key.kind.as_str() {
                "string" => t.accent,
                "hash" => t.success,
                "set" | "zset" => t.warning,
                _ => t.value_temporal,
            };
            list = list.child(
                div()
                    .id(("redis-key", i))
                    .when(i == 0, |row| {
                        row.debug_selector(|| "redis-first-key".into())
                    })
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(t.divider)
                    .when(active, |d| d.bg(t.selection))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(t.hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let key = this
                                    .redis_views
                                    .get(&id)
                                    .and_then(|v| v.page.as_ref())
                                    .and_then(|p| p.keys.get(i))
                                    .map(|k| k.name.clone());
                                if let Some(key) = key {
                                    this.redis_open_key(id, key, 0, cx);
                                }
                            }))
                    })
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(short(&key.name)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(badge(key.kind.clone(), color))
                            .child(caption(ttl(key.ttl_ms), t)),
                    ),
            );
        }
        let rail = div()
            .w(metrics::scaled(304.))
            .max_w(gpui::relative(0.45))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(t.panel)
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Keys"))
                                    .child(badge(format!("DB {db}"), t.accent)),
                            )
                            .when(!read_only, |d| {
                                d.child(control(
                                    "redis-new",
                                    ("+ String", "Create a string key"),
                                    t,
                                    enabled,
                                    false,
                                    |u, cx| {
                                        if let Some(v) = u.redis_mut() {
                                            v.start_edit(Editor::Create);
                                        }
                                        cx.notify();
                                    },
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(view.field(
                                SEARCH,
                                "Pattern, e.g. user:*",
                                t,
                                cx,
                            )))
                            .child(control(
                                "redis-scan",
                                (
                                    "Scan",
                                    shortcut!(
                                        "Scan for matching keys  ⌘R",
                                        "Scan for matching keys  Ctrl+R"
                                    ),
                                ),
                                t,
                                enabled,
                                true,
                                move |u, cx| u.redis_search(id, 0, cx),
                                cx,
                            )),
                    )
                    .child(caption("Match with * or ?   ·   TTL at last read", t)),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(t.border)
                    .p_2()
                    .child(caption(count(keys.len()), t))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(control(
                                "redis-prev",
                                ("Previous", "Previous page of keys"),
                                t,
                                enabled && view.pages.len() > 1,
                                false,
                                move |u, cx| u.redis_search(id, -1, cx),
                                cx,
                            ))
                            .child(control(
                                "redis-next",
                                ("Next", "Next page of keys"),
                                t,
                                enabled && next,
                                false,
                                move |u, cx| u.redis_search(id, 1, cx),
                                cx,
                            )),
                    ),
            );
        let mut right = div().flex().flex_col().flex_1().min_w_0().min_h_0().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(t.border)
                .child(badge("Redis", t.driver_color(Driver::Redis)))
                .when(read_only, |d| d.debug_selector(|| "redis-read-only".into()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name),
                )
                .when(view.working, |d| d.child(caption("Working…", t)))
                .when(!view.working && view.pending.is_none(), |d| {
                    d.child(configure)
                }),
        );
        if let Some(msg) = &view.message {
            right = right.child(
                div()
                    .px_4()
                    .py_2()
                    .text_color(if view.failed { t.danger } else { t.success })
                    .child(msg.clone()),
            );
        }
        let mut pane = div()
            .id(("redis-inspector", id.0 as usize))
            .track_scroll(&view.detail_scroll)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3();
        if let Some(pending) = &view.pending {
            let key = match &pending.action {
                Mutation::Create(key, ..) => key.as_slice(),
                _ => view
                    .detail
                    .as_ref()
                    .map(|v| v.key.name.as_slice())
                    .unwrap_or_default(),
            };
            let prod = entry.config.environment.confirms_writes();
            let deleting = matches!(pending.action, Mutation::Key(Change::Delete));
            let mut confirm_theme = t.clone();
            if prod || deleting {
                confirm_theme.accent = t.danger;
                confirm_theme.accent_hover = gpui::Rgba {
                    a: 0.86,
                    ..t.danger
                };
            }
            let mut confirm = div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded_lg()
                .bg(t.panel)
                .border_1()
                .border_color(if prod || deleting { t.danger } else { t.border })
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(metrics::scaled(16.))
                        .child(if prod {
                            "Confirm production change"
                        } else {
                            "Confirm Redis change"
                        }),
                )
                .child(div().child(pending.description.clone()))
                .child(
                    div()
                        .id("redis-confirm-name")
                        .max_h(metrics::scaled(100.))
                        .overflow_scroll()
                        .child(format!("Key  ·  {}", review_name(key))),
                )
                .child(caption(
                    format!(
                        "{}  ·  {}:{}  ·  DB {db}",
                        entry.config.name, entry.config.host, entry.config.port
                    ),
                    t,
                ));
            if view.editor.is_some() && view.fields().contains(&VALUE) {
                confirm = confirm.child(
                    div()
                        .rounded_md()
                        .p_3()
                        .bg(t.background)
                        .child(short(view.inputs[VALUE].text().as_bytes())),
                );
            }
            pane = pane.child(
                confirm.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(action(
                            "redis-back",
                            ("Cancel", "Return to the editor  Esc"),
                            t,
                            false,
                            |v| {
                                v.pending = None;
                            },
                            cx,
                        ))
                        .child(
                            button(
                                "redis-commit",
                                if deleting {
                                    "Delete key"
                                } else {
                                    "Confirm change"
                                },
                                &confirm_theme,
                                true,
                            )
                            .debug_selector(|| "redis-commit".into())
                            .on_click(cx.listener(move |u, _, _, cx| u.redis_confirm(id, cx))),
                        ),
                ),
            );
        } else if view.editor.is_some() {
            pane = pane.child(view.render_editor(t, cx));
        } else if let Some(detail) = &view.detail {
            pane = pane.child(view.render_detail(id, detail, read_only, t, cx));
        } else {
            pane = pane.child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(metrics::scaled(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Redis key browser"),
                    )
                    .child(caption("Select a key to inspect its value and expiry.", t))
                    .child(caption(
                        if read_only {
                            "Read only · Change access in Connection…"
                        } else {
                            "Review changes before saving."
                        },
                        t,
                    )),
            );
        }
        bg.child(rail).child(right.child(pane)).into_any_element()
    }
}

impl RedisView {
    fn render_editor(&self, t: &Theme, cx: &mut Context<DbUi>) -> AnyElement {
        let create = self.editor == Some(Editor::Create);
        let kind = if create { "string" } else { self.kind() };
        let fields = self.fields();
        let heading = match self.editor {
            Some(Editor::Create) => "New string key",
            Some(Editor::Change(_)) if kind == "zset" => "Edit score",
            Some(Editor::Change(_)) => "Edit value",
            _ if kind == "list" => "Append item",
            _ if kind == "hash" => "Add field",
            _ => "Add member",
        };
        let mut editor = div().flex().flex_col().gap_3().flex_shrink_0().child(
            div()
                .text_size(metrics::scaled(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(heading),
        );
        if let Some(d) = self.detail.as_ref().filter(|_| !create) {
            editor = editor.child(caption(format!("{}  ·  {}", kind, short(&d.key.name)), t));
            if let Some(Editor::Change(i)) = self.editor {
                if let Some(item) = d.items.get(i).filter(|_| kind != "string") {
                    editor = editor.child(caption(short(&item.name), t));
                }
            }
        }
        for i in fields {
            let label = match i {
                NAME if create => "Key",
                NAME if kind == "hash" => "Field",
                NAME => "Member",
                VALUE if kind == "zset" => "Score",
                VALUE => "Value",
                _ => "TTL in seconds (optional)",
            };
            editor = editor
                .child(caption(label, t))
                .child(self.field(i, label, t, cx));
        }
        if kind == "string" && !create {
            editor = editor.child(caption("The existing expiry is preserved.", t));
        }
        editor
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(action(
                        "redis-cancel",
                        ("Cancel", "Cancel this edit  Esc"),
                        t,
                        false,
                        RedisView::reset_edit,
                        cx,
                    ))
                    .when(create || self.can_edit(), |r| r.child(action(
                        "redis-preview",
                        ("Review change", "Review the change before applying it"),
                        t,
                        true,
                        |v| v.ask(v.prepare()),
                        cx,
                    ))).when(!create && !self.can_edit(), |r| r.child(caption(
                        "Copy your draft, then cancel and refresh the key before editing again.", t))),
            )
            .into_any_element()
    }

    fn render_detail(
        &self,
        id: ConnectionId,
        d: &Detail,
        read_only: bool,
        t: &Theme,
        cx: &mut Context<DbUi>,
    ) -> AnyElement {
        let kind = d.key.kind.as_str();
        let write = self.can_edit() && !self.working;
        let mut info = div()
            .flex()
            .flex_col()
            .gap_3()
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(badge(kind.to_owned(), t.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(metrics::scaled(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(short(&d.key.name)),
                    )
                    .child(control(
                        "redis-copy-key",
                        ("Copy key", "Copy this key name"),
                        t,
                        true,
                        false,
                        |u, cx| {
                            if let Some(v) = u.redis_view().and_then(|v| v.detail.as_ref()) {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(display(
                                    &v.key.name,
                                )));
                            }
                        },
                        cx,
                    ))
                    .child(control(
                        "redis-refresh",
                        ("Refresh", "Reload this key and its value"),
                        t,
                        !self.working,
                        false,
                        move |u, cx| u.redis_item_page(id, 0, cx),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .children(d.size.map(|n| {
                        caption(
                            format!("{n} {}", if kind == "string" { "bytes" } else { "items" }),
                            t,
                        )
                    }))
                    .child(caption(
                        format!("TTL at last read  ·  {}", ttl(d.key.ttl_ms)),
                        t,
                    )),
            );
        if write {
            info = info.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .py_2()
                    .border_y_1()
                    .border_color(t.divider)
                    .child(div().w(metrics::scaled(118.)).child(self.field(
                        TTL,
                        "TTL seconds",
                        t,
                        cx,
                    )))
                    .child(action(
                        "redis-expire",
                        ("Set TTL", "Set an expiration time for this key"),
                        t,
                        false,
                        |v| {
                            let ttl = seconds(v.inputs[TTL].text());
                            v.ask(ttl.map(|s| Pending {
                                description: format!("Expire this key in {s} seconds"),
                                action: Mutation::Key(Change::Expire(s.into())),
                            }));
                        },
                        cx,
                    ))
                    .when(d.key.ttl_ms >= 0, |r| {
                        r.child(action(
                            "redis-persist",
                            ("Remove TTL", "Remove the expiration time from this key"),
                            t,
                            false,
                            |v| {
                                v.ask(Ok(Pending {
                                    description: "Remove this key’s expiry".into(),
                                    action: Mutation::Key(Change::Persist),
                                }));
                            },
                            cx,
                        ))
                    })
                    .child(div().flex_1())
                    .child(
                        button("redis-delete", "Delete key…", t, false)
                            .debug_selector(|| "redis-delete".into())
                            .text_color(t.danger)
                            .on_click(cx.listener(|u, _, _, cx| {
                                if let Some(v) = u.redis_mut() {
                                    v.ask(Ok(Pending {
                                        description:
                                            "Permanently delete this key and its entire value"
                                                .into(),
                                        action: Mutation::Key(Change::Delete),
                                    }));
                                }
                                cx.notify();
                            })),
                    ),
            );
        } else if !read_only && !self.working {
            info = info.child(caption(
                "Editing requires a fresh, watched key. Refresh and verify WATCH permissions.",
                t,
            ));
        }
        let add = match kind {
            "list" => Some("Append"),
            "set" | "zset" => Some("Add member"),
            "hash" => Some("Add field"),
            _ => None,
        };
        let label = match kind {
            "hash" => "Fields",
            "list" => "List items",
            "set" => "Members",
            "zset" => "Members and scores",
            "stream" => "Entries · view only",
            _ => "Value",
        };
        let mut head = div().flex().items_center().gap_2().child(
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label),
        );
        if let Some(label) = add.filter(|_| write) {
            head = head.child(action(
                "redis-add-item",
                (label, "Add an item to this key"),
                t,
                false,
                |v| v.start_edit(Editor::Add),
                cx,
            ));
        }
        if self.positions.len() > 1 || d.next.is_some() {
            head = head
                .child(control(
                    "redis-items-back",
                    ("Previous", "Previous page of values"),
                    t,
                    self.positions.len() > 1 && !self.working,
                    false,
                    move |u, cx| u.redis_item_page(id, -1, cx),
                    cx,
                ))
                .child(control(
                    "redis-items-more",
                    ("Next", "Next page of values"),
                    t,
                    d.next.is_some() && !self.working,
                    false,
                    move |u, cx| u.redis_item_page(id, 1, cx),
                    cx,
                ));
        }
        info = info.child(head);
        if d.size.is_none() {
            info = info.child(caption("This Redis type supports key metadata only.", t));
        }
        for (i, item) in d.items.iter().enumerate() {
            info = info.child(self.render_member(item, i, write, t, cx));
        }
        info.into_any_element()
    }

    fn render_member(
        &self,
        item: &Item,
        i: usize,
        write: bool,
        t: &Theme,
        cx: &mut Context<DbUi>,
    ) -> AnyElement {
        let kind = self.kind();
        let bytes = if kind == "set" {
            &item.name
        } else {
            &item.value
        };
        let binary = plain(bytes).is_none();
        let editable = write && !item.truncated;
        let mut row = div()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .min_w_0()
            .rounded_md()
            .border_1()
            .border_color(t.divider)
            .bg(t.panel);
        let mut controls = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text_muted)
                    .child(if matches!(kind, "string" | "set") {
                        if binary {
                            "Hex".to_owned()
                        } else {
                            "UTF-8".to_owned()
                        }
                    } else {
                        short(&item.name)
                    }),
            )
            .child(
                button(
                    ("redis-copy", i),
                    if binary {
                        "Copy hex"
                    } else if item.truncated {
                        "Copy preview"
                    } else {
                        "Copy"
                    },
                    t,
                    false,
                )
                .on_click(cx.listener(move |u, _, _, cx| {
                    if let Some(d) = u.redis_view().and_then(|v| v.detail.as_ref()) {
                        if let Some(r) = d.items.get(i) {
                            let data = if d.key.kind == "set" {
                                &r.name
                            } else {
                                &r.value
                            };
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(display(data)));
                        }
                    }
                })),
            );
        if editable && !binary && matches!(kind, "string" | "hash" | "list" | "zset") {
            controls = controls.child(
                button(
                    ("redis-edit", i),
                    if kind == "zset" { "Edit score" } else { "Edit" },
                    t,
                    false,
                )
                .when(i == 0, |row| {
                    row.debug_selector(|| "redis-first-edit".into())
                })
                .on_click(cx.listener(move |u, _, _, cx| {
                    if let Some(v) = u.redis_mut() {
                        v.start_edit(Editor::Change(i));
                    }
                    cx.notify();
                })),
            );
        }
        if editable && matches!(kind, "hash" | "set" | "zset") {
            controls = controls.child(button(("redis-remove", i), "Remove…", t, false).on_click(
                cx.listener(move |u, _, _, cx| {
                    if let Some(v) = u.redis_mut() {
                        v.review_remove(i);
                    }
                    cx.notify();
                }),
            ));
        }
        row = row.child(controls);
        if item.truncated {
            row = row.child(
                caption(
                    "Preview limited to 64 KiB per field. Editing is disabled.",
                    t,
                )
                .text_color(t.warning),
            );
        }
        if bytes.is_empty() {
            row = row.child(caption("Empty value", t));
        } else {
            row = row.child(
                div()
                    .id(("redis-bytes", i))
                    .max_h(metrics::scaled(310.))
                    .min_w_0()
                    .overflow_scroll()
                    .py_1()
                    .text_color(if binary { t.value_binary } else { t.text })
                    .child(display(bytes)),
            );
        }
        row.into_any_element()
    }
}

impl DbUi {
    fn redis_item_page(&mut self, id: ConnectionId, step: i32, cx: &mut Context<Self>) {
        let Some(key) = self
            .redis_views
            .get(&id)
            .and_then(|v| v.detail.as_ref())
            .map(|d| d.key.name.clone())
        else {
            return;
        };
        self.redis_open_key(id, key, step, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redis_previews_distinguish_text_and_binary_and_preserve_utf8() {
        let korean = "한".repeat(200);
        assert_eq!(short(korean.as_bytes()), format!("{}…", "한".repeat(170)));
        assert_eq!(review_name(b"0xff"), "\"0xff\"");
        assert_eq!(review_name(b"\xff"), "hex 0xff");
        assert_ne!(review_name(b"foo\nbar"), review_name("foo↵bar".as_bytes()));
        assert!(review_name(format!("{korean}end").as_bytes()).contains("end"));
        assert_eq!(count(1), "1 key");
        assert_eq!(count(2), "2 keys");
    }

    #[test]
    fn redis_expiry_is_explicit_and_preserves_zero_as_a_display_value_only() {
        assert_eq!(ttl(-1), "Persistent");
        assert_eq!(ttl(-2), "Expired");
        assert_eq!(ttl(0), "< 1 s");
        assert_eq!(ttl(61234), "1m 1s");
        assert_eq!(seconds(" 120 "), Ok(120));
        for text in ["", "0", "-1", "0.5", "4294967296"] {
            assert!(seconds(text).is_err());
        }
        let mut view = RedisView::default();
        view.start_edit(Editor::Create);
        assert!(view.prepare().is_err());
        view.inputs[NAME].set_text("key");
        view.inputs[TTL].set_text("0");
        assert!(view.prepare().is_err());
        view.inputs[TTL].set_text("");
        assert!(matches!(
            view.prepare().unwrap().action,
            Mutation::Create(_, _, None)
        ));
        view.inputs[VALUE].set_text("값".repeat(MAX_EDIT_BYTES / 3 + 1));
        assert!(view.prepare().is_err());
    }
}
