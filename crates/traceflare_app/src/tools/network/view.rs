//! The Network requests table: tabs, a filtered `DataTable`, and selection that syncs with the
//! shell's location.
//!
//! Requests are updated in place (a pending one completes, an error appears), so there is no
//! incremental append: every snapshot, filter, tab or range change recomputes the filter in
//! full, off the UI thread ([`compute`]). At most one job runs; inputs that arrive meanwhile are
//! picked up when it finishes. The UI thread only maps the visible rows.

use super::details::DetailsState;
use super::table::NetTable;
use super::toolbar::{toolbar_build, toolbar_key, toolbar_style};
use crate::facet::Facet;
use crate::nav::{EntryId, SessionTime, TimeRange};
use crate::session_model::SessionModel;
use crate::shell::strip::session_span;
use crate::tools::details_split::{DetailsSplit, Layout, SplitIds};
use gpui_kit::base::actions::Cancel;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::Size;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollStrategy, SharedString,
    Styled as _, Subscription, Task, TestSupportExt as _, Window, div,
};
use std::sync::Arc;
use traceflare_store::Snapshot;
use traceflare_store::net::StatusClass;
use traceflare_store::net_query::{
    ClassSet, MethodSet, NetFilter, NetTab, count_requests, filter_requests,
};
use traceflare_ui::tokens::{layout, motion, row};

/// What the Network table tells the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkEvent {
    /// The selection changed by a click (`None`: cleared). The shell pushes a history entry.
    Selected(Option<EntryId>),
    /// The selection moved by keyboard (or was dropped by a filter). The shell replaces the
    /// current history entry instead of pushing.
    Moved(Option<EntryId>),
    /// "Clear filters" also asks for the shared time range to go.
    ClearRange,
}

pub(super) const METHOD_CHIPS: [(&str, &str); 6] = [
    ("get", "GET"),
    ("post", "POST"),
    ("put", "PUT"),
    ("patch", "PATCH"),
    ("delete", "DELETE"),
    ("other", "OTHER"),
];

pub(super) const STATUS_CHIPS: [(&str, &str, StatusClass); 6] = [
    ("2xx", "2xx", StatusClass::Success),
    ("3xx", "3xx", StatusClass::Redirect),
    ("4xx", "4xx", StatusClass::ClientError),
    ("5xx", "5xx", StatusClass::ServerError),
    ("failed", "Failed", StatusClass::Failed),
    ("pending", "Pending", StatusClass::Pending),
];

const TABS: [NetTab; 3] = [NetTab::Requests, NetTab::WebSockets, NetTab::Errors];

/// What a filter job was computed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    /// The store the job read: generations restart with every session.
    session: u64,
    generation: u64,
    /// Bumped on every filter, tab or range change.
    version: u64,
}

struct JobResult {
    filtered: Arc<[u32]>,
    /// Whether any listed request is still pending (its waterfall bar grows).
    has_pending: bool,
    /// Requests matching every filter but with the Errors tab, for the tab's count.
    errors: usize,
    tab: NetTab,
}

/// Filters `snap` and counts its errors. O(records), parallel; runs off the UI thread.
fn compute(snap: &Snapshot, filter: &NetFilter) -> JobResult {
    let filtered: Arc<[u32]> = filter_requests(&snap.net, filter).into();
    let errors = count_requests(
        &snap.net,
        &NetFilter {
            tab: NetTab::Errors,
            ..filter.clone()
        },
    );
    let has_pending = filtered
        .iter()
        .any(|&seq| snap.net.request(seq as usize).status_class() == StatusClass::Pending);
    JobResult {
        filtered,
        has_pending,
        errors,
        tab: filter.tab,
    }
}

pub struct NetworkView {
    pub(super) session: Entity<SessionModel>,
    pub(super) filter: NetFilter,
    version: u64,
    /// The snapshot `filtered` refers to.
    pub(super) snap: Arc<Snapshot>,
    pub(super) filtered: Arc<[u32]>,
    pub(super) errors: usize,
    /// Whether a listed request is pending.
    has_pending: bool,
    pub(super) table: Entity<TableState<NetTable>>,
    /// The sequence number of the selected request.
    pub(super) selected: Option<u32>,
    /// The details pane and what it caches.
    pub(super) details: DetailsState,
    /// The list beside the details pane, or the pane over the list.
    pub(super) split: DetailsSplit,
    /// A selection from the location, waiting for the filter result it depends on.
    pending: Option<EntryId>,
    applied: Option<Key>,
    /// Whether the Network page is on screen; the filter only runs then.
    active: bool,
    running: bool,
    task: Option<Task<()>>,
    /// Set after `LOADING_DELAY` of a running job.
    pub(super) show_skeleton: bool,
    skeleton_task: Option<Task<()>>,
    /// Focus the table the next time it is drawn.
    focus_wanted: bool,
    pub(super) input: Entity<InputState>,
    /// The toolbar, replayed until what it shows changes. A scroll notifies this view but not it.
    toolbar: Entity<Facet<NetworkView>>,
    /// The text of the field the filter was last started for.
    query: SharedString,
    /// The recording clock's whole seconds at the last redraw, so pending bars grow.
    tick: Option<u64>,
    _table_sub: Subscription,
    _input_sub: Subscription,
    _session: Subscription,
}

impl EventEmitter<NetworkEvent> for NetworkView {}
impl EventEmitter<crate::tools::OpenLocation> for NetworkView {}

impl NetworkView {
    pub fn new(session: Entity<SessionModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let observed = cx.observe(&session, |this, _, cx| {
            this.clock_ticked(cx);
            this.details_session_changed(cx);
            this.request(cx);
        });
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by URL"));
        let input_sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.query_changed(cx),
                InputEvent::PressEnter { .. } => this.focus_table(window, cx),
                _ => {}
            },
        );
        let snap = session.read(cx).snapshot().clone();
        let table = cx.new(|cx| {
            TableState::new(NetTable::new(snap.clone()), window, cx)
                .loop_selection(false)
                .col_movable(false)
                .sortable(false)
        });
        let table_sub = cx.subscribe_in(
            &table,
            window,
            |this, _, event: &TableEvent, window, cx| match event {
                TableEvent::SelectRow(row) => {
                    this.row_selected(*row, window.last_input_was_keyboard(), cx);
                }
                TableEvent::ClearSelection => this.selection_cleared(cx),
                TableEvent::DoubleClickedRow(_) => this.open_details(cx),
                _ => {}
            },
        );
        let owner = cx.entity();
        let toolbar = cx.new(|fcx| {
            let mut facet = Facet::new(&owner, toolbar_build, toolbar_key, fcx);
            facet.also_observe(&input, fcx);
            facet
        });
        let split = DetailsSplit::new(
            SplitIds {
                split: "net-split",
                body: "net-body",
                overlay: "net-details-overlay",
            },
            layout::NET_LIST_MIN,
            window,
            cx,
        );
        Self {
            session,
            filter: NetFilter::default(),
            version: 0,
            snap,
            filtered: Arc::from(Vec::new()),
            errors: 0,
            has_pending: false,
            table,
            selected: None,
            details: DetailsState::new(),
            split,
            pending: None,
            applied: None,
            active: false,
            running: false,
            task: None,
            show_skeleton: false,
            skeleton_task: None,
            focus_wanted: false,
            input,
            toolbar,
            query: SharedString::default(),
            tick: None,
            _table_sub: table_sub,
            _input_sub: input_sub,
            _session: observed,
        }
    }

    pub fn focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.table.read(cx).focus_handle(cx)
    }

    fn focus_table(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Puts focus on the table when it is next drawn, so its keys work.
    pub fn request_focus(&mut self, cx: &mut Context<Self>) {
        self.focus_wanted = true;
        cx.notify();
    }

    /// Whether the Network page is on screen. The filter only runs while it is.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            if active {
                self.request(cx);
            }
        }
    }

    // ---- filter job ----

    /// Starts a filter job for the newest snapshot and filter unless one is current or running.
    fn request(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let snap = self.session.read(cx).snapshot();
        let key = Key {
            session: snap.session,
            generation: snap.generation,
            version: self.version,
        };
        // A running job re-reads the newest snapshot and filter when it finishes a round.
        if self.running || self.applied == Some(key) {
            return;
        }
        self.running = true;
        self.skeleton_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::LOADING_DELAY).await;
            this.update(cx, |this, cx| {
                this.show_skeleton = true;
                cx.notify();
            })
            .ok();
        }));
        self.task = Some(cx.spawn(async move |this, cx| {
            let mut done: Option<Key> = None;
            loop {
                let next = this.update(cx, |this, cx| {
                    let snap = this.session.read(cx).snapshot().clone();
                    let key = Key {
                        session: snap.session,
                        generation: snap.generation,
                        version: this.version,
                    };
                    if !this.active || done == Some(key) || this.applied == Some(key) {
                        this.finish_job(cx);
                        return None;
                    }
                    Some((key, snap, this.filter.clone()))
                });
                let Ok(Some((key, snap, filter))) = next else {
                    break;
                };
                let job_snap = snap.clone();
                let result = cx
                    .background_spawn(async move { compute(&job_snap, &filter) })
                    .await;
                done = Some(key);
                let applied = this.update(cx, |this, cx| {
                    // A result for an older filter, tab or range is dropped. An older snapshot
                    // is not: it is at most a frame behind, and the next round replaces it.
                    if this.version == key.version {
                        this.apply(key, snap, result, cx);
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        }));
    }

    fn finish_job(&mut self, cx: &mut Context<Self>) {
        self.running = false;
        self.skeleton_task = None;
        if self.show_skeleton {
            self.show_skeleton = false;
            cx.notify();
        }
    }

    /// Whether the table's last row is on screen (or there are no rows).
    fn at_bottom(&self, cx: &gpui_kit::App) -> bool {
        self.filtered.is_empty()
            || self.table.read(cx).visible_range().rows().end >= self.filtered.len()
    }

    /// Takes a finished job's result.
    fn apply(&mut self, key: Key, snap: Arc<Snapshot>, result: JobResult, cx: &mut Context<Self>) {
        let at_bottom = self.at_bottom(cx);
        let tab_changed = self.table.read(cx).delegate().tab != result.tab;
        self.applied = Some(key);
        self.errors = result.errors;
        self.has_pending = result.has_pending;
        self.filtered = result.filtered;
        self.snap = snap;
        let (snap, rows) = (self.snap.clone(), self.filtered.clone());
        self.table.update(cx, |table, cx| {
            table.delegate_mut().replace(snap, rows, result.tab);
            if tab_changed {
                table.refresh(cx);
            }
            cx.notify();
        });
        if let Some(id) = self.pending.take() {
            self.select_from_location(id, cx);
        } else if let Some(sel) = self.selected {
            match self.row_of(sel) {
                // The row may have moved (a filter dropped rows above it).
                Some(row) => {
                    if self.table.read(cx).selected_row() != Some(row) {
                        self.table.update(cx, |t, cx| t.set_selected_row(row, cx));
                    }
                }
                None => {
                    self.selected = None;
                    self.table.update(cx, |t, cx| t.clear_selection(cx));
                    cx.emit(NetworkEvent::Moved(None));
                }
            }
        }
        if self.selected.is_none() && !self.filtered.is_empty() {
            let last = self.filtered.len() - 1;
            if tab_changed {
                self.table.update(cx, |t, cx| t.scroll_to_row(0, cx));
            } else if at_bottom {
                self.table.update(cx, |t, cx| t.scroll_to_row(last, cx));
            }
        }
        cx.notify();
    }

    fn bump(&mut self, cx: &mut Context<Self>) {
        self.version += 1;
        self.request(cx);
        cx.notify();
    }

    /// A redraw per recording second keeps the bars of pending requests growing.
    fn clock_ticked(&mut self, cx: &mut Context<Self>) {
        let tick = self
            .session
            .read(cx)
            .recording_elapsed()
            .map(|d| d.as_secs());
        if tick != self.tick {
            self.tick = tick;
            // Only a pending request's bar grows with the clock; otherwise nothing changes.
            if self.active && self.has_pending {
                cx.notify();
            }
        }
    }

    // ---- filters ----

    pub fn set_tab(&mut self, tab: NetTab, cx: &mut Context<Self>) {
        if self.filter.tab != tab {
            self.filter.tab = tab;
            self.bump(cx);
        }
    }

    pub(super) fn tab_clicked(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(&tab) = TABS.get(index) {
            self.set_tab(tab, cx);
        }
    }

    /// The tab strip's labels; "Errors" carries its count when there is one.
    pub(super) fn tab_labels(&self) -> [String; 3] {
        let errors = if self.errors > 0 {
            format!("Errors {}", self.errors)
        } else {
            "Errors".to_string()
        };
        ["Requests".to_string(), "WebSockets".to_string(), errors]
    }

    pub(super) fn tab_index(&self) -> usize {
        TABS.iter().position(|t| *t == self.filter.tab).unwrap_or(0)
    }

    pub(super) fn method_clicked(&mut self, method: &'static str, cx: &mut Context<Self>) {
        // From "all", a click shows only that method; after that clicks add and remove methods,
        // and removing the last one goes back to all.
        if self.filter.methods == MethodSet::ALL {
            self.filter.methods = MethodSet::only(&[method]);
        } else {
            self.filter.methods.toggle(method);
            if !METHOD_CHIPS
                .iter()
                .any(|(_, m)| self.filter.methods.contains(m))
            {
                self.filter.methods = MethodSet::ALL;
            }
        }
        self.bump(cx);
    }

    pub(super) fn status_clicked(&mut self, class: StatusClass, cx: &mut Context<Self>) {
        if self.filter.classes == ClassSet::ALL {
            for c in StatusClass::ALL {
                if c != class {
                    self.filter.classes.toggle(c);
                }
            }
        } else {
            self.filter.classes.toggle(class);
            let any = STATUS_CHIPS
                .iter()
                .any(|(_, _, c)| self.filter.classes.contains(*c));
            if !any {
                self.filter.classes = ClassSet::ALL;
            }
        }
        self.bump(cx);
    }

    pub(super) fn set_host(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        self.filter.host = host;
        self.bump(cx);
    }

    /// Whether anything but the tab narrows the list.
    pub(super) fn filters_active(&self) -> bool {
        let f = &self.filter;
        !f.text.is_empty()
            || f.methods != MethodSet::ALL
            || f.classes != ClassSet::ALL
            || f.host.is_some()
            || f.range.is_some()
    }

    /// Resets every filter, the text field and, when one is set, the shared time range.
    pub fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = NetFilter {
            tab: self.filter.tab,
            range: self.filter.range,
            ..NetFilter::default()
        };
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.query = SharedString::default();
        if self.filter.range.is_some() {
            cx.emit(NetworkEvent::ClearRange);
        }
        self.bump(cx);
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value();
        // Enter repeats the last change; only a different value is a new query.
        if value == self.query {
            return;
        }
        self.query = value.clone();
        self.filter.text = value.to_string();
        self.bump(cx);
    }

    /// Whether the filter field is on screen.
    fn has_toolbar(&self, cx: &gpui_kit::App) -> bool {
        !self.session.read(cx).snapshot().net.is_empty()
    }

    /// Focuses the filter field (⌘F).
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_toolbar(cx) {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    // ---- location ----

    /// Takes the shared range and selection from the shell's location.
    pub fn set_location(
        &mut self,
        range: Option<TimeRange>,
        selection: Option<EntryId>,
        cx: &mut Context<Self>,
    ) {
        if range != self.filter.range {
            self.filter.range = range;
            self.bump(cx);
        }
        match selection {
            None => {
                self.pending = None;
                if self.selected.take().is_some() {
                    self.table.update(cx, |t, cx| t.clear_selection(cx));
                    cx.notify();
                }
            }
            Some(id) => {
                if self.selected_id() == Some(id) {
                    self.pending = None;
                    return;
                }
                self.pending = Some(id);
                if self.settled() {
                    self.pending = None;
                    self.select_from_location(id, cx);
                }
            }
        }
    }

    /// Whether the rows on screen are for the current filter and nothing is being computed.
    fn settled(&self) -> bool {
        !self.running && self.applied.is_some_and(|k| k.version == self.version)
    }

    fn selected_id(&self) -> Option<EntryId> {
        let seq = self.selected? as usize;
        self.snap.net.get(seq).map(|r| r.id)
    }

    /// The table row showing request `seq`.
    fn row_of(&self, seq: u32) -> Option<usize> {
        self.filtered.binary_search(&seq).ok()
    }

    /// Selects and reveals `id`; clears the selection, silently, if it is not in the list.
    fn select_from_location(&mut self, id: EntryId, cx: &mut Context<Self>) {
        let seq = u32::try_from(id.seq).ok().filter(|&s| {
            self.row_of(s).is_some() && self.snap.net.get(s as usize).is_some_and(|r| r.id == id)
        });
        match seq.and_then(|s| self.row_of(s).map(|row| (s, row))) {
            Some((seq, row)) => {
                self.selected = Some(seq);
                // The table reports the selection back; it matches, so nothing more is sent.
                self.table.update(cx, |t, cx| t.set_selected_row(row, cx));
            }
            None => {
                if self.selected.take().is_some() {
                    self.table.update(cx, |t, cx| t.clear_selection(cx));
                }
            }
        }
        self.sync_related(cx);
        cx.notify();
    }

    // ---- selection and keys ----

    /// The table selected a row: by a click, or by its own keys (`by_key`).
    fn row_selected(&mut self, row: usize, by_key: bool, cx: &mut Context<Self>) {
        let Some(&seq) = self.filtered.get(row) else {
            return;
        };
        if self.selected == Some(seq) {
            return;
        }
        self.selected = Some(seq);
        let id = self.snap.net.request(seq as usize).id;
        cx.emit(if by_key {
            NetworkEvent::Moved(Some(id))
        } else {
            NetworkEvent::Selected(Some(id))
        });
        self.sync_related(cx);
        cx.notify();
    }

    /// The table dropped its selection (Escape in the table). Like a key press, it replaces the
    /// history entry rather than pushing one.
    fn selection_cleared(&mut self, cx: &mut Context<Self>) {
        if self.selected.take().is_some() {
            cx.emit(NetworkEvent::Moved(None));
            cx.notify();
        }
    }

    fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(last) = self.filtered.len().checked_sub(1) else {
            return;
        };
        let current = self.selected.and_then(|s| self.row_of(s));
        let row = match current {
            Some(i) if forward => (i + 1).min(last),
            Some(i) => i.saturating_sub(1),
            None if forward => 0,
            None => last,
        };
        let seq = self.filtered[row];
        self.selected = Some(seq);
        self.table.update(cx, |t, cx| t.set_selected_row(row, cx));
        let id = self.snap.net.request(seq as usize).id;
        cx.emit(NetworkEvent::Moved(Some(id)));
        self.sync_related(cx);
        cx.notify();
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        self.move_selection(true, cx);
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        self.move_selection(false, cx);
    }

    /// Whether the rows shown are for the current filter and nothing is being computed.
    pub fn is_settled(&self) -> bool {
        !self.running && self.applied.is_some_and(|k| k.version == self.version)
    }

    /// Scrolls `row` to the top of the table (the benchmark's scripted scroll).
    ///
    /// Strict, so a few rows at a time really move the table. The non-strict call keeps a row
    /// that is already on screen where it is and then jumps a whole page, which is not a scroll.
    pub fn scroll_to_row(&self, row: usize, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            t.vertical_scroll_handle
                .scroll_to_item_strict(row, ScrollStrategy::Top);
            cx.notify();
        });
    }

    /// Sets the filter field and runs the filter, as typing would.
    pub fn set_filter_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.set_value(text.to_string(), window, cx)
        });
        self.query_changed(cx);
    }

    // ---- test access ----

    #[cfg(test)]
    pub fn details_open(&self) -> bool {
        self.details.open
    }

    #[cfg(test)]
    pub fn visible_rows(&self, cx: &gpui_kit::App) -> usize {
        self.table.read(cx).visible_range().rows().len()
    }

    pub fn filtered_len(&self) -> usize {
        self.filtered.len()
    }

    #[cfg(test)]
    pub fn error_count(&self) -> usize {
        self.errors
    }

    #[cfg(test)]
    pub fn selected(&self) -> Option<u32> {
        self.selected
    }

    #[cfg(test)]
    pub fn table_selected_row(&self, cx: &gpui_kit::App) -> Option<usize> {
        self.table.read(cx).selected_row()
    }

    #[cfg(test)]
    pub fn column_count(&self, cx: &gpui_kit::App) -> usize {
        use gpui_kit::component::table::TableDelegate as _;
        self.table.read(cx).delegate().columns_count(cx)
    }

    #[cfg(test)]
    pub fn cell_text(&self, row: usize, col: usize, cx: &gpui_kit::App) -> String {
        use gpui_kit::component::table::TableDelegate as _;
        self.table
            .read(cx)
            .delegate()
            .cell_label(row, col, cx)
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn filter_text(&self, cx: &gpui_kit::App) -> SharedString {
        self.input.read(cx).value()
    }

    #[cfg(test)]
    pub fn filter_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        gpui_kit::Focusable::focus_handle(self.input.read(cx), cx).is_focused(window)
    }

    #[cfg(test)]
    pub fn visible_end(&self, cx: &gpui_kit::App) -> usize {
        self.table.read(cx).visible_range().rows().end
    }
}

