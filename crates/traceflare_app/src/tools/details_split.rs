//! A list beside a details pane the user can resize, or the pane over the list when the two do
//! not fit. Network, Logs and Performance each own one.
//!
//! The layout is chosen while the view renders, from the window's width minus how much of that
//! width the tool body does not use. That inset is measured at the last prepaint, so a window
//! resize picks the right layout in its first frame instead of one frame later.

use gpui_kit::Animation;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel};
use gpui_kit::{
    AnimationExt as _, AnyElement, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Styled as _, TestSupportExt as _, Window, canvas, div,
};
use std::cell::Cell;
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
    /// Window width minus body width, measured at the last prepaint; `None` before the first.
    inset: Rc<Cell<Option<Pixels>>>,
}

impl DetailsSplit {
    pub fn new<V: 'static>(ids: SplitIds, floor: Pixels, cx: &mut Context<V>) -> Self {
        Self {
            ids,
            floor,
            state: cx.new(|_| ResizableState::default()),
            inset: Rc::new(Cell::new(None)),
        }
    }

    /// The layout this frame uses. A caller asks before it builds a placeholder pane.
    pub fn layout(&self, window: &Window) -> Layout {
        layout_at(self.inset.get(), window.viewport_size().width, self.floor)
    }

    /// `list` alone, beside `pane`, or under `pane`, by [`Self::layout`].
    pub fn render<V: 'static>(
        &self,
        list: AnyElement,
        pane: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let layout = self.layout(window);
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
        match (pane, layout) {
            (None, _) => body.child(list),
            (Some(pane), Layout::SideBySide) => body.child(
                h_resizable(self.ids.split)
                    .with_state(&self.state)
                    .child(resizable_panel().child(list))
                    .child(
                        resizable_panel()
                            .size(layout::DETAILS_WIDTH)
                            .size_range(layout::DETAILS_MIN..layout::DETAILS_MAX)
                            .flex_none()
                            .child(pane),
                    ),
            ),
            (Some(pane), Layout::Overlay) => body.child(list).child(self.overlay(pane)),
        }
        .into_any_element()
    }

    /// `pane` over the whole body. It fades in once, when it appears; a selection change inside
    /// an open overlay keeps the same animation and does not replay it.
    fn overlay(&self, pane: AnyElement) -> impl IntoElement {
        let [x1, y1, x2, y2] = motion::EASE_OUT;
        div()
            .id(self.ids.overlay)
            .test_support()
            .absolute()
            .inset_0()
            // Clicks, hover and the wheel stop here instead of reaching the list underneath.
            .occlude()
            .child(pane)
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
        bounds_of, exists, frame_at, log_at, open_shell_snapshot, press, request, snapshot,
    };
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
        /// The first row on screen (Network and Logs).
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
                Case::Performance => {}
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
                    let selected = s.performance_view().read(cx).selection();
                    State {
                        open: selected.is_some(),
                        selected: selected.map(|id| id.seq as u32),
                        first_row: 0,
                    }
                }),
            }
        }

        fn list_focused(
            self,
            shell: &gpui_kit::Entity<MainWindow>,
            cx: &mut VisualTestContext,
        ) -> bool {
            let handle = shell.read_with(cx, |s, cx| match self {
                Case::Network => s.network_view().read(cx).focus_handle(cx),
                Case::Logs => s.logs_view().read(cx).focus_handle(),
                Case::Performance => s
                    .performance_view()
                    .read(cx)
                    .list()
                    .read(cx)
                    .focus_handle(cx),
            });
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
        assert_eq!(window(FRAMES_LIST_MIN), 1029.);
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
            if !matches!(case, Case::Performance) {
                assert!(before.first_row > 0, "the list is scrolled");
            }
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
            assert!(state.open && state.selected.is_none(), "{state:?}");
            assert!(!exists(cx, case.overlay()), "no overlay without a selection");
            assert!(!exists(cx, case.pane()), "and no placeholder");
            let (list, body) = (bounds_of(cx, case.list()), bounds_of(cx, case.body()));
            assert_eq!((list.left(), list.right()), (body.left(), body.right()));
            // Side by side the placeholder stays.
            resize(cx, 1280.);
            assert!(exists(cx, case.pane()));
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
}
