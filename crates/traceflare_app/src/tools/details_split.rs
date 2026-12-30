//! A list beside a details pane the user can resize, or the pane over the list when the two do
//! not fit. Network, Logs and Performance each own one.
//!
//! The layout is chosen while the view renders, from the window's width minus how much of that
//! width the tool body does not use. That inset is measured at the last prepaint, so a window
//! resize picks the right layout in its first frame instead of one frame later.

use gpui_kit::Animation;
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::component::button::Button;
use gpui_kit::component::resizable::{
    ResizablePanelEvent, ResizableState, h_resizable, resizable_panel,
};
use gpui_kit::{
    AnimationExt as _, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeystrokeEvent, ParentElement as _, Pixels, Styled as _,
    Subscription, TestSupportExt as _, Window, canvas, div,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use traceflare_ui::tokens::{layout, motion};

#[cfg(test)]
thread_local! {
    /// The overlay fade's progress the last time it was built.
    pub(crate) static FADE: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Ids of one tool's split. Static, so a render allocates nothing.
#[derive(Clone, Copy)]
pub(crate) struct SplitIds {
    /// The resizable group beside the list.
    pub split: &'static str,
    /// The area the list, the pane and the overlay share.
    pub body: &'static str,
    /// The pane laid over the list.
    pub overlay: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    SideBySide,
    Overlay,
}

/// Side by side when `body` holds the list at its `floor` plus the narrowest pane.
pub(crate) fn layout_for(body: Pixels, floor: Pixels) -> Layout {
    if body >= floor + layout::DETAILS_MIN {
        Layout::SideBySide
    } else {
        Layout::Overlay
    }
}

/// A list beside a details pane the user can resize, or the pane over the list when the two do
/// not fit.
pub(crate) struct DetailsSplit {
    ids: SplitIds,
    /// The narrowest the list may be beside the pane.
    floor: Pixels,
    /// Drives the divider, and keeps the pane's width while the pane is closed.
    state: Entity<ResizableState>,
    /// Keeps the stored pane width inside its limits after a drag.
    _clamp: Subscription,
    /// Window width minus body width, measured at the last prepaint; `None` before the first.
    inset: Rc<Cell<Option<Pixels>>>,
    // gpui-base registers a weak handle. Give each layout its own focus scope so the overlay
    // registration cannot follow the pane into the split.
    pane_focus: Rc<RefCell<Option<(Layout, FocusHandle)>>>,
    /// Wraps the list while the overlay covers it. Never a tab stop itself.
    covered: FocusHandle,
    overlay_end: FocusHandle,
    /// Keeps Tab out of what the overlay covers, from wherever it starts.
    _tab: Subscription,
    header_buttons: RefCell<HashMap<&'static str, FocusHandle>>,
}

impl DetailsSplit {
    pub fn new<V: 'static>(
        ids: SplitIds,
        floor: Pixels,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let state = cx.new(|_| ResizableState::default());
        // The group clamps only the panel being dragged, so the pane can end up with the space
        // the list gave up. The drag-end event is where that stored width is corrected.
        let _clamp = cx.subscribe_in(
            &state,
            window,
            move |_, state, _: &ResizablePanelEvent, window, cx| {
                let (stored, container) = {
                    let state = state.read(cx);
                    (state.sizes().get(1).copied(), state.container_size())
                };
                if let Some(stored) = stored {
                    let kept = stored.clamp(layout::DETAILS_MIN, pane_max(container, floor));
                    if stored != kept {
                        state.update(cx, |state, cx| state.resize_panel(1, kept, window, cx));
                    }
                }
            },
        );
        let pane_focus = Rc::new(RefCell::new(None));
        let covered = cx.focus_handle().tab_stop(false);
        let overlay_end = cx.focus_handle().tab_index(isize::MAX).tab_stop(false);
        let _tab = {
            let (pane_focus, covered, end) =
                (pane_focus.clone(), covered.clone(), overlay_end.clone());
            let own_window = window.window_handle();
            cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() == own_window {
                    skip_covered(event, &pane_focus, &covered, &end, window, cx);
                }
            })
        };
        Self {
            ids,
            floor,
            state,
            _clamp,
            inset: Rc::new(Cell::new(None)),
            pane_focus,
            covered,
            overlay_end,
            _tab,
            header_buttons: RefCell::default(),
        }
    }

    pub(crate) fn header_button(&self, id: &'static str, cx: &App) -> Button {
        let mut handles = self.header_buttons.borrow_mut();
        let focus = handles.entry(id).or_insert_with(|| cx.focus_handle());
        Button::new(id).track_focus(focus)
    }

    /// The layout this frame uses. A caller asks before it builds a placeholder pane.
    pub fn layout(&self, window: &Window) -> Layout {
        layout_at(self.inset.get(), window.viewport_size().width, self.floor)
    }

    /// The focus handle of the drawn pane container, or `None` when no pane is open.
    pub fn pane_focus(&self) -> Option<FocusHandle> {
        self.pane_focus
            .borrow()
            .as_ref()
            .map(|(_, handle)| handle.clone())
    }

    /// `list` alone, beside `pane`, or under `pane`, by [`Self::layout`]. If the pane holds focus,
    /// a layout switch keeps it on the same header button or moves it to the new pane container.
    /// Closing moves it to `list_focus`.
    pub fn render<V: 'static>(
        &self,
        list: AnyElement,
        list_focus: &FocusHandle,
        pane: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let layout = self.layout(window);
        let body_width =
            window.viewport_size().width - self.inset.get().unwrap_or(layout::SIDEBAR_WIDTH);
        let mut pane_focus = self.pane_focus.borrow_mut();
        let previous_layout = pane_focus.as_ref().map(|(layout, _)| *layout);
        let next_layout = pane.is_some().then_some(layout);
        if previous_layout != next_layout {
            let had_pane_focus = pane_focus
                .as_ref()
                .is_some_and(|(_, handle)| handle.contains_focused(window, cx));
            *pane_focus = next_layout.map(|layout| {
                let handle = cx.focus_handle().tab_stop(false);
                let handle = match layout {
                    Layout::Overlay => handle.tab_index(isize::MIN),
                    Layout::SideBySide => handle,
                };
                (layout, handle)
            });
            let keeps_header_focus = next_layout.is_some()
                && self
                    .header_buttons
                    .borrow()
                    .values()
                    .any(|handle| handle.is_focused(window));
            if had_pane_focus && !keeps_header_focus {
                let target = pane_focus.as_ref().map_or(list_focus, |(_, handle)| handle);
                window.focus(target, cx);
            }
        }
        // A header button can disappear with its record while it has the focus, leaving keys on
        // an undrawn handle. Check after the frame draws, because a cached pane builds its
        // elements after this.
        let focused = self
            .header_buttons
            .borrow()
            .values()
            .find(|handle| handle.is_focused(window))
            .cloned();
        if let Some(control) = focused {
            let pane = pane_focus.as_ref().map(|(_, handle)| handle.clone());
            let list = list_focus.clone();
            window.defer(cx, move |window, cx| {
                if control.is_focused(window)
                    && !pane.is_some_and(|pane| pane.contains(&control, window))
                {
                    window.focus(&list, cx);
                }
            });
        }
        let pane = pane.zip(pane_focus.as_ref());

        let owner = cx.entity_id();
        let inset = self.inset.clone();
        let floor = self.floor;
        let measure = canvas(
            move |bounds, window, cx| {
                let viewport = window.viewport_size().width;
                let measured = viewport - bounds.size.width;
                let before = inset.replace(Some(measured));
                // A notify raised during a draw schedules no frame, so it waits for the draw to end.
                if layout_at(before, viewport, floor) != layout_at(Some(measured), viewport, floor)
                {
                    window.defer(cx, move |_, cx| cx.notify(owner));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let body = div()
            .id(self.ids.body)
            .test_support()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .min_w_0()
            .child(measure);
        match pane {
            None => body.child(list),
            Some((pane, (Layout::SideBySide, focus))) => body.child(
                h_resizable(self.ids.split)
                    .with_state(&self.state)
                    .child(
                        resizable_panel()
                            .size_range(self.floor..Pixels::MAX)
                            .child(list),
                    )
                    .child(
                        resizable_panel()
                            .size(layout::DETAILS_WIDTH)
                            .size_range(layout::DETAILS_MIN..pane_max(body_width, floor))
                            .fixed()
                            .child(div().size_full().track_focus(focus).child(pane)),
                    ),
            ),
            Some((pane, (Layout::Overlay, focus))) => body
                .child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .track_focus(&self.covered)
                        .child(list),
                )
                .child(self.overlay(pane, focus)),
        }
        .into_any_element()
    }

    /// `pane` over the whole body. It fades in once, when it appears; a selection change inside
    /// an open overlay keeps the same animation and does not replay it.
    fn overlay(&self, pane: AnyElement, focus: &FocusHandle) -> impl IntoElement {
        let [x1, y1, x2, y2] = motion::EASE_OUT;
        div()
            .id(self.ids.overlay)
            .test_support()
            .absolute()
            .inset_0()
            // Clicks, hover and the wheel stop here instead of reaching the list underneath.
            .occlude()
            .tab_group()
            .child(pane)
            .child(div().absolute().track_focus(&self.overlay_end))
            .focus_trap(self.ids.overlay, focus)
            .with_animation(
                self.ids.overlay,
                Animation::new(motion::OVERLAY).with_easing(cubic_bezier(x1, y1, x2, y2)),
                |el, progress| {
                    #[cfg(test)]
                    FADE.with(|f| f.set(Some(progress)));
                    el.opacity(progress)
                },
            )
    }
}

