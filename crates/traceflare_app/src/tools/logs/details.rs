//! The Logs details pane: a fixed row with Copy and Copy as JSON, and under it collapsible
//! sections for a record's metadata, its Flutter error and its full message.

use super::model::{line_at, line_starts, shown_highlights};
use super::view::{LogsView, format_time, level_color};
use crate::nav::{Location, Page, Selection, Tool};
use crate::tools::OpenLocation;
use crate::tools::details_scroll::{ScrollIds, ScrollState, Section, details_scroll};
use crate::tools::related::{Kind, RelatedState, RelatedView, link, status_label};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    TestSupportExt as _, Window, div, relative,
};
use serde::Serialize;
use std::ops::Range;
use std::sync::Arc;
use traceflare_store::logs::{ErrorDetail, LogRow};
use traceflare_store::time::EntryId;
use traceflare_ui::theme::TokensExt as _;
use traceflare_ui::tokens::{Palette, alpha, font, layout, row, space};

/// A record across sessions: run ids restart at 1 in every session, so an id alone is not unique.
pub(super) type RecordKey = (u64, EntryId);

/// The details pane's scroll area and per-record caches.
pub(super) struct DetailsState {
    /// The record the line index is for, and where each of its lines starts.
    lines: Option<(RecordKey, Arc<Vec<u32>>)>,
    /// The sections' scroll area, with the sections the user collapsed.
    scroll: ScrollState,
    /// The frame and requests around the selected record, computed off the UI thread.
    pub(super) related: RelatedState,
}

impl Default for DetailsState {
    fn default() -> Self {
        Self {
            lines: None,
            scroll: ScrollState::new(ScrollIds {
                scroll: "logs-details-scroll",
                section: "logs-section",
                heading: "details-section",
                pinned: "logs-pinned",
            }),
            related: RelatedState::default(),
        }
    }
}

impl DetailsState {
    pub(super) fn reset(&mut self) {
        self.lines = None;
        self.related.clear();
    }

    #[cfg(test)]
    pub(super) fn line_count(&self) -> usize {
        self.lines.as_ref().map_or(0, |(_, l)| l.len())
    }
}

/// The record as the "Copy as JSON" button writes it.
#[derive(Serialize)]
struct JsonRecord<'a> {
    time: String,
    level: &'a str,
    source: &'a str,
    logger: &'a str,
    run: u32,
    message: &'a str,
}

/// `{"time":"0:12.345","level":"Error","source":"Flutter error","logger":"","run":1,"message":"…"}`
pub(super) fn record_json(rec: &LogRow<'_>) -> String {
    serde_json::to_string(&JsonRecord {
        time: format_time(rec.time),
        level: rec.level.label(),
        source: rec.source.label(),
        logger: rec.logger,
        run: rec.id.run.0,
        message: rec.text,
    })
    .expect("a record of plain strings serializes")
}

impl LogsView {
    #[cfg(test)]
    pub(crate) fn related_runs(&self) -> usize {
        self.details.related.runs()
    }

    /// Starts (or skips) the correlation for the selected record while the pane is open.
    pub(super) fn sync_related(&mut self, cx: &mut Context<Self>) {
        let target = self
            .selected
            .filter(|_| self.details_open)
            .and_then(|seq| Some((self.snap.logs.get_row(seq as usize)?.id, seq as usize)));
        let Some(target) = target else {
            self.details.related.clear();
            return;
        };
        let snap = self.snap.clone();
        self.details.related.sync(
            cx,
            |v| &mut v.details.related,
            |v, cx| v.sync_related(cx),
            snap,
            target,
            Kind::Log,
        );
    }

    /// Asks the shell to open `selection` in `tool`, keeping the range, with a Back step.
    pub(super) fn open_related(
        &mut self,
        tool: Tool,
        selection: Selection,
        cx: &mut Context<Self>,
    ) {
        cx.emit(OpenLocation(Location {
            page: Page::Tool(tool),
            selection: Some(selection),
            range: self.filter.range,
        }));
    }