impl Render for NetworkView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::bump(crate::perf::Counter::NetworkView, 1);
        // The table is not on screen until a filter job has produced rows, so the request waits.
        if self.focus_wanted && !self.filtered.is_empty() {
            self.focus_wanted = false;
            // Not while the user is typing: a range drag or a status change must not pull
            // focus out of the filter field or the palette.
            if !window.context_stack().iter().any(|c| c.contains("Input")) {
                self.focus_table(window, cx);
            }
        }
        // The waterfall's axis: the whole session, with pending requests running to now.
        let session = self.session.read(cx);
        let recording_now = session.recording_elapsed().and_then(|e| {
            let run = self.snap.runs.last()?;
            Some(SessionTime(run.started.0 + e.as_nanos() as u64))
        });
        let span = session_span(&self.snap, recording_now);
        let now = recording_now.unwrap_or_else(|| self.snap.latest_time());
        self.table.update(cx, |table, _| {
            let d = table.delegate_mut();
            d.span = span;
            d.now = now;
        });
        let body = if self.applied.is_none() {
            div().flex_1().into_any_element()
        } else if self.filtered.is_empty() {
            self.render_empty(cx)
        } else {
            div()
                .id("net-list")
                .test_support()
                .flex_1()
                .min_h_0()
                .w_full()
                // The table takes Escape for itself, so details close before it sees the key.
                .capture_action(cx.listener(|this, _: &Cancel, _, cx| {
                    if this.close_details(cx) {
                        cx.stop_propagation();
                    }
                }))
                .child(
                    DataTable::new(&self.table)
                        .bordered(false)
                        .with_size(Size::Size(row::TABLE)),
                )
                .into_any_element()
        };
        // Over the list, the pane shows nothing until a request is selected.
        let pane = (self.details.open
            && !self.filtered.is_empty()
            && (self.selected.is_some() || self.split.layout(window) == Layout::SideBySide))
            .then(|| self.render_details(window, cx));
        let content = self
            .split
            .render(body, &self.focus_handle(cx), pane, window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_tabs(cx))
            .children(
                self.has_toolbar(cx)
                    .then(|| self.toolbar.clone().cached(toolbar_style())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::{Location, Page, Selection, SessionTime, Tool};
    use crate::test_support::{
        app_info, connected, exists, open_shell_fake, open_shell_snapshot, press, request,
        snapshot, writer,
    };
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, VisualTestContext};
    use traceflare_store::net_query::{NetFilter, count_requests, filter_requests};
    use traceflare_store::time::RunId;

    const MS: u64 = 1_000_000;

    fn frame(cx: &mut VisualTestContext) {
        for _ in 0..2 {
            cx.update(|window, cx| window.render_frame(cx));
        }
    }

    /// The fields of the `i`-th test request: host, method, status (`None` = pending).
    fn spec(i: usize) -> (&'static str, &'static str, Option<u16>) {
        let host = if i.is_multiple_of(2) {
            "a.com"
        } else {
            "b.com"
        };
        let method = if i % 3 == 1 { "POST" } else { "GET" };
        let status = match i {
            _ if i % 17 == 16 => None,
            _ if i % 10 == 9 => Some(500),
            _ if i % 10 == 4 => Some(404),
            _ => Some(200),
        };
        (host, method, status)
    }

    fn url(i: usize) -> String {
        format!("http://{}/item/{i}", spec(i).0)
    }

    fn feed(w: &mut traceflare_store::SessionWriter, run: RunId, from: usize, to: usize) {
        for i in from..to {
            let (_, method, status) = spec(i);
            let start = i as u64 * 100;
            let end = status.map(|_| start + 50);
            request(w, run, method, &url(i), status, start, end);
        }
    }

    fn count(n: usize, f: impl Fn(usize) -> bool) -> usize {
        (0..n).filter(|&i| f(i)).count()
    }

    fn open_network(
        cx: &mut TestAppContext,
        n: usize,
    ) -> (
        gpui_kit::Entity<crate::shell::MainWindow>,
        gpui_kit::Entity<NetworkView>,
        &mut VisualTestContext,
    ) {
        let snap = snapshot(|w, run| feed(w, run, 0, n));
        let (shell, cx) = open_shell_snapshot(cx, snap);
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        frame(cx);
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        (shell, view, cx)
    }

    fn click(cx: &mut VisualTestContext, id: &'static str) {
        frame(cx);
        cx.update(|window, cx| window.click(id, cx));
        cx.run_until_parked();
        frame(cx);
    }

    fn click_tab(cx: &mut VisualTestContext, ix: usize) {
        frame(cx);
        cx.update(|window, cx| window.within("net-tabs").click(ix, cx));
        cx.run_until_parked();
        frame(cx);
    }

    fn click_row(cx: &mut VisualTestContext, row: usize) {
        frame(cx);
        cx.update(|window, cx| window.click(("row", row), cx));
        cx.run_until_parked();
        frame(cx);
    }

    fn label(cx: &mut VisualTestContext, id: &'static str) -> Option<String> {
        frame(cx);
        cx.update(|window, _| {
            window
                .try_find(id)
                .and_then(|e| e.label().map(str::to_string))
        })
    }

    fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()))
    }

    fn filtered(view: &gpui_kit::Entity<NetworkView>, cx: &mut VisualTestContext) -> usize {
        view.read_with(cx, |v, _| v.filtered_len())
    }

    /// Cells built by one frame with `n` requests, and the rows the table shows.
    fn cells_in_a_frame(cx: &mut TestAppContext, n: usize) -> (usize, usize) {
        let snap = snapshot(|w, run| traceflare_store::synth::requests(w, run, n, 7));
        let (shell, cx) = open_shell_snapshot(cx, snap);
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        frame(cx);
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        assert_eq!(filtered(&view, cx), n);
        super::super::table::CELLS.with(|c| c.set(0));
        cx.update(|window, cx| window.render_frame(cx));
        let calls = super::super::table::CELLS.with(|c| c.get());
        let columns = view.read_with(cx, |v, cx| v.column_count(cx));
        let visible = view.read_with(cx, |v, cx| v.visible_rows(cx));
        println!("{n} requests: {calls} cells for {visible} visible rows of {columns} columns");
        (calls, visible * columns)
    }

    #[gpui_kit::test]
    fn renders_only_visible_rows_at_100k(cx: &mut TestAppContext) {
        // The table draws (visible rows + overscan) x columns cells whatever the window size,
        // and never a number that follows the 100,000 requests.
        const OVERSCAN_ROWS: usize = 4;
        let (small, small_visible) = cells_in_a_frame(cx, 1_000);
        let (large, large_visible) = cells_in_a_frame(cx, 100_000);
        assert!(small > 0 && large > 0);
        assert_eq!(
            small_visible, large_visible,
            "same window, same visible rows"
        );
        assert!(
            large <= small_visible + OVERSCAN_ROWS * 7,
            "{large} cells for {large_visible} visible cells"
        );
        assert_eq!(small, large, "1k and 100k requests build the same cells");
    }

    #[gpui_kit::test]
    fn filter_text_narrows_rows(cx: &mut TestAppContext) {
        let (_shell, view, cx) = open_network(cx, 200);
        assert_eq!(filtered(&view, cx), 200);
        press(cx, "cmd-f", "ctrl-f");
        cx.simulate_input("item/19");
        cx.run_until_parked();
        assert_eq!(
            filtered(&view, cx),
            count(200, |i| url(i).contains("item/19"))
        );
        assert_eq!(filtered(&view, cx), 11);
    }

    #[gpui_kit::test]
    fn status_and_method_chips_filter(cx: &mut TestAppContext) {
        let (_shell, view, cx) = open_network(cx, 200);
        click(cx, "net-status-5xx");
        assert_eq!(filtered(&view, cx), count(200, |i| spec(i).2 == Some(500)));
        click(cx, "net-status-5xx");
        assert_eq!(filtered(&view, cx), 200, "removing the last chip shows all");
        click(cx, "net-status-pending");
        assert_eq!(filtered(&view, cx), count(200, |i| spec(i).2.is_none()));
        click(cx, "net-status-pending");
        click(cx, "net-method-post");
        assert_eq!(filtered(&view, cx), count(200, |i| spec(i).1 == "POST"));
    }

    #[gpui_kit::test]
    fn errors_tab_shows_only_errors_and_its_count(cx: &mut TestAppContext) {
        let (_shell, view, cx) = open_network(cx, 200);
        let errors = count(200, |i| matches!(spec(i).2, Some(404 | 500)));
        assert!(errors > 0);
        assert_eq!(
            view.read_with(cx, |v, _| v.tab_labels()),
            [
                "Requests".to_string(),
                "WebSockets".to_string(),
                format!("Errors {errors}")
            ]
        );
        click_tab(cx, 2);
        assert_eq!(filtered(&view, cx), errors);
        assert_eq!(view.read_with(cx, |v, _| v.error_count()), errors);
        click_tab(cx, 0);
        assert_eq!(filtered(&view, cx), 200);
    }

    #[gpui_kit::test]
    fn errors_label_is_plain_without_errors(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            request(w, run, "GET", "http://a.com/ok", Some(200), 0, Some(5));
        });
        let (shell, cx) = open_shell_snapshot(cx, snap);
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        assert_eq!(view.read_with(cx, |v, _| v.tab_labels())[2], "Errors");
    }

    #[gpui_kit::test]
    fn websockets_tab_columns(cx: &mut TestAppContext) {
        use traceflare_store::net::{HttpUpdate, SocketUpdate};
        let snap = snapshot(|w, run| {
            request(w, run, "GET", "http://a.com/plain", Some(200), 0, Some(5));
            for (n, (port, end)) in [(8001u16, None), (8002, Some(900u64)), (8003, None)]
                .into_iter()
                .enumerate()
            {
                let start = 100 * (n as u64 + 1);
                w.upsert_request(HttpUpdate {
                    run,
                    isolate: "i".into(),
                    vm_id: format!("ws{n}"),
                    method: "GET".into(),
                    url: format!("ws://a.com:{port}/socket"),
                    start: SessionTime(start * MS),
                    start_clamped: false,
                    request_sent: None,
                    response_start: None,
                    end: Some(SessionTime((start + 5) * MS)),
                    status: Some(101),
                    reason: None,
                    request_headers: vec![],
                    response_headers: vec![],
                    request_content_length: None,
                    response_content_length: None,
                    events: vec![],
                    error: None,
                    websocket: true,
                    remote: Some(("127.0.0.1".into(), port)),
                });
                // The third connection has no socket yet.
                if port != 8003 {
                    w.upsert_socket(SocketUpdate {
                        run,
                        isolate: "i".into(),
                        vm_id: format!("s{n}"),
                        address: "127.0.0.1".into(),
                        port,
                        kind: "tcp".into(),
                        start: SessionTime(start * MS),
                        end: end.map(|e| SessionTime(e * MS)),
                        read_bytes: 2048 * (n as u64 + 1),
                        write_bytes: 12,
                        last_read: Some(SessionTime(65_000 * MS)),
                        last_write: None,
                    });
                }
            }
        });
        let (shell, cx) = open_shell_snapshot(cx, snap);
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        let view = shell.read_with(cx, |v, _| v.network_view().clone());
        click_tab(cx, 1);
        assert_eq!(filtered(&view, cx), 3);
        assert_eq!(view.read_with(cx, |v, cx| v.column_count(cx)), 5);
        let text = |cx: &mut VisualTestContext, row, col| {
            view.read_with(cx, |v, cx| v.cell_text(row, col, cx))
        };
        assert_eq!(text(cx, 0, 0), "ws://a.com:8001/socket");
        assert_eq!(text(cx, 0, 1), "Open");
        assert_eq!(text(cx, 1, 1), "Closed");
        assert_eq!(text(cx, 2, 1), "Unknown");
        assert_eq!(text(cx, 0, 2), "12 B");
        assert_eq!(text(cx, 0, 3), "2.0 KB");
        assert_eq!(text(cx, 0, 4), "1:05");
        assert_eq!(text(cx, 2, 2), "\u{2013}");
        click_tab(cx, 0);
        assert_eq!(view.read_with(cx, |v, cx| v.column_count(cx)), 7);
    }

    #[gpui_kit::test]
    fn j_and_k_move_the_selection(cx: &mut TestAppContext) {
        let (shell, view, cx) = open_network(cx, 50);
        let back = shell.read_with(cx, |s, _| s.history().back_len());
        cx.simulate_keystrokes("j");
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(0));
        cx.simulate_keystrokes("j j");
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(2));
        cx.simulate_keystrokes("k");
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(1));
        cx.simulate_keystrokes("up");
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(0));
        cx.simulate_keystrokes("k");
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |v, _| v.selected()),
            Some(0),
            "selection does not wrap"
        );
        let (selection, now_back) =
            shell.read_with(cx, |s, _| (s.current().selection, s.history().back_len()));
        assert!(matches!(selection, Some(Selection::Request(id)) if id.seq == 0));
        assert_eq!(now_back, back, "keyboard movement adds no Back step");
    }

    #[gpui_kit::test]
    fn selection_round_trips_through_location(cx: &mut TestAppContext) {
        let (shell, view, cx) = open_network(cx, 12);
        let back = shell.read_with(cx, |s, _| s.history().back_len());
        click_row(cx, 3);
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(3));
        let (selection, now_back) =
            shell.read_with(cx, |s, _| (s.current().selection, s.history().back_len()));
        let id = match selection {
            Some(Selection::Request(id)) => id,
            other => panic!("{other:?}"),
        };
        assert_eq!(id.seq, 3);
        assert_eq!(now_back, back + 1, "a click pushes");
        // Navigate to another request: the table follows.
        let mut to = shell.read_with(cx, |s, _| s.current().clone());
        to.selection = Some(Selection::Request(traceflare_store::time::EntryId {
            run: id.run,
            seq: 7,
        }));
        shell.update_in(cx, |s, w, cx| s.navigate(to, w, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(7));
        assert_eq!(
            view.read_with(cx, |v, cx| v.table_selected_row(cx)),
            Some(7)
        );
        // Back returns to the clicked row; clearing the location clears the table.
        press(cx, "cmd-[", "ctrl-[");
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(3));
        let to = Location {
            page: Page::Tool(Tool::Network),
            selection: None,
            range: None,
        };
        shell.update_in(cx, |s, w, cx| s.navigate(to, w, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected()), None);
        assert_eq!(view.read_with(cx, |v, cx| v.table_selected_row(cx)), None);
    }

    #[gpui_kit::test]
    fn range_filters_requests(cx: &mut TestAppContext) {
        let (shell, view, cx) = open_network(cx, 200);
        let range = crate::nav::TimeRange::new(SessionTime(1_000 * MS), SessionTime(2_000 * MS));
        let mut to = shell.read_with(cx, |s, _| s.current().clone());
        to.range = Some(range);
        shell.update_in(cx, |s, w, cx| s.navigate(to, w, cx));
        cx.run_until_parked();
        let expected = {
            let snap = shell.read_with(cx, |s, cx| s.session().read(cx).snapshot().clone());
            let f = NetFilter {
                range: Some(range),
                ..NetFilter::default()
            };
            assert_eq!(
                filter_requests(&snap.net, &f).len(),
                count_requests(&snap.net, &f)
            );
            count_requests(&snap.net, &f)
        };
        assert!(expected > 0 && expected < 200);
        assert_eq!(filtered(&view, cx), expected);
    }

    #[gpui_kit::test]
    fn copy_url_from_context_menu(cx: &mut TestAppContext) {
        let (_shell, _view, cx) = open_network(cx, 20);
        frame(cx);
        cx.update(|window, cx| window.right_click(("row", 1usize), cx));
        cx.run_until_parked();
        frame(cx);
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_eq!(clipboard(cx), Some(url(1)));
        cx.update(|window, cx| window.right_click(("row", 2usize), cx));
        cx.run_until_parked();
        frame(cx);
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        let json = clipboard(cx).unwrap();
        let (_, method, status) = spec(2);
        assert_eq!(
            json,
            format!(
                r#"{{"method":"{method}","url":"{}","status":{},"duration_ms":50,"size":null,"start":"0:00.200"}}"#,
                url(2),
                status.unwrap()
            )
        );
    }

    #[gpui_kit::test]
    fn empty_states_per_tab(cx: &mut TestAppContext) {
        use super::super::model::empty_label;
        use traceflare_store::net_query::NetTab;
        let (shell, cx, h) = open_shell_fake(cx);
        h.status.send(connected("demo", true)).unwrap();
        cx.run_until_parked();
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        let _ = shell;
        assert_eq!(label(cx, "net-empty"), Some(empty_label(NetTab::Requests)));
        click_tab(cx, 1);
        assert_eq!(
            label(cx, "net-empty"),
            Some(empty_label(NetTab::WebSockets))
        );
        click_tab(cx, 2);
        assert_eq!(
            label(cx, "net-empty").as_deref(),
            Some("No failed requests.")
        );
    }

    #[gpui_kit::test]
    fn filters_that_exclude_everything_offer_to_clear(cx: &mut TestAppContext) {
        let (_shell, view, cx) = open_network(cx, 50);
        press(cx, "cmd-f", "ctrl-f");
        cx.simulate_input("zzz-nothing");
        cx.run_until_parked();
        assert_eq!(filtered(&view, cx), 0);
        assert_eq!(
            label(cx, "net-empty").as_deref(),
            Some("No requests match your filters.")
        );
        assert!(exists(cx, "net-clear-filters"));
        click(cx, "net-clear-filters");
        assert_eq!(filtered(&view, cx), 50);
        assert!(!exists(cx, "net-clear-filters"));
        assert_eq!(view.read_with(cx, |v, cx| v.filter_text(cx)), "");
    }

    #[gpui_kit::test]
    fn cmd_f_focuses_the_filter_only_on_network(cx: &mut TestAppContext) {
        let (_shell, view, cx) = open_network(cx, 20);
        assert!(!cx.update(|w, cx| view.read(cx).filter_focused(w, cx)));
        press(cx, "cmd-f", "ctrl-f");
        assert!(cx.update(|w, cx| view.read(cx).filter_focused(w, cx)));
    }

    #[gpui_kit::test]
    fn new_requests_do_not_move_the_selection_and_follow_at_the_bottom(cx: &mut TestAppContext) {
        let (shell, cx, h) = open_shell_fake(cx);
        let (mut w, run) = writer();
        feed(&mut w, run, 0, 100);
        h.status.send(connected("demo", true)).unwrap();
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        frame(cx);
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        let end = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.visible_end(cx));
        assert_eq!(end(cx), 100, "the last row is on screen");
        feed(&mut w, run, 100, 160);
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        frame(cx);
        assert_eq!(filtered(&view, cx), 160);
        assert_eq!(
            end(cx),
            160,
            "nothing selected and at the bottom: stays there"
        );
        // Select the last row: later requests leave the selection and the view alone.
        click_row(cx, 159);
        feed(&mut w, run, 160, 220);
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        frame(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(159));
        assert_eq!(end(cx), 160, "a selection keeps its place");
    }

    #[gpui_kit::test]
    fn a_pending_request_completes_in_place(cx: &mut TestAppContext) {
        let (shell, cx, h) = open_shell_fake(cx);
        let (mut w, run) = writer();
        request(&mut w, run, "GET", "http://a.com/slow", None, 0, None);
        h.status.send(connected("demo", true)).unwrap();
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        assert_eq!(view.read_with(cx, |v, cx| v.cell_text(0, 3, cx)), "Pending");
        request(
            &mut w,
            run,
            "GET",
            "http://a.com/slow",
            Some(500),
            0,
            Some(400),
        );
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, cx| v.cell_text(0, 3, cx)), "500");
        assert_eq!(view.read_with(cx, |v, _| v.error_count()), 1);
        let _ = app_info;
    }

    #[gpui_kit::test]
    fn a_new_session_with_the_same_generation_replaces_the_rows(cx: &mut TestAppContext) {
        let (shell, cx, h) = open_shell_fake(cx);
        let (mut w, run) = writer();
        for i in 0..30 {
            put(&mut w, run, i, |_| {});
        }
        let first = w.publish();
        h.status.send(connected("demo", true)).unwrap();
        h.snaps.send(first.clone()).unwrap();
        cx.run_until_parked();
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        frame(cx);
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        assert_eq!(filtered(&view, cx), 30);
        let (mut w2, run2) = writer();
        for i in 0..12 {
            put(&mut w2, run2, i, |_| {});
        }
        let second = w2.publish();
        assert_eq!(first.generation, second.generation);
        assert_ne!(first.session, second.session);
        h.snaps.send(second).unwrap();
        cx.run_until_parked();
        assert_eq!(filtered(&view, cx), 12);
    }

    #[gpui_kit::test]
    fn a_full_body_wait_does_not_survive_a_new_session(cx: &mut TestAppContext) {
        let truncated = |w: &mut traceflare_store::SessionWriter, run: RunId| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, body(&[b'a'; 1024], 4096));
        };
        let (shell, view, cx, h, _w, _run) = connected_with(cx, truncated);
        click(cx, "net-load-full");
        let loads = |h: &crate::test_support::FakeHandle| {
            h.commands()
                .iter()
                .filter(|c| c.starts_with("load_full_body"))
                .count()
        };
        assert_eq!(loads(&h), 1);
        // A new session (a later generation, so only the session differs from the old one).
        let (mut w2, run2) = writer();
        truncated(&mut w2, run2);
        let _ = w2.publish();
        put(&mut w2, run2, 1, |_| {});
        h.snaps.send(w2.publish()).unwrap();
        cx.run_until_parked();
        frame(cx);
        let _ = shell;
        click_row(cx, 0);
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(0));
        assert!(present(cx, "net-load-full"), "no spinner from the old wait");
        click(cx, "net-load-full");
        assert_eq!(loads(&h), 2, "the new session's request can be loaded");
    }

    // ---- details (Task 19) and the Task 18 carry-overs ----

    use super::super::details::{RENDER_JOBS, load_full_hint};
    use std::sync::Arc as StdArc;
    use traceflare_store::net::{BodyKind, BodyState, HttpUpdate};
    use traceflare_store::time::EntryId;

    fn body(bytes: &[u8], full: u64) -> BodyState {
        BodyState::Captured(traceflare_store::net::Body {
            bytes: StdArc::from(bytes.to_vec()),
            full_len: full,
        })
    }

    /// Adds request `seq` (started at `seq` seconds) after `tweak` has shaped it.
    fn put(
        w: &mut traceflare_store::SessionWriter,
        run: RunId,
        seq: u64,
        tweak: impl FnOnce(&mut HttpUpdate),
    ) -> EntryId {
        let mut u = HttpUpdate {
            run,
            isolate: "i".into(),
            vm_id: format!("r{seq}"),
            method: "POST".into(),
            url: format!("http://a.com/item/{seq}?x=1"),
            start: SessionTime(seq * 1_000 * MS),
            start_clamped: false,
            request_sent: None,
            response_start: None,
            end: Some(SessionTime((seq * 1_000 + 182) * MS)),
            status: Some(200),
            reason: None,
            request_headers: vec![("Content-Type".into(), vec!["application/json".into()])],
            response_headers: vec![
                ("x-b".into(), vec!["1".into(), "2".into()]),
                ("Content-Type".into(), vec!["application/json".into()]),
                ("a-first".into(), vec!["z".into()]),
            ],
            request_content_length: None,
            response_content_length: None,
            events: vec![
                (
                    "Connection established".into(),
                    SessionTime((seq * 1_000 + 20) * MS),
                ),
                ("Request sent".into(), SessionTime((seq * 1_000 + 40) * MS)),
            ],
            error: None,
            websocket: false,
            remote: None,
        };
        tweak(&mut u);
        w.upsert_request(u).id
    }

    /// Opens Network over `snap`, selects row `row` and presses Enter.
    fn open_details_over(
        cx: &mut TestAppContext,
        snap: StdArc<traceflare_store::Snapshot>,
        row: usize,
    ) -> (
        gpui_kit::Entity<crate::shell::MainWindow>,
        gpui_kit::Entity<NetworkView>,
        &mut VisualTestContext,
    ) {
        let (shell, cx) = open_shell_snapshot(cx, snap);
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        frame(cx);
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        click_row(cx, row);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        frame(cx);
        (shell, view, cx)
    }

    fn present(cx: &mut VisualTestContext, id: &str) -> bool {
        frame(cx);
        cx.update(|window, _| window.try_find(id.to_string()).is_some())
    }

    fn text_of(cx: &mut VisualTestContext, id: &str) -> Option<String> {
        frame(cx);
        cx.update(|window, _| {
            window
                .try_find(id.to_string())
                .and_then(|e| e.label().map(str::to_string))
        })
    }

    fn one_request(tweak: impl FnOnce(&mut HttpUpdate)) -> StdArc<traceflare_store::Snapshot> {
        snapshot(|w, run| {
            put(w, run, 0, tweak);
        })
    }

    #[gpui_kit::test]
    fn details_open_on_selection_with_sections(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |u| {
                u.error = None;
            });
            w.set_body_state(id, BodyKind::Response, body(br#"{"a":1,"b":[true]}"#, 18));
            put(w, run, 1, |u| {
                u.status = None;
                u.end = None;
                u.error = Some("SocketException: refused".into());
            });
        });
        let (_shell, view, cx) = open_details_over(cx, snap, 0);
        assert!(view.read_with(cx, |v, _| v.details_open()));
        assert!(present(cx, "net-details"));
        assert_eq!(
            text_of(cx, "net-details-url").as_deref(),
            Some("http://a.com/item/0?x=1")
        );
        assert_eq!(text_of(cx, "net-details-method").as_deref(), Some("POST"));
        assert_eq!(text_of(cx, "net-details-status").as_deref(), Some("200"));
        assert_eq!(
            text_of(cx, "net-details-duration").as_deref(),
            Some("182 ms")
        );
        for sec in [
            "overview",
            "request-headers",
            "response-headers",
            "request-body",
            "response-body",
            "timing",
        ] {
            assert!(present(cx, &format!("net-sec-{sec}")), "{sec}");
        }
        assert!(!present(cx, "net-sec-error"), "no error, no section");
        assert_eq!(
            text_of(cx, "net-overview-start").as_deref(),
            Some("0:00.000")
        );
        assert_eq!(text_of(cx, "net-overview-run").as_deref(), Some("Run 1"));
        assert!(!present(cx, "net-before-capture"));
        // Headers are sorted by name, multi-values joined.
        assert_eq!(
            text_of(cx, "net-response-headers-0").as_deref(),
            Some("a-first: z")
        );
        assert_eq!(
            text_of(cx, "net-response-headers-1").as_deref(),
            Some("Content-Type: application/json")
        );
        assert_eq!(
            text_of(cx, "net-response-headers-2").as_deref(),
            Some("x-b: 1, 2")
        );
        // Timing offsets and the total.
        assert_eq!(
            text_of(cx, "net-timing-0").as_deref(),
            Some("Connection established: +20 ms")
        );
        assert_eq!(
            text_of(cx, "net-timing-1").as_deref(),
            Some("Request sent: +40 ms")
        );
        assert_eq!(
            text_of(cx, "net-timing-total").as_deref(),
            Some("Total: 182 ms")
        );
        // The JSON response body is pretty-printed, off the UI thread.
        cx.run_until_parked();
        assert_eq!(text_of(cx, "net-body-line-0").as_deref(), Some("{"));
        assert_eq!(
            text_of(cx, "net-body-line-1").as_deref(),
            Some("  \"a\": 1,")
        );
        assert_eq!(text_of(cx, "net-body-line-4").as_deref(), Some("  ]"));
        // Sections collapse.
        click(cx, "net-sec-response-headers");
        assert!(!present(cx, "net-response-headers-0"));
        click(cx, "net-sec-response-headers");
        assert!(present(cx, "net-response-headers-0"));
        // A failed request shows its error.
        click_row(cx, 1);
        assert!(present(cx, "net-sec-error"));
        assert_eq!(
            text_of(cx, "net-error").as_deref(),
            Some("SocketException: refused")
        );
        assert_eq!(text_of(cx, "net-details-status").as_deref(), Some("Failed"));
        assert_eq!(text_of(cx, "net-body-empty").as_deref(), Some("No body."));
        assert_eq!(
            text_of(cx, "net-timing-total").as_deref(),
            Some("Total: Pending")
        );
    }

    #[gpui_kit::test]
    fn before_capture_is_noted(cx: &mut TestAppContext) {
        let snap = one_request(|u| u.start_clamped = true);
        let (_s, _v, cx) = open_details_over(cx, snap, 0);
        assert_eq!(
            text_of(cx, "net-before-capture").as_deref(),
            Some("Started before TraceFlare connected")
        );
    }

    #[gpui_kit::test]
    fn rendered_lines_are_cached_per_body(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            for i in 0..2 {
                let id = put(w, run, i, |_| {});
                w.set_body_state(id, BodyKind::Response, body(br#"{"i":0}"#, 7));
            }
        });
        RENDER_JOBS.with(|c| c.set(0));
        let (_s, view, cx) = open_details_over(cx, snap, 0);
        for _ in 0..3 {
            frame(cx);
            view.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
        }
        assert_eq!(
            RENDER_JOBS.with(|c| c.get()),
            1,
            "one job, however often it redraws"
        );
        click_row(cx, 1);
        assert_eq!(RENDER_JOBS.with(|c| c.get()), 2);
    }

    #[gpui_kit::test]
    fn a_truncated_json_body_is_text_without_the_invalid_note(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, body(b"{\"a\": [1, 2", 4_000));
        });
        let (_s, _v, cx) = open_details_over(cx, snap, 0);
        cx.run_until_parked();
        assert_eq!(
            text_of(cx, "net-body-line-0").as_deref(),
            Some("{\"a\": [1, 2")
        );
        assert!(
            !present(cx, "net-body-note"),
            "the truncation notice explains it"
        );
        assert!(present(cx, "net-body-truncated"));
    }

    #[gpui_kit::test]
    fn invalid_json_and_binary_bodies_show_notes(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, body(b"{oops}", 6));
            let id = put(w, run, 1, |u| {
                u.response_headers = vec![(
                    "content-type".into(),
                    vec!["application/octet-stream".into()],
                )];
            });
            w.set_body_state(
                id,
                BodyKind::Response,
                body(&[0x89, 0x50, 0x4e, 0x47, 0, 1], 6),
            );
        });
        let (_s, _v, cx) = open_details_over(cx, snap, 0);
        cx.run_until_parked();
        assert_eq!(
            text_of(cx, "net-body-note").as_deref(),
            Some("Not valid JSON. Shown as text.")
        );
        assert_eq!(text_of(cx, "net-body-line-0").as_deref(), Some("{oops}"));
        click_row(cx, 1);
        cx.run_until_parked();
        assert_eq!(
            text_of(cx, "net-body-note").as_deref(),
            Some("Binary data, 6 B.")
        );
        assert!(
            text_of(cx, "net-body-line-0")
                .unwrap()
                .starts_with("00000000  89 50 4e 47")
        );
    }

    #[gpui_kit::test]
    fn pending_body_shows_skeleton_after_delay(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, BodyState::Pending);
        });
        let (_s, _v, cx) = open_details_over(cx, snap, 0);
        assert!(!present(cx, "net-body-skeleton"), "not before the delay");
        cx.executor()
            .advance_clock(traceflare_ui::tokens::motion::LOADING_DELAY);
        cx.run_until_parked();
        assert!(present(cx, "net-body-skeleton"));
    }

    fn connected_with(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut traceflare_store::SessionWriter, RunId),
    ) -> (
        gpui_kit::Entity<crate::shell::MainWindow>,
        gpui_kit::Entity<NetworkView>,
        &mut VisualTestContext,
        crate::test_support::FakeHandle,
        traceflare_store::SessionWriter,
        RunId,
    ) {
        let (shell, cx, h) = open_shell_fake(cx);
        let (mut w, run) = writer();
        build(&mut w, run);
        h.status.send(connected("demo", false)).unwrap();
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        frame(cx);
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        click_row(cx, 0);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        frame(cx);
        (shell, view, cx, h, w, run)
    }

    #[gpui_kit::test]
    fn truncated_body_offers_load_full_body_and_sends_the_command(cx: &mut TestAppContext) {
        let (_s, _v, cx, h, mut w, run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, body(&[b'a'; 1024], 4096));
        });
        assert_eq!(
            text_of(cx, "net-body-truncated").as_deref(),
            Some("Showing the first 1.0 KB of 4.0 KB.")
        );
        assert!(present(cx, "net-load-full"));
        click(cx, "net-load-full");
        let id = EntryId { run, seq: 0 };
        assert_eq!(
            h.commands().last().map(String::as_str),
            Some(format!("load_full_body({id:?}, Response)").as_str())
        );
        // A second click while waiting sends nothing more.
        click(cx, "net-load-full");
        assert_eq!(
            h.commands()
                .iter()
                .filter(|c| c.starts_with("load_full_body"))
                .count(),
            1
        );
        // The spinner shows after the loading delay.
        assert!(!present(cx, "net-load-full-spinner"));
        cx.executor()
            .advance_clock(traceflare_ui::tokens::motion::LOADING_DELAY);
        cx.run_until_parked();
        assert!(present(cx, "net-load-full-spinner"));
        // The full body arrives: notice, button and spinner go.
        w.store_full_body(id, BodyKind::Response, vec![b'a'; 4096]);
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        frame(cx);
        assert!(!present(cx, "net-body-truncated"));
        assert!(!present(cx, "net-load-full"));
    }

    #[gpui_kit::test]
    fn load_full_spinner_gives_up_after_the_timeout(cx: &mut TestAppContext) {
        let (_s, _v, cx, _h, _w, _run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, body(&[b'a'; 16], 4096));
        });
        click(cx, "net-load-full");
        cx.executor()
            .advance_clock(traceflare_ui::tokens::motion::LOADING_DELAY);
        cx.run_until_parked();
        assert!(present(cx, "net-load-full-spinner"));
        cx.executor()
            .advance_clock(traceflare_ui::tokens::motion::FULL_BODY_TIMEOUT);
        cx.run_until_parked();
        assert!(
            !present(cx, "net-load-full-spinner"),
            "the capture kept the stored body"
        );
        assert!(present(cx, "net-load-full"), "and the user may try again");
    }

    #[gpui_kit::test]
    fn too_large_and_evicted_messages(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, BodyState::TooLarge { len: 5 << 20 });
            let id = put(w, run, 1, |_| {});
            w.set_body_state(id, BodyKind::Response, BodyState::Evicted { len: 300 });
            let id = put(w, run, 2, |_| {});
            w.set_body_state(
                id,
                BodyKind::Response,
                BodyState::Unavailable {
                    reason: "The app closed.".into(),
                },
            );
        });
        let (_s, _v, cx) = open_details_over(cx, snap, 0);
        assert_eq!(
            text_of(cx, "net-body-too-large").as_deref(),
            Some("This body wasn't copied automatically (5.0 MB).")
        );
        assert!(present(cx, "net-load-full"));
        click_row(cx, 1);
        assert_eq!(
            text_of(cx, "net-body-evicted").as_deref(),
            Some("This body was removed to stay within the 200 MB body budget.")
        );
        assert!(!present(cx, "net-load-full"));
        click_row(cx, 2);
        assert_eq!(
            text_of(cx, "net-body-unavailable").as_deref(),
            Some("The app closed.")
        );
    }

    #[gpui_kit::test]
    fn load_full_body_disabled_when_disconnected(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, BodyState::TooLarge { len: 5 << 20 });
        });
        // A fixed session is not connected: the recorded run is over.
        let (_s, view, cx) = open_details_over(cx, snap, 0);
        assert!(present(cx, "net-load-full"));
        assert!(view.read_with(cx, |v, cx| v.load_full_disabled(cx)));
        assert_eq!(
            load_full_hint(false),
            Some("Reconnect to the app to load the rest.")
        );
        assert_eq!(load_full_hint(true), None);
        click(cx, "net-load-full");
        assert!(!present(cx, "net-load-full-spinner"));
        cx.executor()
            .advance_clock(traceflare_ui::tokens::motion::LOADING_DELAY);
        cx.run_until_parked();
        assert!(
            !present(cx, "net-load-full-spinner"),
            "a disabled button sends nothing"
        );
    }

    #[test]
    fn load_full_body_is_unavailable_past_what_one_frame_carries() {
        use super::super::details::{LOAD_FULL_MAX_BYTES, load_full_too_big_hint};
        assert_eq!(LOAD_FULL_MAX_BYTES, 64 << 20);
        assert_eq!(load_full_too_big_hint(None), None);
        assert_eq!(load_full_too_big_hint(Some(LOAD_FULL_MAX_BYTES)), None);
        assert!(load_full_too_big_hint(Some(LOAD_FULL_MAX_BYTES + 1)).is_some());
    }

    #[gpui_kit::test]
    fn copy_buttons_write_the_clipboard(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |u| {
                u.request_headers = vec![("Accept".into(), vec!["*/*".into()])];
            });
            w.set_body_state(id, BodyKind::Response, body(b"caf\xc3\xa9 \xff", 6));
            w.set_body_state(id, BodyKind::Request, body(b"{\"q\":1}", 7));
        });
        let (_s, _v, cx) = open_details_over(cx, snap, 0);
        click(cx, "net-copy-url");
        assert_eq!(clipboard(cx).as_deref(), Some("http://a.com/item/0?x=1"));
        click(cx, "net-copy-headers");
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("Accept: */*\n\na-first: z\nContent-Type: application/json\nx-b: 1, 2")
        );
        click(cx, "net-copy-body");
        assert_eq!(clipboard(cx).as_deref(), Some("caf\u{e9} \u{fffd}"));
        click(cx, "net-request-copy-body");
        assert_eq!(clipboard(cx).as_deref(), Some("{\"q\":1}"));
    }

    #[gpui_kit::test]
    fn image_body_renders_an_image_element(cx: &mut TestAppContext) {
        let png = crate::test_support::PNG;
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |u| {
                u.response_headers = vec![("content-type".into(), vec!["image/png".into()])];
            });
            w.set_body_state(id, BodyKind::Response, body(&png, png.len() as u64));
            // Not an image at all, served as one: the hex preview takes over.
            let id = put(w, run, 1, |u| {
                u.response_headers = vec![("content-type".into(), vec!["image/png".into()])];
            });
            w.set_body_state(id, BodyKind::Response, body(b"not a png at all", 16));
        });
        let (_s, _v, cx) = open_details_over(cx, snap, 0);
        cx.run_until_parked();
        assert!(present(cx, "net-body-image"));
        click_row(cx, 1);
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        frame(cx);
        assert!(
            present(cx, "net-body-image-fallback"),
            "an image that fails to decode shows its bytes"
        );
        assert!(
            text_of(cx, "net-body-line-0")
                .unwrap_or_default()
                .starts_with("00000000  6e 6f 74 20")
        );
    }

    #[gpui_kit::test]
    fn escape_closes_details_then_clears_selection_then_range(cx: &mut TestAppContext) {
        let snap = snapshot(|w, run| feed(w, run, 0, 20));
        let (shell, view, cx) = open_details_over(cx, snap, 3);
        let range = crate::nav::TimeRange::new(SessionTime(0), SessionTime(1_000 * MS));
        let mut to = shell.read_with(cx, |s, _| s.current().clone());
        to.range = Some(range);
        shell.update_in(cx, |s, w, cx| s.navigate(to, w, cx));
        cx.run_until_parked();
        frame(cx);
        let back = shell.read_with(cx, |s, _| s.history().back_len());
        // 1. Details close first; the selection and range stay.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!view.read_with(cx, |v, _| v.details_open()));
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(3));
        // 2. Then the selection goes, replacing the history entry rather than pushing.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.selected()), None);
        let (selection, range_now, now_back) = shell.read_with(cx, |s, _| {
            (
                s.current().selection,
                s.current().range,
                s.history().back_len(),
            )
        });
        assert_eq!(selection, None);
        assert_eq!(range_now, Some(range), "the range is still there");
        assert_eq!(now_back, back, "Esc replaced the entry");
        // 3. Then the range.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(shell.read_with(cx, |s, _| s.current().range), None);
        assert_eq!(shell.read_with(cx, |s, _| s.history().back_len()), back + 1);
    }

    #[gpui_kit::test]
    fn the_websocket_lookup_happens_once_per_visible_row(cx: &mut TestAppContext) {
        use traceflare_store::net::SocketUpdate;
        let snap = snapshot(|w, run| {
            for n in 0..6u16 {
                let start = 100 * (u64::from(n) + 1);
                put(w, run, u64::from(n), |u| {
                    u.url = format!("ws://a.com:{}/socket", 8000 + n);
                    u.websocket = true;
                    u.status = Some(101);
                    u.remote = Some(("127.0.0.1".into(), 8000 + n));
                    u.start = SessionTime(start * MS);
                });
                w.upsert_socket(SocketUpdate {
                    run,
                    isolate: "i".into(),
                    vm_id: format!("s{n}"),
                    address: "127.0.0.1".into(),
                    port: 8000 + n,
                    kind: "tcp".into(),
                    start: SessionTime(start * MS),
                    end: None,
                    read_bytes: 1,
                    write_bytes: 2,
                    last_read: None,
                    last_write: None,
                });
            }
        });
        let (shell, cx) = open_shell_snapshot(cx, snap);
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        super::super::table::SOCKET_LOOKUPS.with(|c| c.set(0));
        super::super::table::CELLS.with(|c| c.set(0));
        click_tab(cx, 1);
        assert_eq!(filtered(&view, cx), 6);
        cx.update(|window, cx| window.render_frame(cx));
        let cells = super::super::table::CELLS.with(|c| c.get());
        let lookups = super::super::table::SOCKET_LOOKUPS.with(|c| c.get());
        assert!(cells >= 5 * 6, "{cells} cells");
        assert!(
            lookups > 0 && lookups <= 6,
            "{lookups} lookups for {cells} cells"
        );
    }

    #[gpui_kit::test]
    fn the_clock_only_redraws_while_a_pending_request_is_listed(cx: &mut TestAppContext) {
        let redraws = |cx: &mut TestAppContext, pending: bool| {
            let (shell, cx, h) = open_shell_fake(cx);
            let (mut w, run) = writer();
            request(&mut w, run, "GET", "http://a.com/ok", Some(200), 0, Some(5));
            if pending {
                request(&mut w, run, "GET", "http://a.com/slow", None, 10, None);
            }
            h.status.send(connected("demo", true)).unwrap();
            h.snaps.send(w.publish()).unwrap();
            cx.run_until_parked();
            press(cx, "cmd-4", "ctrl-4");
            cx.run_until_parked();
            frame(cx);
            let view = shell.read_with(cx, |s, _| s.network_view().clone());
            let count = StdArc::new(std::sync::atomic::AtomicUsize::new(0));
            let seen = count.clone();
            let _sub = cx.update(|_, cx| {
                cx.observe(&view, move |_, _| {
                    seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                })
            });
            for _ in 0..3 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_secs(1));
                cx.run_until_parked();
            }
            count.load(std::sync::atomic::Ordering::SeqCst)
        };
        assert_eq!(
            redraws(cx, false),
            0,
            "nothing is growing, so nothing redraws"
        );
        assert!(redraws(cx, true) >= 3, "a pending bar grows each second");
    }

    #[gpui_kit::test]
    fn scrolling_the_table_rebuilds_neither_the_toolbar_nor_the_chrome(cx: &mut TestAppContext) {
        use crate::perf::{Counter, snapshot as renders};
        let snap = snapshot(|w, run| traceflare_store::synth::requests(w, run, 5_000, 7));
        let (shell, cx) = open_shell_snapshot(cx, snap);
        cx.simulate_resize(traceflare_ui::tokens::layout::WINDOW_MIN);
        press(cx, "cmd-4", "ctrl-4");
        cx.run_until_parked();
        let draw = |cx: &mut VisualTestContext| cx.update(|w, cx| w.draw(cx).clear(cx));
        for _ in 0..3 {
            draw(cx);
        }
        let view = shell.read_with(cx, |s, _| s.network_view().clone());
        let before = renders();
        for i in 1..=6 {
            view.update(cx, |v, cx| v.scroll_to_row(i * 5, cx));
            draw(cx);
        }
        let after = renders();
        let delta = |c: Counter| after[c as usize] - before[c as usize];
        for part in [
            Counter::NetworkToolbar,
            Counter::TitleBar,
            Counter::Sidebar,
            Counter::Strip,
        ] {
            assert_eq!(delta(part), 0, "{} rebuilt while scrolling", part.name());
        }
    }

    #[gpui_kit::test]
    fn the_table_scrolls_sideways_to_the_waterfall_column(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, point, px, size};
        let snap = snapshot(|w, run| feed(w, run, 0, 20));
        let (shell, cx) = open_shell_snapshot(cx, snap);
        for (window, pane) in [
            (traceflare_ui::tokens::layout::WINDOW_MIN, false),
            (size(px(1280.), px(800.)), true),
        ] {
            cx.simulate_resize(window);
            press(cx, "cmd-4", "ctrl-4");
            frame(cx);
            let view = shell.read_with(cx, |s, _| s.network_view().clone());
            if pane {
                click_row(cx, 0);
                cx.simulate_keystrokes("enter");
                cx.run_until_parked();
                frame(cx);
            }
            assert_eq!(view.read_with(cx, |v, _| v.details_open()), pane);
            let handle = view.read_with(cx, |v, cx| {
                v.table.read(cx).horizontal_scroll_handle.clone()
            });
            let max = handle.max_offset().x;
            assert!(max > px(0.), "nothing to scroll at {window:?}");
            let list = cx.update(|window, _| window.find("net-list").bounds());
            cx.simulate_event(ScrollEvent {
                position: list.center(),
                delta: ScrollDelta::Pixels(point(px(-5_000.), px(0.))),
                modifiers: Modifiers::none(),
                ..Default::default()
            });
            frame(cx);
            assert_eq!(handle.offset().x, -max, "the wheel stops at the end");
            let (head, cell) = cx.update(|window, _| {
                let row = (0..20usize)
                    .find(|&i| window.try_find(("net-waterfall", i)).is_some())
                    .expect("a row on screen");
                (
                    window.find("net-waterfall-head").bounds(),
                    window.find(("net-waterfall", row)).bounds(),
                )
            });
            assert_eq!(head.left(), cell.left(), "header and rows move together");
            for b in [head, cell] {
                assert!(b.left() >= list.left() && b.right() <= list.right());
            }
        }
    }

    // ---- one scroll area in the details ----

    fn top(cx: &mut VisualTestContext, id: &'static str) -> gpui_kit::Pixels {
        crate::test_support::bounds_of(cx, id).top()
    }

    /// One wheel step over a response body, with the window `width` wide.
    fn wheel_over_a_body(cx: &mut TestAppContext, width: f32) {
        use gpui_kit::{px, size};
        let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |u| u.error = None);
            w.set_body_state(
                id,
                BodyKind::Response,
                body(text.as_bytes(), text.len() as u64),
            );
        });
        let (_shell, _view, cx) = open_details_over(cx, snap, 0);
        cx.simulate_resize(size(px(width), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        let heading = top(cx, "net-sec-response-body");
        let line = top(cx, "net-body-line-10");
        crate::test_support::wheel(cx, "net-body-line-2", px(-100.));
        frame(cx);
        let heading_moved = heading - top(cx, "net-sec-response-body");
        let line_moved = line - top(cx, "net-body-line-10");
        assert_eq!(
            heading_moved,
            px(100.),
            "the details scroll by the wheel's distance"
        );
        assert_eq!(
            line_moved, heading_moved,
            "the body's lines move with their heading"
        );
    }

    #[gpui_kit::test]
    fn a_wheel_over_a_body_moves_it_with_its_heading_beside_the_list(cx: &mut TestAppContext) {
        wheel_over_a_body(cx, 1280.);
    }

    #[gpui_kit::test]
    fn a_wheel_over_a_body_moves_it_with_its_heading_over_the_list(cx: &mut TestAppContext) {
        wheel_over_a_body(cx, 960.);
    }

    /// Network with the details open on one request whose response body is `text`, in a window
    /// `width` by `height`.
    fn open_body<'a>(
        cx: &'a mut TestAppContext,
        text: &[u8],
        width: f32,
        height: f32,
    ) -> &'a mut VisualTestContext {
        use gpui_kit::{px, size};
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |u| {
                u.response_headers = vec![("content-type".into(), vec!["text/plain".into()])];
            });
            w.set_body_state(id, BodyKind::Response, body(text, text.len() as u64));
        });
        let (_shell, _view, cx) = open_details_over(cx, snap, 0);
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        frame(cx);
        cx
    }

    fn numbered(lines: usize) -> Vec<u8> {
        (0..lines)
            .map(|i| format!("line {i}\n"))
            .collect::<String>()
            .into_bytes()
    }

    fn line_id(i: usize) -> String {
        format!("net-body-line-{i}")
    }

    /// The first body line on screen in the last frame, looking at `range`.
    fn first_line(cx: &mut VisualTestContext, range: std::ops::Range<usize>) -> Option<usize> {
        cx.update(|window, _| {
            range
                .into_iter()
                .find(|&i| window.try_find(line_id(i)).is_some())
        })
    }

    #[gpui_kit::test]
    fn body_lines_stay_one_row_apart_at_every_offset(cx: &mut TestAppContext) {
        use gpui_kit::px;
        use traceflare_ui::tokens::row;
        let cx = open_body(cx, &numbered(10_000), 1280., 1000.);
        let line_top = |cx: &mut VisualTestContext, i: usize| {
            cx.update(|window, _| window.find(line_id(i)).bounds().top())
        };
        let first = first_line(cx, 0..10_000).expect("a line on screen");
        let gap = line_top(cx, first) - top(cx, "net-sec-response-body") - row::LOG * first as f32;
        for _ in 0..5 {
            crate::test_support::wheel(cx, "net-details-scroll", px(-1_234.));
            let i = first_line(cx, 0..10_000).expect("a line on screen");
            assert!(i > first, "the wheel moved the body");
            assert_eq!(
                line_top(cx, i + 1) - line_top(cx, i),
                row::LOG,
                "at line {i}"
            );
            assert_eq!(
                line_top(cx, i) - top(cx, "net-sec-response-body") - row::LOG * i as f32,
                gap,
                "line {i} keeps its place under the heading"
            );
        }
    }

    #[gpui_kit::test]
    fn collapsing_a_body_changes_the_height_by_its_content_only(cx: &mut TestAppContext) {
        let cx = open_body(cx, &numbered(50), 1280., 1000.);
        const SECTIONS: [&str; 7] = [
            "net-section-overview",
            "net-section-request-headers",
            "net-section-response-headers",
            "net-section-request-body",
            "net-section-response-body",
            "net-section-timing",
            "net-section-related",
        ];
        let measure = |cx: &mut VisualTestContext| {
            let heights = SECTIONS.map(|id| crate::test_support::bounds_of(cx, id).size.height);
            let content = crate::test_support::bounds_of(cx, "net-section-related").bottom()
                - top(cx, "net-section-overview");
            (heights, content)
        };
        let (before, content_before) = measure(cx);
        click(cx, "net-sec-response-body");
        assert!(!present(cx, "net-body-line-0"), "the body collapsed");
        let (after, content_after) = measure(cx);
        let body = SECTIONS
            .iter()
            .position(|&id| id == "net-section-response-body")
            .unwrap();
        let lost = before[body] - after[body];
        assert!(lost >= traceflare_ui::tokens::row::LOG * 50., "{lost:?}");
        assert_eq!(content_before - content_after, lost);
        for (i, id) in SECTIONS.iter().enumerate().filter(|&(i, _)| i != body) {
            assert_eq!(before[i], after[i], "{id} keeps its height");
        }
    }

    /// A request with a long body and enough headers that the details scroll even while the
    /// body's preview is still rendering.
    fn tall_request(w: &mut traceflare_store::SessionWriter, run: RunId, seq: u64) {
        let text = numbered(200);
        let id = put(w, run, seq, |u| {
            u.response_headers = (0..60)
                .map(|i| (format!("x-{i}"), vec!["v".into()]))
                .collect();
        });
        w.set_body_state(id, BodyKind::Response, body(&text, text.len() as u64));
    }

    /// Scrolls the details down, collapses Request headers, then calls `change`; afterwards the
    /// details are at the top and Request headers is still collapsed.
    fn details_return_to_the_top(
        cx: &mut VisualTestContext,
        change: impl FnOnce(&mut VisualTestContext),
    ) {
        use gpui_kit::px;
        click(cx, "net-sec-request-headers");
        assert!(!present(cx, "net-request-headers-0"));
        crate::test_support::wheel(cx, "net-details-scroll", px(-600.));
        assert!(top(cx, "net-section-overview") < top(cx, "net-details-scroll"));
        change(cx);
        assert_eq!(
            top(cx, "net-section-overview"),
            top(cx, "net-details-scroll"),
            "the details start at the top"
        );
        assert!(present(cx, "net-sec-request-headers"));
        assert!(
            !present(cx, "net-request-headers-0"),
            "a collapsed section stays collapsed"
        );
    }

    #[gpui_kit::test]
    fn selecting_another_request_scrolls_the_details_to_the_top(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        let snap = snapshot(|w, run| {
            for seq in 0..2 {
                tall_request(w, run, seq);
            }
        });
        let (_shell, view, cx) = open_details_over(cx, snap, 0);
        cx.simulate_resize(size(px(1280.), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        details_return_to_the_top(cx, |cx| click_row(cx, 1));
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(1));
    }

    #[gpui_kit::test]
    fn a_new_session_scrolls_the_details_to_the_top(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        let (_shell, _view, cx, h, _w, _run) = connected_with(cx, |w, run| tall_request(w, run, 0));
        cx.simulate_resize(size(px(1280.), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        details_return_to_the_top(cx, |cx| {
            // The new session's request has the same id as the old one's.
            let (mut w2, run2) = writer();
            tall_request(&mut w2, run2, 0);
            let _ = w2.publish();
            put(&mut w2, run2, 1, |_| {});
            h.snaps.send(w2.publish()).unwrap();
            cx.run_until_parked();
            frame(cx);
            click_row(cx, 0);
        });
    }

    #[gpui_kit::test]
    fn long_body_lines_are_cut_with_an_ellipsis(cx: &mut TestAppContext) {
        use traceflare_ui::tokens::row;
        let text = "x".repeat(3_000);
        let cx = open_body(cx, text.as_bytes(), 1280., 1000.);
        let line = crate::test_support::bounds_of(cx, "net-body-line-0");
        assert_eq!(line.size.height, row::LOG, "one row");
        assert!(line.right() <= crate::test_support::bounds_of(cx, "net-details-scroll").right());
        assert!(!present(cx, "net-body-line-1"));
        let shown = text_of(cx, "net-body-line-0").unwrap();
        assert_eq!(shown, format!("{}\u{2026}", &text[..2_000]));
        click(cx, "net-copy-body");
        assert_eq!(clipboard(cx), Some(text), "Copy body copies the whole line");
    }

    /// A response body of 1,048,575 empty lines: the most lines a preview has.
    fn huge_body() -> Vec<u8> {
        vec![b'\n'; super::super::body::RENDER_MAX - 1]
    }
    const HUGE_LINES: usize = super::super::body::RENDER_MAX - 1;

    /// Rows built by one frame, and the most the scroll area's height allows.
    fn lines_in_a_frame(cx: &mut VisualTestContext) -> (usize, usize) {
        use crate::tools::details_scroll::LINES;
        let viewport = crate::test_support::bounds_of(cx, "net-details-scroll")
            .size
            .height;
        LINES.with(|c| c.set(0));
        cx.update(|window, cx| window.render_frame(cx));
        let bound = 2 * (viewport / traceflare_ui::tokens::row::LOG).ceil() as usize;
        (LINES.with(|c| c.get()), bound)
    }

    /// Scrolls so that the Response body's heading is at the top of the details.
    fn to_the_body(cx: &mut VisualTestContext) {
        let by = top(cx, "net-details-scroll") - top(cx, "net-section-response-body");
        crate::test_support::wheel(cx, "net-details-scroll", by);
    }

    #[gpui_kit::test]
    fn a_one_mebibyte_body_builds_only_visible_lines(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let text = huge_body();
        for (width, height) in [(960., 600.), (1800., 1000.)] {
            let cx = open_body(cx, &text, width, height);
            to_the_body(cx);
            for at in ["top", "middle", "end"] {
                match at {
                    "middle" => crate::test_support::wheel(
                        cx,
                        "net-details-scroll",
                        -traceflare_ui::tokens::row::LOG * (HUGE_LINES / 2) as f32,
                    ),
                    "end" => crate::test_support::wheel(cx, "net-details-scroll", px(-1e9)),
                    _ => {}
                }
                let (built, bound) = lines_in_a_frame(cx);
                assert!(
                    built > 0 && built <= bound,
                    "{built} lines at the {at}, {width}"
                );
                let found = cx.update(|window, _| {
                    (0..400)
                        .filter(|&i| window.try_find(line_id(i)).is_some())
                        .count()
                });
                match at {
                    "top" => assert_eq!(found, built, "the lines built are the ones found"),
                    _ => assert_eq!(found, 0, "nothing near the start is built at the {at}"),
                }
                if at == "end" {
                    assert!(present(cx, &line_id(HUGE_LINES - 1)), "the last line shows");
                }
            }
        }
    }

    #[gpui_kit::test]
    fn toggling_and_wheeling_a_huge_body_build_only_visible_lines(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let cx = open_body(cx, &huge_body(), 1280., 1000.);
        to_the_body(cx);
        let toggle = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.click("net-sec-response-body", cx));
            lines_in_a_frame(cx)
        };
        let (built, bound) = toggle(cx);
        assert!(built <= bound, "{built} lines on the collapse frame");
        assert!(!present(cx, "net-body-line-0"), "the body collapsed");
        let (built, bound) = toggle(cx);
        assert!(built <= bound, "{built} lines on the expand frame");
        // The preview of a collapsed body is dropped; it renders again off the UI thread.
        cx.run_until_parked();
        let (built, bound) = lines_in_a_frame(cx);
        assert!(built > 0 && built <= bound, "{built} lines once it is back");
        let over = crate::test_support::bounds_of(cx, "net-details-scroll").center();
        for dy in [px(-30.), px(-500_000.), px(-1e9)] {
            cx.simulate_event(gpui_kit::ScrollEvent {
                position: over,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), dy)),
                modifiers: gpui_kit::Modifiers::none(),
                ..Default::default()
            });
            let (built, bound) = lines_in_a_frame(cx);
            assert!(
                built > 0 && built <= bound,
                "{built} lines on a wheel of {dy:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn scrolling_the_details_rebuilds_no_chrome(cx: &mut TestAppContext) {
        use crate::perf::{Counter, snapshot as renders};
        use gpui_kit::px;
        let cx = open_body(cx, &numbered(500), 1280., 1000.);
        let start = top(cx, "net-section-overview");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let before = renders();
        for _ in 0..6 {
            crate::test_support::wheel(cx, "net-details-scroll", px(-30.));
        }
        let after = renders();
        assert_eq!(start - top(cx, "net-section-overview"), px(180.));
        let delta = |c: Counter| after[c as usize] - before[c as usize];
        for part in [
            Counter::NetworkToolbar,
            Counter::TitleBar,
            Counter::Sidebar,
            Counter::Strip,
        ] {
            assert_eq!(delta(part), 0, "{} rebuilt while scrolling", part.name());
        }
    }

    // ---- the pinned heading and scroll anchoring ----

    /// Every section of a request without an error, in order: key and title.
    const SECTIONS: [(&str, &str); 7] = [
        ("overview", "Overview"),
        ("request-headers", "Request headers"),
        ("response-headers", "Response headers"),
        ("request-body", "Request body"),
        ("response-body", "Response body"),
        ("timing", "Timing"),
        ("related", "Related"),
    ];

    /// Like `open_body`, with enough headers and timing events around the body that every
    /// section can reach the top edge.
    fn open_tall<'a>(
        cx: &'a mut TestAppContext,
        text: &[u8],
        width: f32,
        height: f32,
    ) -> &'a mut VisualTestContext {
        use gpui_kit::{px, size};
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |u| {
                u.response_headers =
                    std::iter::once(("content-type".into(), vec!["text/plain".into()]))
                        .chain((0..60).map(|i| (format!("x-{i}"), vec!["v".into()])))
                        .collect();
                u.events = (0..60)
                    .map(|i| (format!("Event {i}"), SessionTime(i * MS)))
                    .collect();
            });
            w.set_body_state(id, BodyKind::Response, body(text, text.len() as u64));
        });
        let (_shell, _view, cx) = open_details_over(cx, snap, 0);
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        frame(cx);
        cx
    }

    /// Bounds of `id` in the frame last drawn, without drawing another.
    fn drawn(cx: &mut VisualTestContext, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        cx.update(|window, _| window.try_find(id.to_string()).map(|e| e.bounds()))
    }

    fn drawn_top(cx: &mut VisualTestContext, id: &str) -> gpui_kit::Pixels {
        drawn(cx, id)
            .unwrap_or_else(|| panic!("no element {id:?} drawn"))
            .top()
    }

    fn section_id(key: &str) -> String {
        format!("net-section-{key}")
    }

    /// The index in `SECTIONS` of the section whose box covers the top edge, in the last frame.
    fn in_view(cx: &mut VisualTestContext) -> usize {
        let edge = drawn_top(cx, "net-details-scroll");
        SECTIONS
            .iter()
            .position(|(key, _)| {
                let b = drawn(cx, &section_id(key)).expect("every section is drawn");
                b.top() <= edge && edge < b.bottom()
            })
            .expect("a section covers the top edge")
    }

    /// Scrolls by `dy` with the pointer over the scroll area.
    fn scroll_by(cx: &mut VisualTestContext, dy: gpui_kit::Pixels) {
        crate::test_support::wheel(cx, "net-details-scroll", dy);
    }

    /// Scrolls so that section `key`'s top is `below` under the top edge.
    fn scroll_to(cx: &mut VisualTestContext, key: &str, below: gpui_kit::Pixels) {
        let by = drawn_top(cx, "net-details-scroll") + below - drawn_top(cx, &section_id(key));
        scroll_by(cx, by);
    }

    /// Exactly one heading is at the top edge, the pinned copy or the section's own, and it
    /// names the section in view; at the very top there is no copy.
    fn one_heading_at_the_edge(cx: &mut VisualTestContext, at: &str) {
        let edge = drawn_top(cx, "net-details-scroll");
        let k = in_view(cx);
        let (key, title) = SECTIONS[k];
        let own = drawn_top(cx, &section_id(key)) == edge;
        let pinned = drawn(cx, "net-pinned");
        let copy = pinned.is_some_and(|b| b.top() == edge);
        assert!(own != copy, "{at}: own heading {own}, pinned copy {copy}");
        if let Some(b) = pinned {
            assert!(b.top() <= edge, "{at}: the copy never sits below the edge");
            let label =
                cx.update(|window, _| window.find("net-pinned-toggle").label().map(str::to_string));
            assert_eq!(label.as_deref(), Some(title), "{at}");
        }
    }

    fn exactly_one_heading_at(cx: &mut TestAppContext, width: f32) {
        use gpui_kit::px;
        let cx = open_tall(cx, &numbered(200), width, 1000.);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(drawn(cx, "net-pinned").is_none(), "no copy at offset 0");
        one_heading_at_the_edge(cx, "offset 0");
        scroll_by(cx, px(-1.));
        one_heading_at_the_edge(cx, "offset 1");
        scroll_to(cx, "request-headers", px(-20.));
        one_heading_at_the_edge(cx, "mid-section");
        for (key, _) in SECTIONS {
            scroll_to(cx, key, px(0.));
            one_heading_at_the_edge(cx, key);
        }
        scroll_by(cx, px(-1e6));
        one_heading_at_the_edge(cx, "the end");
    }

    #[gpui_kit::test]
    fn exactly_one_heading_is_at_the_top_edge_beside_the_list(cx: &mut TestAppContext) {
        exactly_one_heading_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn exactly_one_heading_is_at_the_top_edge_over_the_list(cx: &mut TestAppContext) {
        exactly_one_heading_at(cx, 960.);
    }

    #[gpui_kit::test]
    fn no_heading_is_pinned_when_everything_fits(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let cx = open_body(cx, b"one line", 1280., 1000.);
        let start = top(cx, "net-section-overview");
        scroll_by(cx, px(-100.));
        assert_eq!(drawn_top(cx, "net-section-overview"), start, "it fits");
        assert!(drawn(cx, "net-pinned").is_none());
        one_heading_at_the_edge(cx, "fitting");
    }

    #[gpui_kit::test]
    fn the_next_heading_pushes_the_pinned_one_up(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let cx = open_tall(cx, &numbered(200), 1280., 1000.);
        scroll_to(cx, "timing", px(60.));
        let mut pushed = false;
        for _ in 0..80 {
            scroll_by(cx, px(-1.));
            let next = drawn_top(cx, "net-section-timing");
            let edge = drawn_top(cx, "net-details-scroll");
            if next > edge {
                let pinned = drawn(cx, "net-pinned").expect("Response body is pinned");
                assert!(
                    pinned.bottom() <= next,
                    "{pinned:?} overlaps Timing at {next:?}"
                );
                pushed |= pinned.top() < edge;
            }
        }
        assert!(pushed, "the copy was pushed up");
        assert_eq!(SECTIONS[in_view(cx)].0, "timing", "Timing took over");
    }

    #[gpui_kit::test]
    fn the_pinned_heading_toggles_and_copies_its_section(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let text = numbered(500);
        let cx = open_body(cx, &text, 1280., 1000.);
        scroll_to(cx, "response-body", px(-2_000.));
        let pinned = drawn(cx, "net-pinned").expect("Response body is pinned");
        assert_eq!(pinned.top(), drawn_top(cx, "net-details-scroll"));
        assert!(
            pinned.top() >= top(cx, "net-details-close"),
            "the copy stays under the fixed header"
        );
        assert_eq!(
            label(cx, "net-pinned-toggle").as_deref(),
            label(cx, "net-sec-response-body").as_deref()
        );
        click(cx, "net-pinned-action");
        assert_eq!(clipboard(cx), String::from_utf8(text).ok());
        click(cx, "net-pinned-toggle");
        assert!(!present(cx, "net-body-line-0"), "the body collapsed");
        assert!(!present(cx, "net-body-line-100"));

        // Just past the heading, the copy covers it: the click reaches the copy only, and the
        // section collapses once.
        click(cx, "net-sec-response-body");
        scroll_to(cx, "response-body", px(-5.));
        click(cx, "net-pinned-toggle");
        assert!(!present(cx, "net-body-line-0"), "the body collapsed");
    }

    #[gpui_kit::test]
    fn collapsing_from_the_pinned_heading_keeps_it_at_the_top(cx: &mut TestAppContext) {
        use gpui_kit::px;
        use traceflare_ui::tokens::row;
        let cx = open_tall(cx, &numbered(2_000), 1280., 1000.);
        scroll_to(cx, "response-body", px(0.));
        let under = drawn_top(cx, "net-body-line-0") - drawn_top(cx, "net-section-response-body");
        scroll_to(cx, "response-body", -row::LOG * 1_000.);
        click(cx, "net-pinned-toggle");
        let edge = drawn_top(cx, "net-details-scroll");
        assert_eq!(drawn_top(cx, "net-section-response-body"), edge);
        assert_eq!(
            drawn_top(cx, "net-section-timing"),
            drawn(cx, "net-section-response-body").unwrap().bottom(),
            "Timing is right under it"
        );
        assert!(drawn(cx, "net-pinned").is_none());
        click(cx, "net-sec-response-body");
        assert_eq!(drawn_top(cx, "net-section-response-body"), edge);
        assert_eq!(
            drawn_top(cx, "net-body-line-0") - edge,
            under,
            "line 0 under it"
        );

        // A copy pushed part way up stays where it was when it collapses its section.
        scroll_to(cx, "timing", px(20.));
        let pinned = drawn(cx, "net-pinned").expect("Response body is pinned");
        assert!(pinned.top() < edge, "pushed up");
        click(cx, "net-pinned-toggle");
        assert_eq!(drawn_top(cx, "net-section-response-body"), pinned.top());

        // In the flow, a heading keeps its place on screen.
        scroll_to(cx, "request-body", px(300.));
        let at = drawn_top(cx, "net-section-response-body");
        click(cx, "net-sec-response-body");
        assert_eq!(drawn_top(cx, "net-section-response-body"), at);
        click(cx, "net-sec-response-body");
        assert_eq!(drawn_top(cx, "net-section-response-body"), at);
    }

    #[gpui_kit::test]
    fn expanding_a_large_body_shows_its_lines_in_place_at_once(cx: &mut TestAppContext) {
        use gpui_kit::px;
        use traceflare_ui::tokens::row;
        let cx = open_tall(cx, &numbered(5_000), 1280., 1000.);
        scroll_to(cx, "response-body", px(0.));
        let under = drawn_top(cx, "net-body-line-0") - drawn_top(cx, "net-section-response-body");
        scroll_to(cx, "response-body", -row::LOG * 3_000.);
        click(cx, "net-pinned-toggle");
        let edge = drawn_top(cx, "net-details-scroll");
        // The collapsed body's preview renders again; every frame until it lands shows line 0
        // right under the heading at the top edge.
        cx.update(|window, cx| window.click("net-sec-response-body", cx));
        loop {
            let more = cx.executor().tick();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(drawn_top(cx, "net-section-response-body"), edge);
            assert!(drawn(cx, "net-body-skeleton").is_none(), "no skeleton");
            assert_eq!(drawn_top(cx, "net-body-line-0") - edge, under);
            if !more {
                break;
            }
        }
    }

    #[gpui_kit::test]
    fn the_line_at_the_top_survives_the_switch_to_the_overlay(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        let long = "word ".repeat(30);
        let text = numbered(2_000);
        let snap = snapshot(|w, run| {
            let id = put(w, run, 0, |u| {
                u.response_headers = (0..30)
                    .map(|i| (format!("x-header-{i}"), vec![long.clone()]))
                    .collect();
            });
            w.set_body_state(id, BodyKind::Response, body(&text, text.len() as u64));
        });
        let (_shell, _view, cx) = open_details_over(cx, snap, 0);
        cx.simulate_resize(size(px(1280.), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        scroll_to(cx, "response-body", px(-12_345.));
        let before = line_at_the_edge(cx, 0..2_000);
        let headers = |cx: &mut VisualTestContext| {
            drawn(cx, "net-section-response-headers")
                .expect("drawn")
                .size
                .height
        };
        let tall = headers(cx);
        for width in [960., 1280.] {
            cx.simulate_resize(size(px(width), px(1000.)));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            if width == 960. {
                assert!(headers(cx) < tall, "the headers rewrapped in the overlay");
            }
            assert_eq!(line_at_the_edge(cx, 0..2_000), before, "at {width}");
        }
    }

    /// Network on one request, connected, whose Response body is `initial`, with the details
    /// scrolled to the end and the Response body heading on screen.
    fn at_the_end_with(
        cx: &mut TestAppContext,
        initial: BodyState,
    ) -> (
        gpui_kit::Entity<NetworkView>,
        &mut VisualTestContext,
        crate::test_support::FakeHandle,
        traceflare_store::SessionWriter,
        RunId,
    ) {
        use gpui_kit::{px, size};
        let (_shell, view, cx, h, w, run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |u| {
                u.events = (0..8)
                    .map(|i| (format!("Event {i}"), SessionTime(i * MS)))
                    .collect();
            });
            w.set_body_state(id, BodyKind::Response, initial);
        });
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.run_until_parked();
        frame(cx);
        scroll_by(cx, px(-1e6));
        (view, cx, h, w, run)
    }

    /// Loads the full body from where `at_the_end_with` left the details; on every frame until
    /// the new preview lands, the Response body heading stays where it was on screen. Returns
    /// how many frames still showed the earlier content.
    fn load_full_keeps_the_heading(
        view: &gpui_kit::Entity<NetworkView>,
        cx: &mut VisualTestContext,
        h: &crate::test_support::FakeHandle,
        w: &mut traceflare_store::SessionWriter,
        run: RunId,
        earlier: &str,
    ) -> usize {
        let below = |cx: &mut VisualTestContext| {
            drawn_top(cx, "net-section-response-body") - drawn_top(cx, "net-details-scroll")
        };
        let before = below(cx);
        assert!(before >= gpui_kit::px(0.), "the heading is on screen");
        view.update(cx, |v, cx| v.load_full_selected(cx));
        let id = EntryId { run, seq: 0 };
        w.store_full_body(id, BodyKind::Response, numbered(3_000));
        h.snaps.send(w.publish()).unwrap();
        let mut stale = 0;
        loop {
            let more = cx.executor().tick();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(below(cx), before, "the heading kept its place");
            if drawn(cx, earlier).is_some() && drawn(cx, "net-load-full").is_some() {
                stale += 1;
                // The waiting button starts no second load.
                cx.update(|window, cx| window.click("net-load-full", cx));
            }
            if !more {
                break;
            }
        }
        assert!(
            drawn(cx, earlier).is_none(),
            "the new body shows in the end"
        );
        let loads = h
            .commands()
            .iter()
            .filter(|c| c.starts_with("load_full_body"))
            .count();
        assert_eq!(loads, 1, "one load");
        stale
    }

    #[gpui_kit::test]
    fn loading_a_body_too_large_to_copy_keeps_its_heading_in_place(cx: &mut TestAppContext) {
        let (view, cx, h, mut w, run) = at_the_end_with(cx, BodyState::TooLarge { len: 5 << 20 });
        let stale = load_full_keeps_the_heading(&view, cx, &h, &mut w, run, "net-body-too-large");
        assert!(stale > 0, "the message stayed while the preview rendered");
    }

    #[gpui_kit::test]
    fn loading_a_short_cut_body_keeps_its_heading_in_place(cx: &mut TestAppContext) {
        let cut = body(b"{\"a\":[1,2,3,4,5,6,7,8,9", 30_000);
        let (view, cx, h, mut w, run) = at_the_end_with(cx, cut);
        let stale = load_full_keeps_the_heading(&view, cx, &h, &mut w, run, "net-body-truncated");
        assert!(stale > 0, "the notice stayed while the preview rendered");
    }

    #[gpui_kit::test]
    fn a_body_gone_after_a_load_shows_that_at_once(cx: &mut TestAppContext) {
        let (view, cx, h, mut w, run) = at_the_end_with(cx, BodyState::TooLarge { len: 5 << 20 });
        view.update(cx, |v, cx| v.load_full_selected(cx));
        let reason = "The app closed.".to_string();
        w.set_body_state(
            EntryId { run, seq: 0 },
            BodyKind::Response,
            BodyState::Unavailable {
                reason: reason.clone(),
            },
        );
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        assert!(!present(cx, "net-body-too-large"));
        assert_eq!(text_of(cx, "net-body-unavailable"), Some(reason));
    }

    #[gpui_kit::test]
    fn headers_arriving_above_the_next_heading_keep_it_in_place(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        let text = numbered(500);
        let (_shell, _view, cx, h, mut w, run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |u| {
                u.end = None;
                u.response_headers = Vec::new();
                u.events = (0..40)
                    .map(|i| (format!("Event {i}"), SessionTime(i * MS)))
                    .collect();
            });
            w.set_body_state(id, BodyKind::Response, body(&text, text.len() as u64));
        });
        cx.simulate_resize(size(px(1280.), px(700.)));
        cx.run_until_parked();
        frame(cx);
        scroll_to(cx, "request-body", px(5.));
        let edge = drawn_top(cx, "net-details-scroll");
        assert!(
            drawn(cx, "net-pinned").is_some(),
            "Response headers is pinned"
        );
        put(&mut w, run, 0, |u| {
            u.response_headers = (0..80)
                .map(|i| (format!("x-{i}"), vec!["v".into()]))
                .collect();
        });
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            present(cx, "net-response-headers-79"),
            "the headers arrived"
        );
        assert_eq!(drawn_top(cx, "net-section-request-body") - edge, px(5.));
    }

    #[gpui_kit::test]
    fn losing_the_section_under_the_pinned_heading_keeps_the_view(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        let events = |u: &mut HttpUpdate| {
            u.events = (0..40)
                .map(|i| (format!("Event {i}"), SessionTime(i * MS)))
                .collect();
        };
        let (_shell, _view, cx, h, mut w, run) = connected_with(cx, |w, run| {
            put(w, run, 0, |u| {
                events(u);
                u.error = Some("SocketException: refused".into());
            });
        });
        cx.simulate_resize(size(px(1280.), px(600.)));
        cx.run_until_parked();
        frame(cx);
        scroll_to(cx, "error", px(10.));
        let edge = drawn_top(cx, "net-details-scroll");
        assert!(
            drawn(cx, "net-pinned").is_some_and(|p| p.top() < edge),
            "the Error heading pushes the Overview copy"
        );
        let overview = drawn_top(cx, "net-section-overview");
        put(&mut w, run, 0, events);
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(drawn(cx, "net-section-error").is_none(), "the error went");
        assert_eq!(drawn_top(cx, "net-section-overview"), overview);
    }

    #[gpui_kit::test]
    fn a_heading_right_under_the_pinned_one_keeps_its_place(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        let text = numbered(500);
        let (_shell, _view, cx, h, mut w, run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |u| {
                u.response_headers = Vec::new();
                u.events = (0..40)
                    .map(|i| (format!("Event {i}"), SessionTime(i * MS)))
                    .collect();
            });
            w.set_body_state(id, BodyKind::Response, body(&text, text.len() as u64));
        });
        cx.simulate_resize(size(px(1280.), px(700.)));
        cx.run_until_parked();
        frame(cx);
        scroll_to(cx, "request-body", px(5.));
        let height = drawn(cx, "net-pinned").expect("pinned").size.height;
        scroll_to(cx, "request-body", height);
        let edge = drawn_top(cx, "net-details-scroll");
        assert_eq!(drawn_top(cx, "net-section-request-body") - edge, height);
        assert_eq!(drawn_top(cx, "net-pinned"), edge, "not pushed yet");
        put(&mut w, run, 0, |u| {
            u.response_headers = (0..80)
                .map(|i| (format!("x-{i}"), vec!["v".into()]))
                .collect();
        });
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            present(cx, "net-response-headers-79"),
            "the headers arrived"
        );
        assert_eq!(drawn_top(cx, "net-section-request-body") - edge, height);
    }

    #[gpui_kit::test]
    fn an_evicted_body_is_released_while_its_section_is_collapsed(cx: &mut TestAppContext) {
        let bytes: StdArc<[u8]> = StdArc::from(b"hello".to_vec());
        let held = StdArc::downgrade(&bytes);
        let (_shell, _view, cx, h, mut w, run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |_| {});
            let body = traceflare_store::net::Body { bytes, full_len: 5 };
            w.set_body_state(id, BodyKind::Response, BodyState::Captured(body));
        });
        assert!(present(cx, "net-body-line-0"));
        click(cx, "net-sec-response-body");
        assert!(held.upgrade().is_some(), "still captured");
        w.set_body_state(
            EntryId { run, seq: 0 },
            BodyKind::Response,
            BodyState::Evicted { len: 5 },
        );
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        frame(cx);
        assert!(held.upgrade().is_none(), "the evicted bytes are freed");
    }

    #[gpui_kit::test]
    fn content_above_a_toggled_heading_does_not_move(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let cx = open_tall(cx, &numbered(2_000), 1280., 1000.);
        scroll_to(cx, "response-body", px(300.));
        let above = ["net-section-response-headers", "net-section-request-body"]
            .map(|id| drawn_top(cx, id));
        for _ in 0..2 {
            click(cx, "net-sec-response-body");
            let now = ["net-section-response-headers", "net-section-request-body"]
                .map(|id| drawn_top(cx, id));
            assert_eq!(now, above);
        }
    }

    /// The body line at the top edge and how far its top is above the edge.
    fn line_at_the_edge(
        cx: &mut VisualTestContext,
        range: std::ops::Range<usize>,
    ) -> (usize, gpui_kit::Pixels) {
        let edge = drawn_top(cx, "net-details-scroll");
        cx.update(|window, _| {
            range
                .into_iter()
                .find_map(|i| {
                    let b = window.try_find(line_id(i))?.bounds();
                    (b.top() <= edge && edge < b.bottom()).then(|| (i, edge - b.top()))
                })
                .expect("a body line at the top edge")
        })
    }

    #[gpui_kit::test]
    fn content_arriving_above_the_view_keeps_it_still(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let text = numbered(500);
        let (_shell, _view, cx, h, mut w, run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |u| u.end = None);
            w.set_body_state(id, BodyKind::Response, body(&text, text.len() as u64));
        });
        cx.simulate_resize(gpui_kit::size(px(1280.), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        scroll_to(cx, "response-body", px(-3_000.));
        let before = line_at_the_edge(cx, 0..500);
        put(&mut w, run, 0, |u| {
            u.response_headers = (0..80)
                .map(|i| (format!("x-{i}"), vec!["v".into()]))
                .collect();
        });
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            present(cx, "net-response-headers-79"),
            "the headers arrived"
        );
        assert_eq!(SECTIONS[in_view(cx)].0, "response-body");
        assert_eq!(line_at_the_edge(cx, 0..500), before);

        // At the top, the view stays at the top.
        scroll_by(cx, px(1e6));
        put(&mut w, run, 0, |u| {
            u.request_headers = (0..40)
                .map(|i| (format!("y-{i}"), vec!["v".into()]))
                .collect();
        });
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        assert_eq!(
            top(cx, "net-section-overview"),
            top(cx, "net-details-scroll")
        );
    }

    #[gpui_kit::test]
    fn loading_the_full_body_keeps_the_line_at_the_top(cx: &mut TestAppContext) {
        use gpui_kit::px;
        use traceflare_ui::tokens::row;
        let full: Vec<u8> = (0..3_000)
            .map(|i| format!("full {i}\n"))
            .collect::<String>()
            .into_bytes();
        let cut = numbered(1_000);
        let (_shell, view, cx, h, mut w, run) = connected_with(cx, |w, run| {
            let id = put(w, run, 0, |_| {});
            w.set_body_state(id, BodyKind::Response, body(&cut, full.len() as u64));
        });
        cx.simulate_resize(gpui_kit::size(px(1280.), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        let lines = drawn_top(cx, "net-body-line-0");
        let by = drawn_top(cx, "net-details-scroll") - lines - row::LOG * 400. - px(7.);
        scroll_by(cx, by);
        let before = line_at_the_edge(cx, 0..1_000);
        assert_eq!(before, (400, px(7.)));
        view.update(cx, |v, cx| v.load_full_selected(cx));
        w.store_full_body(EntryId { run, seq: 0 }, BodyKind::Response, full);
        h.snaps.send(w.publish()).unwrap();
        // Every frame until the new preview lands, and the one after.
        let mut handover = 0;
        loop {
            let more = cx.executor().tick();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(SECTIONS[in_view(cx)].0, "response-body");
            assert_eq!(line_at_the_edge(cx, 0..3_000), before);
            let new = cx.update(|window, _| {
                window
                    .try_find(line_id(400))
                    .and_then(|e| e.label().map(str::to_string))
            });
            if drawn(cx, "net-load-full-spinner").is_some() && new.as_deref() == Some("line 400") {
                handover += 1;
            }
            if !more {
                break;
            }
        }
        assert!(
            handover > 0,
            "a frame drew the old lines under the new body"
        );
        assert_eq!(text_of(cx, &line_id(400)).as_deref(), Some("full 400"));
        assert_eq!(line_at_the_edge(cx, 0..3_000), before);
    }

    #[gpui_kit::test]
    fn a_handover_frame_builds_only_visible_lines(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let cx = open_tall(cx, &huge_body(), 1280., 1000.);
        scroll_to(cx, "timing", px(30.));
        let mut pushed = false;
        for _ in 0..60 {
            scroll_by(cx, px(-1.));
            pushed |= drawn(cx, "net-pinned")
                .is_some_and(|b| b.top() < drawn_top(cx, "net-details-scroll"));
            let (built, bound) = lines_in_a_frame(cx);
            assert!(built <= bound, "{built} lines on a handover frame");
        }
        assert!(pushed, "the steps crossed a handover");
    }

    /// `n` wheel steps of -120 px over `over`, timing each event and the frame that shows it.
    fn timed_wheels(
        cx: &mut VisualTestContext,
        over: gpui_kit::Point<gpui_kit::Pixels>,
        n: usize,
        frames: &mut Vec<std::time::Duration>,
        draws: &mut Vec<std::time::Duration>,
    ) {
        use gpui_kit::px;
        use std::time::Instant;
        for _ in 0..n {
            let start = Instant::now();
            cx.simulate_event(gpui_kit::ScrollEvent {
                position: over,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-120.))),
                modifiers: gpui_kit::Modifiers::none(),
                ..Default::default()
            });
            let draw = Instant::now();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            draws.push(draw.elapsed());
            frames.push(start.elapsed());
        }
    }

    /// Wheels through the largest body a preview has and times each frame.
    #[gpui_kit::test]
    #[cfg_attr(debug_assertions, ignore)]
    fn details_scroll_budget(cx: &mut TestAppContext) {
        use gpui_kit::px;
        use std::time::Duration;
        let cx = open_body(cx, &huge_body(), 1800., 1000.);
        to_the_body(cx);
        let over = crate::test_support::bounds_of(cx, "net-details-scroll").center();
        let (mut frames, mut draws) = (Vec::new(), Vec::new());
        let body = traceflare_ui::tokens::row::LOG * HUGE_LINES as f32;
        // Stretches at the start, the middle and the end of the body; the jumps are not timed.
        for jumps in [vec![], vec![-body / 2.], vec![px(-1e9), px(84_000.)]] {
            for dy in jumps {
                scroll_by(cx, dy);
            }
            timed_wheels(cx, over, 700, &mut frames, &mut draws);
        }
        assert!(
            present(cx, &line_id(HUGE_LINES - 1)),
            "the wheel reached the end"
        );
        let p99 = |v: &mut Vec<Duration>| {
            v.sort();
            (v[v.len() * 99 / 100], v[v.len() - 1])
        };
        let (frame_p99, frame_max) = p99(&mut frames);
        let (draw_p99, _) = p99(&mut draws);
        println!(
            "details_scroll_budget: frame p99 {frame_p99:?}, max {frame_max:?}; \
             UI-thread draw p99 {draw_p99:?}"
        );
        traceflare_store::budget::check(frame_p99 <= Duration::from_micros(8_300), || {
            format!("details scroll frame p99 {frame_p99:?}")
        });
        traceflare_store::budget::check(frame_max <= Duration::from_micros(16_700), || {
            format!("details scroll frame max {frame_max:?}")
        });
        traceflare_store::budget::check(draw_p99 <= Duration::from_micros(4_000), || {
            format!("details scroll UI-thread p99 {draw_p99:?}")
        });
    }

    // ---- the details and the keyboard ----

    /// Network with the details open on the first of `rows` requests, each with a short response
    /// body, in a window `width` wide, and the keyboard focus in the list.
    fn open_from_the_list(
        cx: &mut TestAppContext,
        rows: u64,
        width: f32,
    ) -> (gpui_kit::Entity<NetworkView>, &mut VisualTestContext) {
        use gpui_kit::{px, size};
        let snap = snapshot(|w, run| {
            for seq in 0..rows {
                let id = put(w, run, seq, |_| {});
                w.set_body_state(id, BodyKind::Response, body(b"one\ntwo", 7));
            }
        });
        let (_shell, view, cx) = open_details_over(cx, snap, 0);
        cx.simulate_resize(size(px(width), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        let list = view.read_with(cx, |v, cx| v.focus_handle(cx));
        cx.update(|window, cx| window.focus(&list, cx));
        frame(cx);
        (view, cx)
    }

    fn list_is_focused(view: &gpui_kit::Entity<NetworkView>, cx: &mut VisualTestContext) -> bool {
        let list = view.read_with(cx, |v, cx| v.focus_handle(cx));
        cx.update(|window, _| list.is_focused(window))
    }

    /// `key` moves the selection one row down and the details show that request.
    fn moves_the_selection(
        view: &gpui_kit::Entity<NetworkView>,
        cx: &mut VisualTestContext,
        key: &str,
        after: &str,
    ) {
        let before = view.read_with(cx, |v, _| v.selected()).expect("selected");
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        frame(cx);
        let now = view.read_with(cx, |v, _| v.selected());
        assert_eq!(now, Some(before + 1), "{key} after {after}");
        let shown = text_of(cx, "net-details-url").expect("the details are open");
        assert!(shown.contains(&format!("/item/{}?", before + 1)), "{shown}");
    }

    fn clicks_keep_the_list_focused(cx: &mut TestAppContext, width: f32) {
        use gpui_kit::{Modifiers, MouseButton};
        let (view, cx) = open_from_the_list(cx, 20, width);
        for target in ["net-details-url", "net-sec-overview", "net-body-line-0"] {
            for key in ["down", "j"] {
                let expanded = present(cx, "net-overview-start");
                click(cx, target);
                assert!(list_is_focused(&view, cx), "after a click on {target}");
                assert_eq!(
                    present(cx, "net-overview-start") != expanded,
                    target == "net-sec-overview",
                    "only the heading's click toggles its section"
                );
                moves_the_selection(&view, cx, key, &format!("a click on {target}"));
            }
        }
        // Any button, not only the left one.
        let at = crate::test_support::bounds_of(cx, "net-details-url").center();
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        frame(cx);
        assert!(list_is_focused(&view, cx), "after a right click");
    }

    #[gpui_kit::test]
    fn a_click_in_the_details_keeps_the_list_focused_beside_it(cx: &mut TestAppContext) {
        clicks_keep_the_list_focused(cx, 1280.);
    }

    #[gpui_kit::test]
    fn a_click_in_the_details_keeps_the_list_focused_over_it(cx: &mut TestAppContext) {
        clicks_keep_the_list_focused(cx, 960.);
    }

    /// Every Tab stop of the details pane of a request without an error, in order.
    const STOPS: [&str; 10] = [
        "net-copy-url",
        "net-copy-headers",
        "net-details-close",
        "net-sec-overview",
        "net-sec-request-headers",
        "net-sec-response-headers",
        "net-sec-request-body",
        "net-sec-response-body",
        "net-sec-timing",
        "net-sec-related",
    ];

    fn focused(cx: &mut VisualTestContext, id: &str) -> bool {
        cx.update(|window, _| {
            window
                .try_find(id.to_string())
                .is_some_and(|e| e.focused() == Some(true))
        })
    }

    fn tab(cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("tab");
    }

    fn shift_tab(cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("shift-tab");
    }

    fn tab_to(cx: &mut VisualTestContext, id: &str) {
        for _ in 0..20 {
            if focused(cx, id) {
                return;
            }
            tab(cx);
        }
        panic!("Tab never reached {id}");
    }

    /// A key down and up, which is what clicks a focused element.
    fn activate(cx: &mut VisualTestContext, key: &str) {
        cx.update(|window, cx| window.press(key, cx));
        cx.run_until_parked();
        frame(cx);
    }

    fn expanded(cx: &mut VisualTestContext, id: &str) -> Option<bool> {
        cx.update(|window, _| window.find(id.to_string()).expanded())
    }

    fn tab_order_at(cx: &mut TestAppContext, width: f32) {
        let (_view, cx) = open_from_the_list(cx, 1, width);
        for id in &STOPS {
            tab(cx);
            assert!(focused(cx, id), "the next Tab stop is {id}");
        }
        tab(cx);
        let next = STOPS.iter().find(|id| focused(cx, id));
        // The overlay keeps the focus in itself; beside the list it moves on.
        let expected = (width < 1280.).then_some(&STOPS[0]);
        assert_eq!(next, expected, "after the last heading");
    }

    #[gpui_kit::test]
    fn tab_from_the_list_reaches_every_heading_in_order_beside_it(cx: &mut TestAppContext) {
        tab_order_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn tab_from_the_list_reaches_every_heading_in_order_over_it(cx: &mut TestAppContext) {
        tab_order_at(cx, 960.);
    }

    #[gpui_kit::test]
    fn the_error_heading_is_a_tab_stop_in_its_place(cx: &mut TestAppContext) {
        let snap = one_request(|u| u.error = Some("SocketException: refused".into()));
        let (_shell, _view, cx) = open_details_over(cx, snap, 0);
        tab_to(cx, "net-sec-overview");
        tab(cx);
        assert!(focused(cx, "net-sec-error"));
        tab(cx);
        assert!(focused(cx, "net-sec-request-headers"));
    }

    #[gpui_kit::test]
    fn a_focused_heading_that_goes_away_leaves_the_keys_working(cx: &mut TestAppContext) {
        let (_shell, _view, cx, h, mut w, run) = connected_with(cx, |w, run| {
            put(w, run, 0, |u| u.error = Some("refused".into()));
        });
        tab_to(cx, "net-sec-error");
        put(&mut w, run, 0, |_| {});
        h.snaps.send(w.publish()).unwrap();
        cx.run_until_parked();
        assert!(!present(cx, "net-sec-error"), "the error went");
        tab(cx);
        assert!(focused(cx, "net-copy-url"), "Tab starts at the pane's top");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!present(cx, "net-details"), "Esc closes the details");
    }

    fn enter_and_space_at(cx: &mut TestAppContext, width: f32) {
        let (_view, cx) = open_from_the_list(cx, 1, width);
        tab_to(cx, "net-sec-overview");
        for (key, open) in [("enter", false), ("space", true)] {
            activate(cx, key);
            assert_eq!(present(cx, "net-overview-start"), open, "{key}");
            assert_eq!(expanded(cx, "net-sec-overview"), Some(open), "{key}");
            assert!(focused(cx, "net-sec-overview"), "{key} keeps the focus");
        }
    }

    #[gpui_kit::test]
    fn enter_and_space_toggle_a_focused_heading_beside_the_list(cx: &mut TestAppContext) {
        enter_and_space_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn enter_and_space_toggle_a_focused_heading_over_the_list(cx: &mut TestAppContext) {
        enter_and_space_at(cx, 960.);
    }

    fn title_and_state_at(cx: &mut TestAppContext, width: f32) {
        use gpui_kit::px;
        let cx = open_tall(cx, &numbered(200), width, 1000.);
        for (key, title) in SECTIONS {
            let id = format!("net-sec-{key}");
            assert_eq!(text_of(cx, &id).as_deref(), Some(title));
            assert_eq!(expanded(cx, &id), Some(true), "{key}");
        }
        click(cx, "net-sec-overview");
        assert_eq!(expanded(cx, "net-sec-overview"), Some(false));
        scroll_to(cx, "response-body", px(-500.));
        assert_eq!(
            text_of(cx, "net-pinned-toggle").as_deref(),
            Some("Response body")
        );
        assert_eq!(expanded(cx, "net-pinned-toggle"), Some(true));
    }

    #[gpui_kit::test]
    fn headings_carry_their_title_and_state_beside_the_list(cx: &mut TestAppContext) {
        title_and_state_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn headings_carry_their_title_and_state_over_the_list(cx: &mut TestAppContext) {
        title_and_state_at(cx, 960.);
    }

    #[gpui_kit::test]
    fn a_click_on_the_pinned_heading_takes_no_focus(cx: &mut TestAppContext) {
        use gpui_kit::px;
        for width in [1280., 960.] {
            let cx = open_tall(cx, &numbered(500), width, 1000.);
            scroll_to(cx, "response-body", px(-2_000.));
            cx.update(|window, cx| window.blur(cx));
            for id in ["net-pinned-action", "net-pinned-toggle"] {
                click(cx, id);
                let focused = cx.update(|window, cx| window.focused(cx));
                assert!(focused.is_none(), "{id} at {width} takes no focus");
            }
            cx.update(|window, _| window.remove_window());
        }
    }

    fn click_then_tab_at(cx: &mut TestAppContext, width: f32) {
        let (view, cx) = open_from_the_list(cx, 3, width);
        click(cx, "net-sec-overview");
        click(cx, "net-details-url");
        assert!(list_is_focused(&view, cx));
        tab_to(cx, "net-sec-overview");
        activate(cx, "enter");
        assert!(
            present(cx, "net-overview-start"),
            "opened again from the keyboard"
        );
    }

    #[gpui_kit::test]
    fn tab_still_reaches_a_heading_after_a_click_beside_the_list(cx: &mut TestAppContext) {
        click_then_tab_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn tab_still_reaches_a_heading_after_a_click_over_the_list(cx: &mut TestAppContext) {
        click_then_tab_at(cx, 960.);
    }

    /// Where the details pane was painted with the focus ring, in the next frame.
    fn rings(cx: &mut VisualTestContext) -> Vec<gpui_kit::Bounds<gpui_kit::Pixels>> {
        use gpui_kit::{Hsla, bounds, point, px, size};
        use traceflare_ui::theme::TokensExt as _;
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let accent = Hsla::from(cx.tokens().accent);
            let scale = window.scale_factor();
            let pane = window.find("net-details").bounds();
            let mut rings: Vec<_> = window
                .painted_quads()
                .into_iter()
                // Any opacity: the overlay fades its whole content in.
                .filter(|q| q.border_color.alpha(1.) == accent && q.border_widths.top.0 > 0.)
                .map(|q| {
                    let at = |v: gpui_kit::ScaledPixels| px(v.0 / scale);
                    bounds(
                        point(at(q.bounds.origin.x), at(q.bounds.origin.y)),
                        size(at(q.bounds.size.width), at(q.bounds.size.height)),
                    )
                })
                .filter(|b| pane.contains(&b.center()))
                .collect();
            // One border is painted as several quads of the same bounds.
            rings.dedup();
            rings
        })
    }

    fn ring_at(cx: &mut TestAppContext, width: f32) {
        let (_view, cx) = open_from_the_list(cx, 1, width);
        let row = |cx: &mut VisualTestContext| {
            (
                drawn(cx, "net-section-overview").unwrap(),
                drawn(cx, "net-sec-overview").unwrap(),
            )
        };
        let unfocused = row(cx);
        click(cx, "net-sec-overview");
        click(cx, "net-sec-overview");
        assert_eq!(rings(cx), Vec::new(), "a click shows no ring");
        tab_to(cx, "net-sec-overview");
        let ring = rings(cx);
        assert_eq!(ring.len(), 1, "one ring");
        let (section, toggle) = row(cx);
        assert_eq!(ring[0].top(), section.top());
        assert!(ring[0].contains(&toggle.center()));
        assert_eq!((section, toggle), unfocused, "the ring moves nothing");
        // A click elsewhere leaves the focus on the heading and hides the ring.
        click(cx, "net-details-url");
        assert!(focused(cx, "net-sec-overview"));
        assert_eq!(rings(cx), Vec::new());
    }

    #[gpui_kit::test]
    fn a_heading_shows_the_focus_ring_only_from_the_keyboard_beside_the_list(
        cx: &mut TestAppContext,
    ) {
        ring_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn a_heading_shows_the_focus_ring_only_from_the_keyboard_over_the_list(
        cx: &mut TestAppContext,
    ) {
        ring_at(cx, 960.);
    }

    /// Section `key`'s whole heading row is inside the scroll area, under no pinned copy.
    fn assert_in_view(cx: &mut VisualTestContext, key: &str) {
        let area = drawn(cx, "net-details-scroll").unwrap();
        let top = drawn_top(cx, &section_id(key));
        let toggle = drawn(cx, &format!("net-sec-{key}")).unwrap();
        // The row is padded alike above and below its toggle.
        let bottom = toggle.bottom() + (toggle.top() - top);
        assert!(top >= area.top(), "{key} starts above the view");
        assert!(bottom <= area.bottom(), "{key} ends below the view");
        if let Some(pinned) = drawn(cx, "net-pinned") {
            assert!(top >= pinned.bottom(), "{key} is under the pinned copy");
        }
    }

    fn tab_scrolls_at(cx: &mut TestAppContext, width: f32) {
        let cx = open_tall(cx, &numbered(200), width, 600.);
        assert!(
            drawn_top(cx, "net-section-timing") > drawn(cx, "net-details-scroll").unwrap().bottom(),
            "there is something to scroll to"
        );
        tab_to(cx, "net-details-close");
        for (key, _) in SECTIONS {
            tab(cx);
            // The frame the Tab causes shows the heading.
            assert!(focused(cx, &format!("net-sec-{key}")));
            assert_in_view(cx, key);
        }
        for (key, _) in SECTIONS.iter().rev().skip(1) {
            shift_tab(cx);
            assert!(focused(cx, &format!("net-sec-{key}")));
            assert_in_view(cx, key);
        }
    }

    #[gpui_kit::test]
    fn tab_to_a_heading_out_of_view_scrolls_it_into_view_beside_the_list(cx: &mut TestAppContext) {
        tab_scrolls_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn tab_to_a_heading_out_of_view_scrolls_it_into_view_over_the_list(cx: &mut TestAppContext) {
        tab_scrolls_at(cx, 960.);
    }

    fn a_covered_heading_at(cx: &mut TestAppContext, width: f32) {
        use gpui_kit::px;
        let cx = open_tall(cx, &numbered(500), width, 1000.);
        tab_to(cx, "net-sec-response-body");
        scroll_to(cx, "response-body", px(-2_000.));
        let edge = drawn_top(cx, "net-details-scroll");
        let ring = rings(cx);
        assert_eq!(ring.len(), 1, "the pinned copy shows the ring: {ring:?}");
        assert_eq!(ring[0].top(), edge);
        // Enter acts on what the copy shows, so the heading stays in view.
        for open in [false, true] {
            activate(cx, "enter");
            assert_eq!(expanded(cx, "net-sec-response-body"), Some(open));
            assert_eq!(drawn_top(cx, "net-section-response-body"), edge);
        }
        // Moving the focus back onto a covered heading scrolls it out from under the copy.
        tab(cx);
        assert!(focused(cx, "net-sec-timing"));
        scroll_to(cx, "response-body", px(-2_000.));
        assert!(drawn(cx, "net-pinned").is_some());
        shift_tab(cx);
        assert_eq!(drawn_top(cx, "net-section-response-body"), edge);
        assert!(drawn(cx, "net-pinned").is_none());
    }

    #[gpui_kit::test]
    fn a_heading_under_the_pinned_copy_stays_usable_beside_the_list(cx: &mut TestAppContext) {
        a_covered_heading_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn a_heading_under_the_pinned_copy_stays_usable_over_the_list(cx: &mut TestAppContext) {
        a_covered_heading_at(cx, 960.);
    }

    #[gpui_kit::test]
    fn scrolling_away_from_a_focused_heading_does_not_scroll_back(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let cx = open_tall(cx, &numbered(500), 1280., 1000.);
        tab_to(cx, "net-sec-request-headers");
        scroll_to(cx, "response-body", px(-2_000.));
        let line = line_at_the_edge(cx, 0..500);
        frame(cx);
        assert_eq!(line_at_the_edge(cx, 0..500), line);
        assert!(focused(cx, "net-sec-request-headers"));
    }

    fn escape_from_a_heading_at(cx: &mut TestAppContext, width: f32) {
        let (view, cx) = open_from_the_list(cx, 1, width);
        tab_to(cx, "net-sec-request-headers");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        frame(cx);
        assert!(!present(cx, "net-details"), "the details closed");
        assert!(list_is_focused(&view, cx));
    }

    #[gpui_kit::test]
    fn escape_on_a_heading_closes_the_details_beside_the_list(cx: &mut TestAppContext) {
        escape_from_a_heading_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn escape_on_a_heading_closes_the_details_over_the_list(cx: &mut TestAppContext) {
        escape_from_a_heading_at(cx, 960.);
    }

    #[gpui_kit::test]
    fn a_focused_heading_keeps_focus_across_the_layout_switch(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        let (_view, cx) = open_from_the_list(cx, 1, 1280.);
        tab_to(cx, "net-sec-request-headers");
        for width in [960., 1280.] {
            cx.simulate_resize(size(px(width), px(1000.)));
            cx.run_until_parked();
            frame(cx);
            assert_eq!(present(cx, "net-details-overlay"), width == 960.);
            assert!(focused(cx, "net-sec-request-headers"), "at {width}");
        }
    }

    /// Like [`open_from_the_list`] with three requests, the first of them failed, fed by a live
    /// session.
    fn open_on_a_failed_request(
        cx: &mut TestAppContext,
        width: f32,
    ) -> (
        gpui_kit::Entity<NetworkView>,
        &mut VisualTestContext,
        crate::test_support::FakeHandle,
        traceflare_store::SessionWriter,
        RunId,
    ) {
        use gpui_kit::{px, size};
        let (_shell, view, cx, h, w, run) = connected_with(cx, |w, run| {
            put(w, run, 0, |u| u.error = Some("refused".into()));
            put(w, run, 1, |_| {});
            put(w, run, 2, |_| {});
        });
        cx.simulate_resize(size(px(width), px(1000.)));
        cx.run_until_parked();
        frame(cx);
        let list = view.read_with(cx, |v, cx| v.focus_handle(cx));
        cx.update(|window, cx| window.focus(&list, cx));
        frame(cx);
        (view, cx, h, w, run)
    }

    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        frame(cx);
    }

    /// `j` moves the selection to the next request and a tool shortcut leaves Network.
    fn keys_work(view: &gpui_kit::Entity<NetworkView>, cx: &mut VisualTestContext, after: &str) {
        moves_the_selection(view, cx, "j", after);
        press(cx, "cmd-5", "ctrl-5");
        settle(cx);
        assert!(
            !present(cx, "net-list"),
            "Cmd-5 leaves Network after {after}"
        );
    }

    fn the_palette_leaves_the_error_behind_at(cx: &mut TestAppContext, width: f32) {
        let (view, cx, ..) = open_on_a_failed_request(cx, width);
        tab_to(cx, "net-sec-error");
        press(cx, "cmd-k", "ctrl-k");
        settle(cx);
        cx.simulate_input("item/1");
        settle(cx);
        cx.simulate_keystrokes("enter");
        settle(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(1));
        assert!(!present(cx, "net-sec-error"));
        keys_work(&view, cx, "the palette opened another request");
    }

    #[gpui_kit::test]
    fn keys_work_after_the_palette_leaves_the_focused_error_beside_the_list(
        cx: &mut TestAppContext,
    ) {
        the_palette_leaves_the_error_behind_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn keys_work_after_the_palette_leaves_the_focused_error_over_the_list(cx: &mut TestAppContext) {
        the_palette_leaves_the_error_behind_at(cx, 960.);
    }

    fn the_error_goes_under_the_palette_at(cx: &mut TestAppContext, width: f32) {
        let (view, cx, h, mut w, run) = open_on_a_failed_request(cx, width);
        tab_to(cx, "net-sec-error");
        press(cx, "cmd-k", "ctrl-k");
        settle(cx);
        put(&mut w, run, 0, |_| {});
        h.snaps.send(w.publish()).unwrap();
        settle(cx);
        assert!(!present(cx, "net-sec-error"), "the error went");
        cx.simulate_keystrokes("escape");
        settle(cx);
        keys_work(&view, cx, "the palette closed");
    }

    #[gpui_kit::test]
    fn keys_work_after_the_focused_error_goes_under_the_palette_beside_the_list(
        cx: &mut TestAppContext,
    ) {
        the_error_goes_under_the_palette_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn keys_work_after_the_focused_error_goes_under_the_palette_over_the_list(
        cx: &mut TestAppContext,
    ) {
        the_error_goes_under_the_palette_at(cx, 960.);
    }

    fn the_error_is_focused_and_gone_in_one_frame_at(cx: &mut TestAppContext, width: f32) {
        let (view, cx, ..) = open_on_a_failed_request(cx, width);
        tab_to(cx, "net-sec-overview");
        cx.update(|window, cx| {
            // The next Tab stop is the error heading; no frame is drawn with it focused.
            window.focus_next(cx);
            view.update(cx, |v, cx| v.select_next(cx));
        });
        settle(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(1));
        assert!(!present(cx, "net-sec-error"));
        keys_work(&view, cx, "the error was focused and gone at once");
    }

    #[gpui_kit::test]
    fn keys_work_when_the_error_is_focused_and_gone_in_one_frame_beside_the_list(
        cx: &mut TestAppContext,
    ) {
        the_error_is_focused_and_gone_in_one_frame_at(cx, 1280.);
    }

    #[gpui_kit::test]
    fn keys_work_when_the_error_is_focused_and_gone_in_one_frame_over_the_list(
        cx: &mut TestAppContext,
    ) {
        the_error_is_focused_and_gone_in_one_frame_at(cx, 960.);
    }

    #[gpui_kit::test]
    fn focus_that_moved_after_the_frame_was_drawn_stays_there(cx: &mut TestAppContext) {
        let (view, cx, ..) = open_on_a_failed_request(cx, 1280.);
        tab_to(cx, "net-sec-error");
        cx.update(|window, cx| {
            view.update(cx, |v, cx| v.select_next(cx));
            // A frame drawn inside an input event, which then moves the focus.
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |v, cx| v.focus_search(window, cx));
        });
        settle(cx);
        assert!(!present(cx, "net-sec-error"));
        assert!(cx.update(|window, cx| view.read(cx).filter_focused(window, cx)));
    }

    /// Back to no selection with `control` focused: the pane shows its placeholder beside the
    /// list, or closes over it.
    fn the_selection_clears_under_at(cx: &mut TestAppContext, control: &str, width: f32) {
        use gpui_kit::component::WindowExt as _;
        let (view, cx) = open_from_the_list(cx, 3, width);
        tab_to(cx, control);
        press(cx, "cmd-[", "ctrl-[");
        settle(cx);
        assert_eq!(view.read_with(cx, |v, _| v.selected()), None);
        assert_eq!(present(cx, "net-details"), width == 1280.);
        press(cx, "cmd-k", "ctrl-k");
        settle(cx);
        let palette = cx.update(|window, cx| window.has_active_dialog(cx));
        assert!(palette, "Cmd-K opens the palette after {control} went");
        cx.simulate_keystrokes("escape");
        settle(cx);
        cx.simulate_keystrokes("j");
        settle(cx);
        let selected = view.read_with(cx, |v, _| v.selected());
        assert!(
            selected.is_some(),
            "j selects a request after {control} went"
        );
    }

    #[gpui_kit::test]
    fn keys_work_after_the_selection_clears_under_a_focused_heading_beside_the_list(
        cx: &mut TestAppContext,
    ) {
        the_selection_clears_under_at(cx, "net-sec-timing", 1280.);
    }

    #[gpui_kit::test]
    fn keys_work_after_the_selection_clears_under_a_focused_header_button_beside_the_list(
        cx: &mut TestAppContext,
    ) {
        the_selection_clears_under_at(cx, "net-copy-url", 1280.);
    }

    #[gpui_kit::test]
    fn keys_work_after_the_selection_clears_under_a_focused_heading_over_the_list(
        cx: &mut TestAppContext,
    ) {
        the_selection_clears_under_at(cx, "net-sec-timing", 960.);
    }
}