/// Tab and Shift-Tab while the overlay is on screen. The pane is a focus trap and the app root
/// already confines Tab inside it; every other start is handled here. A start inside the
/// covered list enters the pane at its first or last control. Any other start takes the normal
/// order and steps past whatever the overlay covers.
fn skip_covered(
    event: &KeystrokeEvent,
    pane_focus: &RefCell<Option<(Layout, FocusHandle)>>,
    covered: &FocusHandle,
    end: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let keystroke = &event.keystroke;
    let m = &keystroke.modifiers;
    if keystroke.key != "tab" || m.control || m.alt || m.platform || m.function {
        return;
    }
    let Some(pane) = pane_focus
        .borrow()
        .as_ref()
        .filter(|(layout, _)| *layout == Layout::Overlay)
        .map(|(_, handle)| handle.clone())
    else {
        return;
    };
    // The end marker sits inside the overlay, so this holds only while the overlay is drawn.
    if !pane.contains(end, window) || gpui_kit::base::active_focus_trap(window, cx).is_some() {
        return;
    }
    cx.stop_propagation();
    let step = |window: &mut Window, cx: &mut App| {
        if m.shift {
            window.focus_prev(cx)
        } else {
            window.focus_next(cx)
        }
    };
    if covered.contains_focused(window, cx) {
        window.focus(if m.shift { end } else { &pane }, cx);
        step(window, cx);
        return;
    }
    step(window, cx);
    let mut visited = Vec::new();
    while covered.contains_focused(window, cx) {
        let focused = window.focused(cx);
        if visited.contains(&focused) {
            break;
        }
        visited.push(focused);
        step(window, cx);
    }
}

/// The widest the pane may be in a body `body` wide: the list keeps its `floor`.
fn pane_max(body: Pixels, floor: Pixels) -> Pixels {
    (body - floor).clamp(layout::DETAILS_MIN, layout::DETAILS_MAX)
}