    fn render_related(&self, view: &RelatedView, cx: &mut Context<Self>) -> AnyElement {
        let t = *cx.tokens();
        let mut block = div()
            .id("logs-related")
            .test_support()
            .flex()
            .flex_col()
            .gap(space::S2);
        match view.frame {
            Some(f) => {
                let id = f.id;
                block = block.child(
                    link(
                        "logs-related-frame".into(),
                        format!("Frame #{} \u{b7} {}", f.number, status_label(f.status)),
                        &t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_related(Tool::Performance, Selection::Frame(id), cx)
                    })),
                );
            }
            None => {
                block = block.child(
                    div()
                        .id("logs-related-empty")
                        .test_support()
                        .aria_label("No frame at this moment.")
                        .text_color(Hsla::from(t.text_muted))
                        .child("No frame at this moment."),
                );
            }
        }
        if !view.requests.is_empty() {
            block = block.child(
                div()
                    .id("logs-related-requests-heading")
                    .test_support()
                    .aria_label("Requests in flight")
                    .text_size(font::LABEL)
                    .font_weight(font::SEMIBOLD)
                    .text_color(Hsla::from(t.text_muted))
                    .child("Requests in flight"),
            );
            for (i, r) in view.requests.iter().enumerate() {
                let id = r.id;
                block = block.child(
                    link(
                        format!("logs-related-request-{i}").into(),
                        r.text.clone(),
                        &t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_related(Tool::Network, Selection::Request(id), cx)
                    })),
                );
            }
        }
        block.into_any_element()
    }

    pub(super) fn copy_text(&self, seq: u32, cx: &mut Context<Self>) {
        let Some(rec) = self.snap.logs.get_row(seq as usize) else {
            return;
        };
        let text = rec.text.to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    pub(super) fn copy_json(&self, seq: u32, cx: &mut Context<Self>) {
        let Some(rec) = self.snap.logs.get_row(seq as usize) else {
            return;
        };
        let json = record_json(&rec);
        cx.write_to_clipboard(ClipboardItem::new_string(json));
    }

    /// The text of `text` with the current search's matches highlighted.
    pub(super) fn highlighted(
        &self,
        text: String,
        ranges: Vec<Range<usize>>,
        bg: Hsla,
    ) -> AnyElement {
        if ranges.is_empty() {
            return text.into_any_element();
        }
        StyledText::new(text)
            .with_highlights(ranges.into_iter().map(|r| {
                (
                    r,
                    HighlightStyle {
                        background_color: Some(bg),
                        ..HighlightStyle::default()
                    },
                )
            }))
            .into_any_element()
    }

    pub(super) fn render_details(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *cx.tokens();
        let shell = div()
            .id("logs-details")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .border_l(layout::BORDER)
            .border_color(Hsla::from(t.border))
            .bg(Hsla::from(t.surface))
            .text_size(font::BODY)
            .text_color(Hsla::from(t.text))
            // A click would focus the pane; the list keeps the keys instead.
            .on_any_mouse_down(|_, window, _| window.prevent_default());
        let snap = self.snap.clone();
        let rec = self
            .selected
            .and_then(|seq| snap.logs.get_row(seq as usize));
        let (Some(seq), Some(rec)) = (self.selected, rec) else {
            return shell
                .p(space::S12)
                .child(
                    div()
                        .text_color(Hsla::from(t.text_muted))
                        .child("Select a log line to see its details."),
                )
                .into_any_element();
        };
        let key = (snap.session, rec.id);
        if self.details.lines.as_ref().map(|l| l.0) != Some(key) {
            self.details.lines = Some((key, Arc::new(line_starts(rec.text))));
            self.details.scroll.reset();
        }
        let line_count = self.details.lines.as_ref().map_or(0, |(_, l)| l.len());

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(space::S4)
            .p(space::S12)
            .border_b(layout::BORDER)
            .border_color(Hsla::from(t.border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .font_weight(font::SEMIBOLD)
                    .child("Details"),
            )
            .child(
                self.split
                    .header_button("logs-copy-text", cx)
                    .label("Copy")
                    .compact()
                    .on_click(cx.listener(move |this, _, _, cx| this.copy_text(seq, cx))),
            )
            .child(
                self.split
                    .header_button("logs-copy-json", cx)
                    .label("Copy as JSON")
                    .compact()
                    .on_click(cx.listener(move |this, _, _, cx| this.copy_json(seq, cx))),
            )
            .child(
                self.split
                    .header_button("logs-details-close", cx)
                    .label("Close")
                    .compact()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_details(cx);
                        // The button is leaving the tree, so focus goes back to the list.
                        window.focus(&this.focus_handle(), cx);
                    })),
            );

        let overview = overview_body(&rec, &t);
        let id = rec.id;
        let mut sections: Vec<Section<Self>> = vec![
            Section::new("overview", "Overview", move |_, _| overview),
            // Filled in once the background job has run.
            Section::new("related", "Related", move |this: &mut Self, cx| match this
                .details
                .related
                .view(this.snap.session, id)
            {
                Some(view) => this.render_related(&view, cx),
                None => div().into_any_element(),
            }),
        ];
        if let Some(err) = rec.error {
            let summary = SharedString::from(err.summary.clone());
            let summary = div()
                .id("details-summary")
                .test_support()
                .aria_label(summary.clone())
                .child(summary)
                .into_any_element();
            sections.push(Section::new("summary", "Summary", move |_, _| summary));
            if err.widget.is_some() || err.location.is_some() {
                let widget = widget_body(err, &t);
                sections.push(Section::new("widget", "Caused by widget", move |_, _| {
                    widget
                }));
            }
            let frames = err.stack.len();
            if frames > 0 {
                sections.push(Section::new(
                    "stack",
                    "Stack trace",
                    move |this: &mut Self, cx| {
                        let rows = cx.processor(|this, range: Range<usize>, _w, cx| {
                            this.render_stack_rows(range, cx)
                        });
                        this.details
                            .scroll
                            .lines("logs-details-stack", "stack", frames, rows)
                            .into_any_element()
                    },
                ));
            }
        }
        sections.push(Section::new(
            "message",
            "Message",
            move |this: &mut Self, cx| {
                let rows = cx.processor(|this, range: Range<usize>, _w, cx| {
                    this.render_detail_lines(range, cx)
                });
                this.details
                    .scroll
                    .lines("logs-details-lines", "message", line_count, rows)
                    .into_any_element()
            },
        ));
        let scroll = details_scroll(
            self,
            |this| &mut this.details.scroll,
            |this| &this.split,
            sections,
            window,
            cx,
        );
        shell.child(header).child(scroll).into_any_element()
    }

    fn mono_row() -> gpui_kit::Div {
        div()
            .flex_none()
            .w_full()
            .h(row::LOG)
            .font_family(font::MONO)
            .text_size(font::DENSE)
            .line_height(relative(font::LINE_HEIGHT_LOG))
            .whitespace_nowrap()
    }

    /// Lines `range` of the selected record's message. Only the lines on screen are built.
    fn render_detail_lines(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.tokens();
        let Some(seq) = self.selected else {
            return Vec::new();
        };
        let Some(rec) = self.snap.logs.get_row(seq as usize) else {
            return Vec::new();
        };
        // The index belongs to one record; for any other it would cut inside the wrong text.
        let Some((id, starts)) = self.details.lines.clone() else {
            return Vec::new();
        };
        if id != (self.snap.session, rec.id) {
            return Vec::new();
        }
        let bg = t.accent.with_alpha(alpha::SELECTION);
        range
            .map(|i| {
                let (line, cut) = line_at(rec.text, &starts, i);
                let ranges = self
                    .matcher
                    .as_ref()
                    .map(|m| m.ranges(line))
                    .unwrap_or_default();
                let mut shown = line.to_string();
                if cut {
                    shown.push('\u{2026}');
                }
                let label = SharedString::from(line.to_string());
                Self::mono_row()
                    .id(SharedString::from(format!("details-line-{i}")))
                    .test_support()
                    .aria_label(label)
                    .truncate()
                    .child(self.highlighted(shown, ranges, bg))
                    .into_any_element()
            })
            .collect()
    }

    fn render_stack_rows(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.tokens();
        let Some(seq) = self.selected else {
            return Vec::new();
        };
        let Some(err) = self.snap.logs.get_row(seq as usize).and_then(|r| r.error) else {
            return Vec::new();
        };
        range
            .filter_map(|i| {
                let frame = err.stack.get(i)?;
                let (shown, _) = super::model::display_line(frame);
                Some(
                    Self::mono_row()
                        .id(SharedString::from(format!("details-stack-{i}")))
                        .test_support()
                        .aria_label(SharedString::from(frame.clone()))
                        .truncate()
                        .text_color(Hsla::from(t.text_muted))
                        .child(shown.to_string())
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// Match ranges of the current text filter inside `text` (empty without one).
    pub(super) fn matcher_ranges(&self, text: &str) -> Vec<Range<usize>> {
        self.matcher
            .as_ref()
            .map(|m| shown_highlights(text, m))
            .unwrap_or_default()
    }
}

fn overview_body(rec: &LogRow<'_>, t: &Palette) -> AnyElement {
    let meta = |id: &'static str, key: &'static str, value: String, colour: Hsla| {
        div()
            .flex()
            .gap(space::S8)
            .child(
                div()
                    .flex_none()
                    .w(table_key_width())
                    .text_color(Hsla::from(t.text_muted))
                    .child(key),
            )
            .child(
                div()
                    .id(id)
                    .test_support()
                    .aria_label(SharedString::from(value.clone()))
                    .min_w_0()
                    .text_color(colour)
                    .child(value),
            )
    };
    let text = Hsla::from(t.text);
    let logger = if rec.logger.is_empty() {
        "\u{2014}"
    } else {
        rec.logger
    };
    div()
        .flex()
        .flex_col()
        .gap(space::S2)
        .child(meta("details-time", "Time", format_time(rec.time), text))
        .child(meta(
            "details-level",
            "Level",
            rec.level.label().to_string(),
            level_color(rec.level, t),
        ))
        .child(meta(
            "details-source",
            "Source",
            rec.source.label().to_string(),
            text,
        ))
        .child(meta("details-logger", "Logger", logger.to_string(), text))
        .child(meta(
            "details-run",
            "Run",
            format!("Run {}", rec.id.run.0),
            text,
        ))
        .children(rec.clamped.then(|| {
            div()
                .id("details-clamped")
                .test_support()
                .aria_label("Before TraceFlare connected")
                .text_size(font::LABEL)
                .text_color(Hsla::from(t.text_muted))
                .child("Before TraceFlare connected")
        }))
        .into_any_element()
}

fn widget_body(err: &ErrorDetail, t: &Palette) -> AnyElement {
    let mono = |id: &'static str, text: &str, colour: Hsla| {
        div()
            .id(id)
            .test_support()
            .aria_label(SharedString::from(text.to_string()))
            .font_family(font::MONO)
            .text_size(font::DENSE)
            .text_color(colour)
            .child(text.to_string())
    };
    let widget = err.widget.as_deref();
    let location = err.location.as_deref();
    div()
        .flex()
        .flex_col()
        .gap(space::S8)
        .children(widget.map(|w| mono("details-widget", w, Hsla::from(t.text))))
        .children(location.map(|l| mono("details-location", l, Hsla::from(t.text_muted))))
        .into_any_element()
}

fn table_key_width() -> gpui_kit::Pixels {
    traceflare_ui::tokens::table::COL_LEVEL + space::S8
}

#[cfg(test)]
mod tests {
    use super::*;
    use traceflare_store::logs::{LogInput, LogLevel, LogSource};
    use traceflare_store::time::SessionTime;

    #[test]
    fn json_has_the_documented_shape_and_escapes() {
        let (mut w, run) = crate::test_support::writer();
        w.push_log(LogInput {
            run,
            time: SessionTime(12_345_000_000),
            clamped: false,
            level: LogLevel::Error,
            source: LogSource::FlutterError,
            logger: String::new(),
            text: "bad \"thing\"\nline two".to_string(),
            error: None,
        });
        let snap = w.publish();
        let json = record_json(&snap.logs.row(0));
        assert_eq!(
            json,
            r#"{"time":"0:12.345","level":"Error","source":"Flutter error","logger":"","run":1,"message":"bad \"thing\"\nline two"}"#
        );
    }
}