fn layout_at(inset: Option<Pixels>, viewport: Pixels, floor: Pixels) -> Layout {
    layout_for(viewport - inset.unwrap_or(layout::SIDEBAR_WIDTH), floor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::ShowPerformance;
    use crate::nav::{Location, Page, Selection, SessionTime, TimeRange, Tool};
    use crate::perf::{Counter, snapshot as renders};
    use crate::shell::MainWindow;
    use crate::test_support::{
        bounds_of, drag_divider, exists, frame_at, log_at, open_shell_snapshot, press, request,
        snapshot,
    };
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
    };
    use std::time::Duration;
    use traceflare_store::logs::LogLevel;
    use traceflare_ui::tokens::layout::{
        DETAILS_MIN, FRAMES_LIST_MIN, LOGS_LIST_MIN, NET_LIST_MIN, SIDEBAR_WIDTH,
    };

    const MS: u64 = 1_000_000;
    const ROW: usize = 3;

    /// Runs `$body` once per tool, each in a test of its own.
    macro_rules! per_tool {
        (fn $name:ident($case:ident, $cx:ident) $body:block) => {
            mod $name {
                use super::*;
                fn run($case: Case, $cx: &mut TestAppContext) $body
                #[gpui_kit::test]
                fn network(cx: &mut TestAppContext) {
                    run(Case::Network, cx)
                }
                #[gpui_kit::test]
                fn logs(cx: &mut TestAppContext) {
                    run(Case::Logs, cx)
                }
                #[gpui_kit::test]
                fn performance(cx: &mut TestAppContext) {
                    run(Case::Performance, cx)
                }
            }
        };
    }

    /// Like [`per_tool`], for the two tools that show a placeholder pane without a selection.
    macro_rules! per_list_tool {
        (fn $name:ident($case:ident, $cx:ident) $body:block) => {
            mod $name {
                use super::*;
                fn run($case: Case, $cx: &mut TestAppContext) $body
                #[gpui_kit::test]
                fn network(cx: &mut TestAppContext) {
                    run(Case::Network, cx)
                }
                #[gpui_kit::test]
                fn logs(cx: &mut TestAppContext) {
                    run(Case::Logs, cx)
                }
            }
        };
    }

    /// Like [`per_tool`], for the two tools whose window is wide enough to cross the switch width
    /// inside the app. Logs only crosses below the window minimum.
    macro_rules! per_crossing_tool {
        (fn $name:ident($case:ident, $cx:ident) $body:block) => {
            mod $name {
                use super::*;
                fn run($case: Case, $cx: &mut TestAppContext) $body
                #[gpui_kit::test]
                fn network(cx: &mut TestAppContext) {
                    run(Case::Network, cx)
                }
                #[gpui_kit::test]
                fn performance(cx: &mut TestAppContext) {
                    run(Case::Performance, cx)
                }
            }
        };
    }

    /// What a tool shows, as the user sees it.
    #[derive(Debug, PartialEq)]
    struct State {
        open: bool,
        selected: Option<u32>,
        /// The first row on screen.
        first_row: usize,
    }

    #[derive(Clone, Copy, Debug)]
    enum Case {
        Network,
        Logs,
        Performance,
    }

    impl Case {
        fn pane(self) -> &'static str {
            match self {
                Case::Network => "net-details",
                Case::Logs => "logs-details",
                Case::Performance => "frame-details",
            }
        }

        fn overlay(self) -> &'static str {
            match self {
                Case::Network => "net-details-overlay",
                Case::Logs => "logs-details-overlay",
                Case::Performance => "frame-details-overlay",
            }
        }

        fn body(self) -> &'static str {
            match self {
                Case::Network => "net-body",
                Case::Logs => "logs-body",
                Case::Performance => "perf-body",
            }
        }

        fn close(self) -> &'static str {
            match self {
                Case::Network => "net-details-close",
                Case::Logs => "logs-details-close",
                Case::Performance => "details-close",
            }
        }

        /// The controls in the pane's header row, in tab order.
        fn controls(self) -> &'static [&'static str] {
            match self {
                Case::Network => &["net-copy-url", "net-copy-headers", "net-details-close"],
                Case::Logs => &["logs-copy-text", "logs-copy-json", "logs-details-close"],
                Case::Performance => &["details-close"],
            }
        }

        fn list(self) -> &'static str {
            match self {
                Case::Network => "net-list",
                Case::Logs => "logs-list",
                Case::Performance => "frames-table",
            }
        }

        fn floor(self) -> Pixels {
            match self {
                Case::Network => NET_LIST_MIN,
                Case::Logs => LOGS_LIST_MIN,
                Case::Performance => FRAMES_LIST_MIN,
            }
        }

        /// The narrowest window that shows the pane beside the list.
        fn switch(self) -> f32 {
            f32::from(self.floor() + DETAILS_MIN + SIDEBAR_WIDTH)
        }

        /// A window that shows the pane over the list. Logs never gets this narrow in the app.
        fn narrow(self) -> f32 {
            match self {
                Case::Logs => self.switch() - 1.,
                _ => 960.,
            }
        }

        fn toolbar(self) -> Option<Counter> {
            match self {
                Case::Network => Some(Counter::NetworkToolbar),
                Case::Logs => Some(Counter::LogsToolbar),
                Case::Performance => None,
            }
        }

        fn snapshot(self) -> std::sync::Arc<traceflare_store::Snapshot> {
            snapshot(|w, run| match self {
                Case::Network => {
                    for i in 0..60u64 {
                        let url = format!("http://a.com/item/{i}");
                        request(w, run, "GET", &url, Some(200), i * 100, Some(i * 100 + 50));
                    }
                }
                Case::Logs => {
                    for i in 0..60u64 {
                        w.push_log(log_at(run, i * 1_000, LogLevel::Info));
                    }
                }
                Case::Performance => {
                    for i in 0..40u64 {
                        w.push_frame(frame_at(run, i, i * 20, 5, 5));
                    }
                }
            })
        }

        /// The tool's page at a window `width` wide, with nothing selected.
        fn show(
            self,
            cx: &mut TestAppContext,
            width: f32,
        ) -> (gpui_kit::Entity<MainWindow>, &mut VisualTestContext) {
            let (shell, cx) = open_shell_snapshot(cx, self.snapshot());
            cx.simulate_resize(size(px(width), px(800.)));
            match self {
                Case::Network => press(cx, "cmd-4", "ctrl-4"),
                Case::Logs => press(cx, "cmd-5", "ctrl-5"),
                Case::Performance => cx.dispatch_action(ShowPerformance),
            }
            cx.run_until_parked();
            frame(cx);
            // Network and Logs open scrolled to the end, so the rows to click are off screen.
            self.scroll_to(&shell, 0, cx);
            (shell, cx)
        }

        /// [`Self::show`], then the details of one item opened the way a user opens them.
        fn open(
            self,
            cx: &mut TestAppContext,
            width: f32,
        ) -> (gpui_kit::Entity<MainWindow>, &mut VisualTestContext) {
            let (shell, cx) = self.show(cx, width);
            self.open_details(&shell, cx);
            (shell, cx)
        }

        fn open_details(self, shell: &gpui_kit::Entity<MainWindow>, cx: &mut VisualTestContext) {
            match self {
                Case::Network => {
                    click(cx, ("row", ROW));
                    cx.simulate_keystrokes("enter");
                }
                Case::Logs => {
                    click(cx, format!("log-row-{ROW}"));
                    cx.simulate_keystrokes("enter");
                }
                Case::Performance => self.select_frame(shell, ROW, cx),
            }
            cx.run_until_parked();
            frame(cx);
        }

        /// Selects frame `seq` the way a link to it would, keeping a range.
        fn select_frame(
            self,
            shell: &gpui_kit::Entity<MainWindow>,
            seq: usize,
            cx: &mut VisualTestContext,
        ) {
            let id = shell.read_with(cx, |s, cx| {
                s.performance_view()
                    .read(cx)
                    .snapshot_frame(seq, cx)
                    .expect("frame")
                    .id
            });
            let to = Location {
                page: Page::Tool(Tool::Performance),
                selection: Some(Selection::Frame(id)),
                range: Some(TimeRange::new(SessionTime(0), SessionTime(1_000 * MS))),
            };
            shell.update_in(cx, |s, w, cx| s.navigate(to, w, cx));
            cx.run_until_parked();
            frame(cx);
        }

        /// Selects the next item.
        fn select_next(self, shell: &gpui_kit::Entity<MainWindow>, cx: &mut VisualTestContext) {
            match self {
                Case::Performance => self.select_frame(shell, ROW + 1, cx),
                _ => {
                    cx.simulate_keystrokes("down");
                    cx.run_until_parked();
                    frame(cx);
                }
            }
        }

        fn scroll_to(
            self,
            shell: &gpui_kit::Entity<MainWindow>,
            row: usize,
            cx: &mut VisualTestContext,
        ) {
            match self {
                Case::Network => {
                    let view = shell.read_with(cx, |s, _| s.network_view().clone());
                    view.update(cx, |v, cx| v.scroll_to_row(row, cx));
                }
                Case::Logs => {
                    let view = shell.read_with(cx, |s, _| s.logs_view().clone());
                    view.update(cx, |v, _| v.scroll_to_row(row));
                }
                Case::Performance => {
                    let list =
                        shell.read_with(cx, |s, cx| s.performance_view().read(cx).list().clone());
                    list.update(cx, |l, cx| l.scroll_to_row(row, cx));
                }
            }
            frame(cx);
        }

        fn state(self, shell: &gpui_kit::Entity<MainWindow>, cx: &mut VisualTestContext) -> State {
            match self {
                Case::Network => shell.read_with(cx, |s, cx| {
                    let v = s.network_view().read(cx);
                    State {
                        open: v.details_open(),
                        selected: v.selected(),
                        first_row: v.visible_end(cx).saturating_sub(v.visible_rows(cx)),
                    }
                }),
                Case::Logs => shell.read_with(cx, |s, cx| {
                    let v = s.logs_view().read(cx);
                    State {
                        open: v.details_open(),
                        selected: v.selected(),
                        first_row: v.rendered().start,
                    }
                }),
                Case::Performance => shell.read_with(cx, |s, cx| {
                    let view = s.performance_view().read(cx);
                    let selected = view.selection();
                    State {
                        open: selected.is_some(),
                        selected: selected.map(|id| id.seq as u32),
                        first_row: view.list().read(cx).first_visible_row(cx),
                    }
                }),
            }
        }

        /// The header control that has the keyboard focus, if any.
        fn focused_control(self, cx: &mut VisualTestContext) -> Option<&'static str> {
            cx.update(|window, cx| {
                window.render_frame(cx);
                self.controls().iter().copied().find(|id| {
                    window
                        .try_find(*id)
                        .is_some_and(|e| e.focused() == Some(true))
                })
            })
        }

        /// Presses Tab until `id` has the focus, as a user would; false after `limit` presses.
        fn tab_to(self, id: &'static str, limit: usize, cx: &mut VisualTestContext) -> bool {
            for _ in 0..limit {
                if self.focused_control(cx) == Some(id) {
                    return true;
                }
                cx.simulate_keystrokes("tab");
                cx.run_until_parked();
                frame(cx);
            }
            self.focused_control(cx) == Some(id)
        }

        fn focus_list(self, shell: &gpui_kit::Entity<MainWindow>, cx: &mut VisualTestContext) {
            let handle = self.list_handle(shell, cx);
            cx.update(|window, cx| window.focus(&handle, cx));
            frame(cx);
        }

        fn list_handle(
            self,
            shell: &gpui_kit::Entity<MainWindow>,
            cx: &mut VisualTestContext,
        ) -> gpui_kit::FocusHandle {
            shell.read_with(cx, |s, cx| match self {
                Case::Network => s.network_view().read(cx).focus_handle(cx),
                Case::Logs => s.logs_view().read(cx).focus_handle(),
                Case::Performance => s
                    .performance_view()
                    .read(cx)
                    .list()
                    .read(cx)
                    .focus_handle(cx),
            })
        }

        /// Everything the overlay covers that can take the focus.
        fn covered_handles(
            self,
            shell: &gpui_kit::Entity<MainWindow>,
            cx: &mut VisualTestContext,
        ) -> Vec<gpui_kit::FocusHandle> {
            let mut handles = vec![self.list_handle(shell, cx)];
            if let Case::Performance = self {
                shell.read_with(cx, |s, cx| {
                    let view = s.performance_view().read(cx);
                    handles.push(view.chart().read(cx).focus_handle().clone());
                    handles.push(view.list().read(cx).filter_focus_handle(cx));
                });
            }
            handles
        }

        /// Whether the focused element is on screen. Focus on an element that is not drawn
        /// leaves every key without a handler.
        fn focus_is_live(shell: &gpui_kit::Entity<MainWindow>, cx: &mut VisualTestContext) -> bool {
            let root = shell.read_with(cx, |s, _| s.focus_handle());
            cx.update(|window, cx| root.contains_focused(window, cx))
        }

        fn list_focused(
            self,
            shell: &gpui_kit::Entity<MainWindow>,
            cx: &mut VisualTestContext,
        ) -> bool {
            let handle = self.list_handle(shell, cx);
            cx.update(|window, _| handle.is_focused(window))
        }
    }

    fn frame(cx: &mut VisualTestContext) {
        for _ in 0..2 {
            cx.update(|window, cx| window.render_frame(cx));
        }
        cx.run_until_parked();
    }

    fn resize(cx: &mut VisualTestContext, width: f32) {
        cx.simulate_resize(size(px(width), px(800.)));
        frame(cx);
    }

    fn click(cx: &mut VisualTestContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        frame(cx);
        cx.update(|window, cx| window.click(id, cx));
        cx.run_until_parked();
        frame(cx);
    }

    fn viewport_width(cx: &mut VisualTestContext) -> Pixels {
        cx.update(|window, _| window.viewport_size().width)
    }

    #[test]
    fn layout_switches_where_the_list_floor_and_the_narrowest_pane_fit() {
        for floor in [NET_LIST_MIN, FRAMES_LIST_MIN, LOGS_LIST_MIN] {
            let fits = floor + DETAILS_MIN;
            assert_eq!(layout_for(fits - px(1.), floor), Layout::Overlay);
            assert_eq!(layout_for(fits, floor), Layout::SideBySide);
            assert_eq!(layout_for(fits + px(1.), floor), Layout::SideBySide);
        }
        let window = |floor: Pixels| f32::from(floor + DETAILS_MIN + SIDEBAR_WIDTH);
        assert_eq!(window(NET_LIST_MIN), 1128.);
        assert_eq!(window(FRAMES_LIST_MIN), 1160.);
        assert_eq!(window(LOGS_LIST_MIN), 960.);
    }

    per_tool! {
        fn each_tool_switches_layout_at_its_window_width(case, cx) {
            let (_shell, cx) = case.open(cx, case.switch() - 1.);
            let narrow = exists(cx, case.overlay());
            assert!(narrow, "{case:?} shows the pane over the list one pixel below its width");
            assert!(exists(cx, case.pane()));
            resize(cx, case.switch());
            assert!(!exists(cx, case.overlay()), "{case:?} is side by side at its width");
            let (pane, body) = (bounds_of(cx, case.pane()), bounds_of(cx, case.body()));
            assert!(pane.left() > body.left(), "the pane is beside the list");
            assert!(pane.right() <= viewport_width(cx));
            resize(cx, 1280.);
            assert!(!exists(cx, case.overlay()), "{case:?} is side by side at 1280");
            assert!(exists(cx, case.pane()));
        }
    }

    per_tool! {
        fn the_overlay_covers_the_body_and_stays_on_screen(case, cx) {
            let (_shell, cx) = case.open(cx, case.narrow());
            let widths = match case {
                Case::Logs => [case.narrow(), case.narrow() - 20.],
                _ => [case.narrow(), case.switch() - 1.],
            };
            for width in widths {
                resize(cx, width);
                let viewport = viewport_width(cx);
                let body = bounds_of(cx, case.body());
                assert_eq!(bounds_of(cx, case.overlay()), body, "{case:?} at {width}");
                for id in [case.pane(), case.close()] {
                    assert!(bounds_of(cx, id).right() <= viewport, "{id} at {width}");
                }
            }
        }
    }

    per_tool! {
        fn crossing_the_switch_width_changes_only_the_layout(case, cx) {
            let (shell, cx) = case.open(cx, 1280.);
            case.scroll_to(&shell, 20, cx);
            let before = case.state(&shell, cx);
            assert!(before.open && before.selected.is_some());
            assert!(before.first_row > 0, "the list is scrolled");
            for width in [case.narrow(), 1280.] {
                resize(cx, width);
                assert_eq!(case.state(&shell, cx), before, "{case:?} at {width}");
                assert!(exists(cx, case.pane()));
                assert_eq!(exists(cx, case.overlay()), width < case.switch());
            }
        }
    }

    per_tool! {
        fn crossing_the_switch_width_settles_in_one_frame(case, cx) {
            let (_shell, cx) = case.open(cx, 1280.);
            let draw = |cx: &mut VisualTestContext| {
                cx.update(|window, cx| {
                    window.render_frame(cx);
                    let at = |id: &'static str| window.try_find(id).map(|e| e.bounds());
                    (
                        at(case.body()),
                        at(case.overlay()),
                        at(case.pane()),
                        at(case.list()),
                    )
                })
            };
            for (width, overlay) in [(case.narrow(), true), (1280., false)] {
                cx.simulate_resize(size(px(width), px(800.)));
                let first = draw(cx);
                assert_eq!(first.1.is_some(), overlay, "{case:?} at {width}, first frame");
                assert_eq!(draw(cx), first, "{case:?} at {width}: a second frame changes nothing");
            }
        }
    }

    per_crossing_tool! {
        fn crossing_the_switch_width_rebuilds_no_chrome(case, cx) {
            let (_shell, cx) = case.open(cx, 1280.);
            let draw = |cx: &mut VisualTestContext| cx.update(|w, cx| w.draw(cx).clear(cx));
            for _ in 0..3 {
                draw(cx);
            }
            let parts = [Some(Counter::TitleBar), Some(Counter::Sidebar), case.toolbar()];
            // Any resize rebuilds what depends on the window's width, so a crossing is compared
            // with a resize of the same count that stays on one side of the switch.
            let mut rebuilt = |widths: [f32; 2]| {
                let before = renders();
                for width in widths {
                    cx.simulate_resize(size(px(width), px(800.)));
                    for _ in 0..3 {
                        draw(cx);
                    }
                }
                let after = renders();
                parts.map(|part| part.map(|p| after[p as usize] - before[p as usize]))
            };
            let plain = rebuilt([1400., 1280.]);
            let crossing = rebuilt([case.narrow(), 1280.]);
            assert_eq!(crossing, plain, "{case:?}: title bar, sidebar and toolbar rebuilds");
        }
    }

    per_tool! {
        fn close_returns_focus_to_the_list(case, cx) {
            let (shell, cx) = case.show(cx, 1280.);
            for width in [case.narrow(), 1280.] {
                resize(cx, width);
                case.open_details(&shell, cx);
                assert!(exists(cx, case.pane()), "{case:?} at {width}");
                // Focus is somewhere else, as when the Close button holds it.
                let elsewhere = shell.read_with(cx, |s, _| s.focus_handle());
                cx.update(|window, cx| window.focus(&elsewhere, cx));
                assert!(!case.list_focused(&shell, cx));
                click(cx, case.close());
                assert!(!exists(cx, case.pane()), "{case:?} at {width}");
                assert!(!exists(cx, case.overlay()));
                assert!(case.list_focused(&shell, cx), "{case:?} at {width}");
                let (list, body) = (bounds_of(cx, case.list()), bounds_of(cx, case.body()));
                assert_eq!((list.left(), list.right()), (body.left(), body.right()));
            }
        }
    }

    per_tool! {
        fn tab_from_the_list_reaches_the_pane_controls(case, cx) {
            let (shell, cx) = case.show(cx, 1280.);
            for width in [case.narrow(), 1280.] {
                resize(cx, width);
                case.open_details(&shell, cx);
                case.focus_list(&shell, cx);
                for id in case.controls() {
                    assert!(case.tab_to(id, 12, cx), "{case:?} at {width}: Tab never reached {id}");
                }
                // Back in the list, the pane is closed for the next width.
                click(cx, case.close());
            }
        }
    }

    per_tool! {
        fn enter_and_space_activate_the_pane_controls(case, cx) {
            let (shell, cx) = case.show(cx, case.narrow());
            for id in case.controls() {
                for key in ["enter", "space"] {
                    case.open_details(&shell, cx);
                    case.focus_list(&shell, cx);
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("untouched".into()));
                    assert!(case.tab_to(id, 12, cx), "{case:?}: Tab never reached {id}");
                    // A key press is a key down and a key up; a control activates on the up.
                    cx.update(|window, cx| window.press(key, cx));
                    cx.run_until_parked();
                    frame(cx);
                    if *id == case.close() {
                        assert!(!exists(cx, case.pane()), "{id} closes the pane on {key}");
                        assert!(case.list_focused(&shell, cx), "{id} on {key} returns focus");
                    } else {
                        let copied = cx.read_from_clipboard().and_then(|c| c.text());
                        assert_ne!(copied.as_deref(), Some("untouched"), "{id} copies on {key}");
                        click(cx, case.close());
                    }
                }
            }
        }
    }

    per_tool! {
        fn tab_never_lands_on_what_the_overlay_covers(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            assert!(exists(cx, case.overlay()));
            let covered = case.covered_handles(&shell, cx);
            case.focus_list(&shell, cx);
            // Forward and back, further than the whole ring of tab stops.
            for key in ["tab", "shift-tab"] {
                for press in 0..60 {
                    cx.simulate_keystrokes(key);
                    cx.run_until_parked();
                    frame(cx);
                    let landed = cx.update(|window, _| {
                        covered.iter().position(|h| h.is_focused(window))
                    });
                    assert_eq!(landed, None, "{case:?}: {key} number {press} landed under the overlay");
                }
            }
        }
    }

    per_tool! {
        fn tab_from_outside_the_list_never_lands_under_the_overlay(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            let covered = case.covered_handles(&shell, cx);
            let root = shell.read_with(cx, |s, _| s.focus_handle());
            let starts = ["window root", "first stop", "last stop", "search"];
            for start in starts {
                for key in ["tab", "shift-tab"] {
                    cx.update(|window, cx| window.focus(&root, cx));
                    match start {
                        "first stop" => cx.simulate_keystrokes("tab"),
                        "last stop" => cx.simulate_keystrokes("shift-tab"),
                        "search" if !matches!(case, Case::Performance) => {
                            press(cx, "cmd-f", "ctrl-f")
                        }
                        // The frames filter is under the overlay.
                        "search" => continue,
                        _ => {}
                    }
                    frame(cx);
                    let mut reached = Vec::new();
                    // Further than the whole ring of tab stops.
                    for press in 0..60 {
                        cx.simulate_keystrokes(key);
                        cx.run_until_parked();
                        frame(cx);
                        let landed = cx.update(|window, _| {
                            covered.iter().position(|h| h.is_focused(window))
                        });
                        assert_eq!(
                            landed, None,
                            "{case:?}: {key} number {press} from {start} landed under the overlay"
                        );
                        reached.extend(case.focused_control(cx));
                    }
                    for id in case.controls() {
                        assert!(reached.contains(id), "{case:?}: {key} from {start} never reached {id}");
                    }
                }
            }
        }
    }

    per_tool! {
        fn closing_the_overlay_or_widening_the_window_restores_the_tab_stops(case, cx) {
            let (shell, cx) = case.show(cx, case.narrow());
            let list = case.list_handle(&shell, cx);
            let root = shell.read_with(cx, |s, _| s.focus_handle());
            let reaches_list = |cx: &mut VisualTestContext| {
                cx.update(|window, cx| window.focus(&root, cx));
                (0..60).any(|_| {
                    cx.simulate_keystrokes("tab");
                    cx.run_until_parked();
                    frame(cx);
                    cx.update(|window, _| list.is_focused(window))
                })
            };
            // The Logs list is never a tab stop, so the closed order is the reference.
            let normally = reaches_list(cx);
            case.open_details(&shell, cx);
            assert!(!reaches_list(cx), "{case:?}: covered while the overlay is open");
            click(cx, case.close());
            assert_eq!(reaches_list(cx), normally, "{case:?}: after closing");
            case.open_details(&shell, cx);
            resize(cx, 1280.);
            assert_eq!(reaches_list(cx), normally, "{case:?}: after widening");
        }
    }

    per_tool! {
        fn escape_with_the_focus_in_the_pane_returns_it_to_the_list(case, cx) {
            let (shell, cx) = case.show(cx, 1280.);
            for width in [case.narrow(), 1280.] {
                resize(cx, width);
                case.open_details(&shell, cx);
                case.focus_list(&shell, cx);
                assert!(case.tab_to(case.close(), 12, cx), "{case:?} at {width}");
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
                frame(cx);
                assert!(!exists(cx, case.pane()), "{case:?} at {width}: Esc closes the pane");
                assert!(case.list_focused(&shell, cx), "{case:?} at {width}: focus is on the list");
            }
        }
    }

    per_tool! {
        fn covered_stops_enter_the_overlay_at_the_correct_end(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            let mut failures = Vec::new();
            let covered_handles = case.covered_handles(&shell, cx);
            for (stop, handle) in covered_handles.iter().enumerate() {
                for (key, expected) in [
                    ("tab", case.controls()[0]),
                    ("shift-tab", case.close()),
                ] {
                    cx.update(|window, cx| window.focus(handle, cx));
                    frame(cx);
                    cx.simulate_keystrokes(key);
                    let actual = case.focused_control(cx);
                    if actual != Some(expected) {
                        let covered = cx.update(|window, _| {
                            covered_handles.iter().position(|h| h.is_focused(window))
                        });
                        failures.push((stop, key, expected, actual, covered));
                    }
                }
            }
            assert!(failures.is_empty(), "{case:?}: (start, key, expected, actual, covered): {failures:?}");
        }
    }

    per_tool! {
        fn escape_works_immediately_after_resizing_with_close_focused(case, cx) {
            let (shell, cx) = case.show(cx, 1280.);
            let mut failures = Vec::new();
            for (from, to) in [(case.narrow(), 1280.), (1280., case.narrow())] {
                resize(cx, from);
                case.open_details(&shell, cx);
                case.focus_list(&shell, cx);
                assert!(case.tab_to(case.close(), 12, cx), "{case:?} at {from}");
                cx.simulate_resize(size(px(to), px(800.)));
                let close_focused = cx.update(|window, cx| {
                    window.render_frame(cx);
                    window.find(case.close()).focused() == Some(true)
                });
                cx.simulate_keystrokes("escape");
                frame(cx);
                let open = exists(cx, case.pane());
                if !close_focused || open {
                    failures.push((from, to, close_focused, open));
                }
                if open {
                    click(cx, case.close());
                }
            }
            assert!(failures.is_empty(), "{case:?}: (from, to, Close focused, open after Esc): {failures:?}");
        }
    }

    per_tool! {
        fn tab_leaves_the_side_by_side_pane_after_an_overlay(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            case.focus_list(&shell, cx);
            assert!(case.tab_to(case.close(), 12, cx));
            resize(cx, 1280.);
            assert!(!exists(cx, case.overlay()));
            case.focus_list(&shell, cx);
            assert!(case.tab_to(case.close(), 12, cx));
            cx.simulate_keystrokes("tab");
            assert_eq!(case.focused_control(cx), None, "{case:?}: Tab still traps focus");
        }
    }

    per_tool! {
        fn resizing_an_open_pane_preserves_search_and_palette_focus(case, cx) {
            let (shell, cx) = case.open(cx, 1280.);
            let focused = |cx: &mut VisualTestContext| {
                cx.update(|window, cx| window.focused(cx).expect("a focused element"))
            };
            match case {
                Case::Performance => click(cx, "frames-filter"),
                _ => press(cx, "cmd-f", "ctrl-f"),
            }
            frame(cx);
            let search = focused(cx);
            resize(cx, case.narrow());
            assert_eq!(focused(cx), search);
            assert!(exists(cx, case.overlay()));

            case.focus_list(&shell, cx);
            assert!(case.tab_to(case.close(), 12, cx));
            let close = focused(cx);
            press(cx, "cmd-k", "ctrl-k");
            frame(cx);
            let palette = focused(cx);
            assert_ne!(palette, close);
            resize(cx, 1280.);
            assert_eq!(focused(cx), palette);
            assert!(exists(cx, case.pane()));
            assert!(!exists(cx, case.overlay()));
            cx.simulate_keystrokes("escape");
            frame(cx);
            assert_eq!(focused(cx), close, "palette returns focus to Close");
            assert_eq!(case.focused_control(cx), Some(case.close()));
        }
    }

    /// The point over frame `seq`'s bar in the frame chart, for a pointer that has to hover and
    /// click it.
    fn bar_at(cx: &mut VisualTestContext, seq: usize) -> gpui_kit::Point<Pixels> {
        let chart = bounds_of(cx, "frame-chart");
        point(
            chart.origin.x + px(seq as f32 * 6. + 3.),
            chart.origin.y + chart.size.height / 2.,
        )
    }

    /// Hovers a bar and clicks it without moving the pointer.
    fn click_bar(cx: &mut VisualTestContext, seq: usize) {
        let at = bar_at(cx, seq);
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        frame(cx);
    }

    #[gpui_kit::test]
    fn the_chart_tooltip_does_not_show_over_the_overlay(cx: &mut TestAppContext) {
        let case = Case::Performance;
        let (_shell, cx) = case.show(cx, 1280.);
        for width in [1280., case.narrow()] {
            resize(cx, width);
            click_bar(cx, ROW);
            assert!(
                exists(cx, case.pane()),
                "{width}: the click selects the frame"
            );
            let overlay = exists(cx, case.overlay());
            assert_eq!(overlay, width < case.switch());
            // Beside the list the pointer still hovers the bar, so its tooltip stays.
            assert_eq!(
                exists(cx, "frame-tooltip"),
                !overlay,
                "{width}: the tooltip"
            );
            click(cx, case.close());
        }
    }

    #[gpui_kit::test]
    fn closing_while_no_frame_matches_the_filter_keeps_a_working_focus(cx: &mut TestAppContext) {
        let case = Case::Performance;
        let (shell, cx) = case.show(cx, 1280.);
        // The filter matches frame numbers; none of the 40 frames has 999 in it.
        click(cx, "frames-filter");
        cx.simulate_input("999");
        cx.run_until_parked();
        frame(cx);
        assert!(exists(cx, "frames-empty"), "no frame matches the filter");
        for width in [1280., case.narrow()] {
            resize(cx, width);
            click_bar(cx, ROW);
            assert!(
                exists(cx, case.pane()),
                "{width}: the click selects the frame"
            );
            click(cx, case.close());
            assert!(!exists(cx, case.pane()), "{width}");
            assert!(
                Case::focus_is_live(&shell, cx),
                "{width}: Close leaves a focus on screen"
            );
            assert!(case.list_focused(&shell, cx), "{width}: and it is the list");
        }
    }

    #[gpui_kit::test]
    fn escape_while_no_frame_matches_the_filter_keeps_a_working_focus(cx: &mut TestAppContext) {
        let case = Case::Performance;
        let (shell, cx) = case.show(cx, 1280.);
        click(cx, "frames-filter");
        cx.simulate_input("999");
        cx.run_until_parked();
        frame(cx);
        assert!(exists(cx, "frames-empty"), "no frame matches the filter");
        // Esc in the filter hands the focus to the list.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        frame(cx);
        assert!(
            Case::focus_is_live(&shell, cx),
            "Esc in the filter leaves a focus on screen"
        );
        assert!(case.list_focused(&shell, cx), "and it is the list");
        for width in [1280., case.narrow()] {
            resize(cx, width);
            click_bar(cx, ROW);
            assert!(
                exists(cx, case.pane()),
                "{width}: the click selects the frame"
            );
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            frame(cx);
            assert!(!exists(cx, case.pane()), "{width}: Esc clears the frame");
            assert!(
                Case::focus_is_live(&shell, cx),
                "{width}: Esc leaves a focus on screen"
            );
        }
    }

    per_list_tool! {
        fn escape_in_the_overlay_keeps_the_dismissal_order(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            assert!(exists(cx, case.overlay()));
            let selected = case.state(&shell, cx).selected;
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            let state = case.state(&shell, cx);
            assert!(!state.open, "the first Esc closes the pane");
            assert_eq!(state.selected, selected, "and keeps the selection");
            frame(cx);
            assert!(!exists(cx, case.overlay()));
            assert!(case.list_focused(&shell, cx), "focus is on the list afterwards");
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert_eq!(case.state(&shell, cx).selected, None, "the second clears it");
        }
    }

    #[gpui_kit::test]
    fn the_first_escape_over_a_frame_clears_it_and_keeps_the_range(cx: &mut TestAppContext) {
        let case = Case::Performance;
        let (shell, cx) = case.open(cx, case.narrow());
        assert!(exists(cx, case.overlay()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        frame(cx);
        assert_eq!(case.state(&shell, cx).selected, None);
        assert!(shell.read_with(cx, |s, _| s.current().range).is_some());
        assert!(!exists(cx, case.overlay()));
        assert!(
            Case::focus_is_live(&shell, cx),
            "focus is on screen afterwards"
        );
    }

    per_list_tool! {
        fn keys_in_the_overlay_move_the_selection_and_the_pane_follows(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            assert!(exists(cx, case.overlay()));
            let title = |cx: &mut VisualTestContext| {
                let id = match case {
                    Case::Network => "net-details-url",
                    _ => "details-time",
                };
                cx.update(|window, cx| {
                    window.render_frame(cx);
                    window.find(id).label().map(str::to_string)
                })
            };
            let first = title(cx);
            for key in ["down", "j"] {
                let before = case.state(&shell, cx).selected.expect("selected");
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                frame(cx);
                assert_eq!(case.state(&shell, cx).selected, Some(before + 1), "{key}");
                assert!(exists(cx, case.overlay()), "the pane stays open");
            }
            assert_ne!(title(cx), first, "the pane shows the new selection");
        }
    }

    per_list_tool! {
        fn a_single_click_does_not_open_the_overlay(case, cx) {
            let (shell, cx) = case.show(cx, case.narrow());
            match case {
                Case::Network => click(cx, ("row", ROW)),
                _ => click(cx, format!("log-row-{ROW}")),
            }
            let state = case.state(&shell, cx);
            assert_eq!(state.selected, Some(ROW as u32));
            assert!(!state.open);
            assert!(!exists(cx, case.overlay()) && !exists(cx, case.pane()));
        }
    }

    per_list_tool! {
        fn the_overlay_shows_nothing_without_a_selection(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            assert!(exists(cx, case.overlay()));
            // The selection goes while the details stay open.
            let to = Location {
                page: Page::Tool(match case {
                    Case::Network => Tool::Network,
                    _ => Tool::Logs,
                }),
                selection: None,
                range: None,
            };
            shell.update_in(cx, |s, w, cx| s.navigate(to, w, cx));
            cx.run_until_parked();
            frame(cx);
            let state = case.state(&shell, cx);
            assert!(!state.open && state.selected.is_none(), "{state:?}");
            assert!(!exists(cx, case.overlay()), "no overlay without a selection");
            assert!(!exists(cx, case.pane()), "and no placeholder");
            let (list, body) = (bounds_of(cx, case.list()), bounds_of(cx, case.body()));
            assert_eq!((list.left(), list.right()), (body.left(), body.right()));
            // Widening afterwards does not re-open the closed details.
            resize(cx, 1280.);
            assert!(!exists(cx, case.pane()));
        }
    }

    per_list_tool! {
        fn clicks_and_the_wheel_over_the_overlay_do_not_reach_the_list(case, cx) {
            let (shell, cx) = case.open(cx, case.narrow());
            let overlay = bounds_of(cx, case.overlay());
            let before = case.state(&shell, cx);
            // A point over a list row that the pane hides, away from the pane's own controls.
            let row = match case {
                Case::Network => bounds_of(cx, "net-list"),
                _ => bounds_of(cx, "logs-list"),
            };
            let at = point(overlay.center().x, row.top() + px(70.));
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
            frame(cx);
            assert_eq!(case.state(&shell, cx), before, "a click changes nothing underneath");
            cx.simulate_event(ScrollEvent {
                position: at,
                delta: ScrollDelta::Pixels(point(px(0.), px(-2_000.))),
                modifiers: Modifiers::none(),
                ..Default::default()
            });
            frame(cx);
            assert_eq!(case.state(&shell, cx), before, "the wheel does not scroll the list");
        }
    }

    per_tool! {
        fn the_overlay_fades_in_unless_motion_is_reduced(case, cx) {
            let (shell, cx) = case.show(cx, case.narrow());
            for reduced in [true, false] {
                cx.update(|_, cx| cx.set_reduce_motion(reduced));
                FADE.with(|f| f.set(None));
                case.open_details(&shell, cx);
                let first = FADE.with(|f| f.get()).expect("the overlay was built");
                if reduced {
                    assert_eq!(first, 1., "{case:?} shows no fade");
                } else {
                    assert!(first < 1., "{case:?} starts a fade: {first}");
                }
                // Close, so the next round opens a new overlay.
                click(cx, case.close());
            }
        }
    }

    per_tool! {
        fn the_overlay_does_not_fade_again_when_the_selection_changes(case, cx) {
            let (shell, cx) = case.show(cx, case.narrow());
            cx.update(|_, cx| cx.set_reduce_motion(false));
            case.open_details(&shell, cx);
            assert!(FADE.with(|f| f.get()).expect("built") < 1.);
            cx.executor().advance_clock(Duration::from_secs(1));
            frame(cx);
            assert_eq!(FADE.with(|f| f.get()), Some(1.), "the fade finished");
            FADE.with(|f| f.set(None));
            case.select_next(&shell, cx);
            frame(cx);
            assert_ne!(FADE.with(|f| f.get()), Some(0.), "{case:?} replayed the fade");
            assert!(FADE.with(|f| f.get()).is_none_or(|p| p == 1.));
        }
    }

    /// Window widths that show the pane beside the list, the ones the tests drag in.
    fn side_by_side_widths(case: Case) -> Vec<f32> {
        [960., 1100., 1280., 1600., 1800.]
            .into_iter()
            .filter(|w| *w >= case.switch())
            .collect()
    }

    /// The list, the pane and the body, side by side.
    fn split_bounds(case: Case, cx: &mut VisualTestContext) -> [gpui_kit::Bounds<Pixels>; 3] {
        [case.list(), case.pane(), case.body()].map(|id| bounds_of(cx, id))
    }

    /// Drags the divider to window x `to` and checks where it stops: the pane is 280 to 640 wide,
    /// the list keeps its floor, and the pane's left edge is the pointer's position unless a limit
    /// held it back. Returns the pane's left edge.
    fn drag_and_check(case: Case, cx: &mut VisualTestContext, to: Pixels) -> Pixels {
        drag_divider(cx, case.pane(), to);
        frame(cx);
        let [list, pane, body] = split_bounds(case, cx);
        let nearest = (body.left() + case.floor()).max(body.right() - layout::DETAILS_MAX);
        let farthest = body.right() - DETAILS_MIN;
        let expected = to.clamp(nearest, farthest);
        let slack = px(1.);
        assert!(
            (pane.left() - expected).abs() <= slack,
            "{case:?}: dragged to {to:?}, the pane starts at {:?}, not {expected:?}",
            pane.left()
        );
        assert!(
            pane.size.width >= DETAILS_MIN - slack,
            "{case:?}: pane {pane:?}"
        );
        assert!(
            pane.size.width <= layout::DETAILS_MAX + slack,
            "{case:?}: pane {pane:?}"
        );
        assert!(
            list.size.width >= case.floor() - slack,
            "{case:?}: list {list:?} is below its floor"
        );
        pane.left()
    }

    per_tool! {
        fn the_divider_stops_at_its_limits(case, cx) {
            let (_shell, cx) = case.open(cx, side_by_side_widths(case)[0]);
            for width in side_by_side_widths(case) {
                resize(cx, width);
                let far_right = px(width);
                let first = drag_and_check(case, cx, px(0.));
                drag_and_check(case, cx, far_right);
                let again = drag_and_check(case, cx, px(0.));
                assert_eq!(first, again, "{case:?} at {width}: the same drag ends in the same place");
                let further = drag_and_check(case, cx, px(-500.));
                assert_eq!(again, further, "{case:?} at {width}: extra travel changes nothing");
            }
        }
    }

    per_tool! {
        fn the_remembered_width_is_never_inflated(case, cx) {
            let widths: &[f32] = match case {
                Case::Logs => &[1400.],
                _ => &[1400., 1800.],
            };
            for &width in widths {
                let (_shell, cx) = case.open(cx, width);
                drag_and_check(case, cx, px(0.));
                let kept = bounds_of(cx, case.pane()).size.width;
                resize(cx, case.switch());
                let [list, pane, _] = split_bounds(case, cx);
                assert!(pane.size.width >= DETAILS_MIN - px(1.) && pane.size.width <= layout::DETAILS_MAX);
                assert!(list.size.width >= case.floor() - px(1.), "{case:?}: list {list:?}");
                resize(cx, width);
                let back = bounds_of(cx, case.pane()).size.width;
                assert_eq!(back, kept, "{case:?} at {width}: the width the user set comes back");
                // The next case needs a fresh window.
                cx.update(|window, _| window.remove_window());
            }
        }
    }

    per_tool! {
        fn the_pane_keeps_its_width_across_the_switch(case, cx) {
            let (_shell, cx) = case.open(cx, 1400.);
            let body = bounds_of(cx, case.body());
            drag_divider(cx, case.pane(), body.right() - px(500.));
            frame(cx);
            let set = bounds_of(cx, case.pane()).size.width;
            assert!((set - px(500.)).abs() <= px(1.), "{case:?}: the drag set {set:?}");
            resize(cx, 1800.);
            assert_eq!(bounds_of(cx, case.pane()).size.width, set, "{case:?} after growing");
            resize(cx, case.narrow());
            assert!(exists(cx, case.overlay()));
            resize(cx, 1400.);
            assert!(!exists(cx, case.overlay()));
            assert_eq!(bounds_of(cx, case.pane()).size.width, set, "{case:?}");
        }
    }

    per_tool! {
        fn nothing_is_off_screen_after_drags_and_resizes(case, cx) {
            let (_shell, cx) = case.open(cx, 1400.);
            let on_screen = |cx: &mut VisualTestContext, step: &str| {
                let viewport = viewport_width(cx);
                let pane = bounds_of(cx, case.pane());
                for id in [case.pane(), case.list(), case.close()] {
                    let right = bounds_of(cx, id).right();
                    assert!(right <= viewport, "{case:?} after {step}: {id} ends at {right:?}");
                }
                let close = bounds_of(cx, case.close()).right();
                assert!(
                    close <= pane.right(),
                    "{case:?} after {step}: Close ends at {close:?}, past the pane's {:?}",
                    pane.right()
                );
            };
            drag_and_check(case, cx, px(0.));
            on_screen(cx, "a far-left drag");
            resize(cx, case.switch());
            on_screen(cx, "shrinking to the switch width");
            resize(cx, case.narrow());
            on_screen(cx, "the overlay");
            resize(cx, 1800.);
            on_screen(cx, "growing");
            drag_and_check(case, cx, px(1800.));
            on_screen(cx, "a far-right drag");
            resize(cx, case.switch());
            on_screen(cx, "shrinking again");
        }
    }

    #[gpui_kit::test]
    fn the_frames_table_shows_every_column_at_its_floor(cx: &mut TestAppContext) {
        let case = Case::Performance;
        let (shell, cx) = case.open(cx, case.switch());
        let [list, pane, _] = split_bounds(case, cx);
        assert_eq!(pane.size.width, DETAILS_MIN);
        assert_eq!(list.size.width, FRAMES_LIST_MIN);
        let last = cx.update(|window, _| window.find(("col-header", 8usize)).bounds());
        assert!(
            last.right() <= list.right(),
            "the last column ends at {:?}, past the table's {:?}",
            last.right(),
            list.right()
        );
        let sideways = shell.read_with(cx, |s, cx| {
            s.performance_view()
                .read(cx)
                .list()
                .read(cx)
                .sideways_scroll_max(cx)
        });
        assert_eq!(sideways, px(0.), "the table still scrolls sideways");
    }

    /// A split with plain content, to read the width it stores.
    struct Harness {
        split: DetailsSplit,
        focus: FocusHandle,
    }

    impl gpui_kit::Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let pane = div()
                .id("harness-pane")
                .test_support()
                .size_full()
                .into_any_element();
            let list = div().size_full().into_any_element();
            self.split.render(list, &self.focus, Some(pane), window, cx)
        }
    }

    #[gpui_kit::test]
    fn the_stored_pane_width_stays_within_its_limits(cx: &mut TestAppContext) {
        crate::test_support::init(cx);
        let ids = SplitIds {
            split: "h-split",
            body: "h-body",
            overlay: "h-overlay",
        };
        let (view, cx) = cx.add_window_view(|window, cx| Harness {
            split: DetailsSplit::new(ids, NET_LIST_MIN, window, cx),
            focus: cx.focus_handle(),
        });
        cx.simulate_resize(size(px(1800.), px(800.)));
        let stored = |cx: &mut VisualTestContext| {
            let state = view.read_with(cx, |v, _| v.split.state.clone());
            state.read_with(cx, |s, _| s.sizes()[1])
        };
        frame(cx);
        for to in [px(0.), px(1800.), px(0.), px(-500.)] {
            drag_divider(cx, "harness-pane", to);
            frame(cx);
            let width = stored(cx);
            assert!(
                (DETAILS_MIN..=layout::DETAILS_MAX).contains(&width),
                "dragged to {to:?}, the stored pane width is {width:?}"
            );
        }
        resize(cx, 1000.);
        drag_divider(cx, "harness-pane", px(0.));
        frame(cx);
        let width = stored(cx);
        assert!(
            (DETAILS_MIN..=px(1000.) - NET_LIST_MIN).contains(&width),
            "the stored pane width is {width:?} in a 1000 px window"
        );
    }

    per_tool! {
        fn the_covered_list_keeps_its_height_under_the_overlay(case, cx) {
            let (shell, cx) = case.show(cx, 1280.);
            resize(cx, case.narrow());
            let before = bounds_of(cx, case.list()).size.height;
            case.open_details(&shell, cx);
            assert!(exists(cx, case.overlay()));
            let during = bounds_of(cx, case.list()).size.height;
            assert_eq!(before, during, "{case:?}: covered list keeps its height");
            if matches!(case, Case::Performance) {
                // Performance clears its selection when the pane closes and does not step through
                // rows with arrow keys while the overlay is open.
                return;
            }
            let visible_window = |cx: &mut VisualTestContext| {
                shell.read_with(cx, |s, cx| match case {
                    Case::Network => {
                        let v = s.network_view().read(cx);
                        (
                            v.selected(),
                            v.visible_end(cx).saturating_sub(v.visible_rows(cx)),
                            v.visible_end(cx),
                        )
                    }
                    Case::Logs => {
                        let v = s.logs_view().read(cx);
                        (v.selected(), v.rendered().start, v.rendered().end)
                    }
                    Case::Performance => unreachable!(),
                })
            };
            for _ in 0..15 {
                case.select_next(&shell, cx);
            }
            let (sel, first, end) = visible_window(cx);
            let sel = sel.unwrap() as usize;
            assert!(
                sel >= first && sel < end,
                "{case:?}: selected row {sel} stays in view ({first}..{end}) under the overlay"
            );
            click(cx, case.close());
            let (sel, first, end) = visible_window(cx);
            let sel = sel.unwrap() as usize;
            assert!(
                sel >= first && sel < end,
                "{case:?}: selected row {sel} stays in view ({first}..{end}) after closing"
            );
        }
    }

    per_list_tool! {
        fn back_to_placeholder_moves_focus_from_a_header_button(case, cx) {
            let (shell, cx) = case.open(cx, 1280.);
            assert!(case.tab_to(case.close(), 20, cx));
            press(cx, "cmd-[", "ctrl-[");
            frame(cx);
            let state = case.state(&shell, cx);
            assert!(state.selected.is_none(), "{case:?}: went back to no selection");
            assert!(state.open, "{case:?}: placeholder stays open side by side");
            assert!(!exists(cx, case.close()), "{case:?}: header buttons are not drawn");
            assert!(Case::focus_is_live(&shell, cx), "{case:?}: focus is on screen");
            assert!(case.list_focused(&shell, cx), "{case:?}: focus moved to the list");
        }
    }

    #[gpui_kit::test]
    fn back_to_an_empty_network_list_keeps_a_working_focus(cx: &mut TestAppContext) {
        let case = Case::Network;
        let (shell, cx) = case.show(cx, 1280.);
        let far = Location {
            page: Page::Tool(Tool::Network),
            selection: None,
            range: Some(TimeRange::new(
                SessionTime(900_000_000 * MS),
                SessionTime(900_001_000 * MS),
            )),
        };
        shell.update_in(cx, |s, w, cx| s.navigate(far, w, cx));
        cx.run_until_parked();
        frame(cx);
        assert!(exists(cx, "net-empty"));
        let id = shell.read_with(cx, |s, cx| {
            s.session().read(cx).snapshot().net.request(ROW).id
        });
        let to = Location {
            page: Page::Tool(Tool::Network),
            selection: Some(Selection::Request(id)),
            range: None,
        };
        shell.update_in(cx, |s, w, cx| s.navigate(to, w, cx));
        cx.run_until_parked();
        frame(cx);
        case.focus_list(&shell, cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        frame(cx);
        assert!(exists(cx, case.pane()));
        assert!(case.tab_to(case.close(), 20, cx));
        for _ in 0..3 {
            if !exists(cx, "net-empty") {
                press(cx, "cmd-[", "ctrl-[");
                frame(cx);
            }
        }
        assert!(exists(cx, "net-empty"), "back at the empty range");
        assert!(Case::focus_is_live(&shell, cx), "focus is on screen");
        assert!(case.list_focused(&shell, cx), "focus is on the empty list");
    }

    per_list_tool! {
        fn filtering_to_an_empty_list_from_the_pane_keeps_a_working_focus(case, cx) {
            let (shell, cx) = case.open(cx, 1280.);
            assert!(case.tab_to(case.close(), 20, cx));
            match case {
                Case::Network => {
                    let view = shell.read_with(cx, |s, _| s.network_view().clone());
                    view.update_in(cx, |v, w, cx| v.set_filter_text("no-such-match", w, cx));
                }
                Case::Logs => {
                    let view = shell.read_with(cx, |s, _| s.logs_view().clone());
                    view.update_in(cx, |v, w, cx| v.set_search("no-such-match", false, w, cx));
                }
                Case::Performance => unreachable!(),
            }
            cx.run_until_parked();
            frame(cx);
            let empty_id = match case {
                Case::Network => "net-empty",
                Case::Logs => "logs-clear-filters",
                Case::Performance => unreachable!(),
            };
            assert!(exists(cx, empty_id), "{case:?}: empty state is shown");
            assert!(Case::focus_is_live(&shell, cx), "{case:?}: focus is on screen");
            assert!(case.list_focused(&shell, cx), "{case:?}: focus is on the empty list");
        }
    }

    per_list_tool! {
        fn losing_selection_under_the_overlay_closes_details_and_keeps_filter_focus(case, cx) {
            let (shell, cx) = case.show(cx, 1280.);
            resize(cx, case.narrow());
            case.open_details(&shell, cx);
            assert!(exists(cx, case.overlay()));
            press(cx, "cmd-f", "ctrl-f");
            frame(cx);
            let filter_focused = |cx: &mut VisualTestContext| match case {
                Case::Network => {
                    let view = shell.read_with(cx, |s, _| s.network_view().clone());
                    cx.update(|w, cx| view.read(cx).filter_focused(w, cx))
                }
                Case::Logs => {
                    let view = shell.read_with(cx, |s, _| s.logs_view().clone());
                    cx.update(|w, cx| view.read(cx).search_focused(w, cx))
                }
                Case::Performance => unreachable!(),
            };
            assert!(filter_focused(cx), "{case:?}: filter input has the focus");
            let query = match case {
                Case::Network => "item/1",
                Case::Logs => "1000",
                Case::Performance => unreachable!(),
            };
            cx.simulate_input(query);
            cx.run_until_parked();
            frame(cx);
            let state = case.state(&shell, cx);
            assert!(state.selected.is_none(), "{case:?}: filter dropped the selection");
            assert!(!state.open, "{case:?}: details closed in the overlay layout");
            assert!(!exists(cx, case.overlay()), "{case:?}: overlay is gone");
            assert!(filter_focused(cx), "{case:?}: filter input kept its focus");
            match case {
                Case::Network => click(cx, ("row", 1usize)),
                Case::Logs => click(cx, "log-row-1"),
                Case::Performance => unreachable!(),
            }
            assert!(!exists(cx, case.overlay()), "{case:?}: one click only selects");
        }
    }

    per_list_tool! {
        fn narrowing_a_placeholder_pane_closes_details(case, cx) {
            let (shell, cx) = case.open(cx, 1280.);
            press(cx, "cmd-[", "ctrl-[");
            frame(cx);
            let side = case.state(&shell, cx);
            assert!(side.selected.is_none(), "{case:?}: selection cleared");
            assert!(side.open, "{case:?}: placeholder stays open side by side");
            assert!(exists(cx, case.pane()), "{case:?}: placeholder is drawn side by side");
            resize(cx, case.narrow());
            let narrow = case.state(&shell, cx);
            assert!(!narrow.open, "{case:?}: narrowing closes the hidden details");
            assert!(!exists(cx, case.overlay()), "{case:?}: overlay is not drawn");
            match case {
                Case::Network => click(cx, ("row", 1usize)),
                Case::Logs => click(cx, "log-row-1"),
                Case::Performance => unreachable!(),
            }
            assert!(!exists(cx, case.overlay()), "{case:?}: one click only selects");
        }
    }

    per_tool! {
        fn resizing_while_the_palette_is_open_keeps_a_working_focus(case, cx) {
            for (from, to) in [(1280., case.narrow()), (case.narrow(), 1280.)] {
                let (shell, cx) = case.open(cx, from);
                let at = bounds_of(cx, case.pane());
                cx.simulate_click(
                    point(at.center().x, at.bottom() - px(20.)),
                    Modifiers::none(),
                );
                cx.run_until_parked();
                frame(cx);
                assert!(
                    !case.list_focused(&shell, cx),
                    "{case:?} ({from} -> {to}): the pane took the focus"
                );
                press(cx, "cmd-k", "ctrl-k");
                frame(cx);
                resize(cx, to);
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
                frame(cx);
                assert!(
                    Case::focus_is_live(&shell, cx),
                    "{case:?} ({from} -> {to}): focus is on screen"
                );
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
                frame(cx);
                assert!(
                    !exists(cx, case.pane()),
                    "{case:?} ({from} -> {to}): Esc closed the details pane"
                );
                assert!(
                    case.list_focused(&shell, cx),
                    "{case:?} ({from} -> {to}): focus returned to the list"
                );
                match case {
                    Case::Network | Case::Logs => {
                        let before = case.state(&shell, cx).selected;
                        cx.simulate_keystrokes("j");
                        cx.run_until_parked();
                        frame(cx);
                        assert_ne!(
                            case.state(&shell, cx).selected,
                            before,
                            "{case:?} ({from} -> {to}): j moved the selection"
                        );
                    }
                    Case::Performance => {
                        cx.simulate_keystrokes("down");
                        cx.run_until_parked();
                        frame(cx);
                        let row = shell.read_with(cx, |s, cx| {
                            s.performance_view()
                                .read(cx)
                                .list()
                                .read(cx)
                                .table_selected_row(cx)
                        });
                        assert!(
                            row.is_some(),
                            "Performance ({from} -> {to}): down moved the table selection"
                        );
                    }
                }
                press(cx, "cmd-k", "ctrl-k");
                frame(cx);
                assert!(
                    cx.update(|w, cx| w.has_active_dialog(cx)),
                    "{case:?} ({from} -> {to}): Cmd-K still opens the palette afterwards"
                );
                cx.update(|window, _| window.remove_window());
            }
        }
    }
}
