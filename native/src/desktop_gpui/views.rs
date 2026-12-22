use super::{
    theme::Palette, AccountConfirm, Export, FieldId, Page, ZagSipApp, DIALPAD_KEYS, DIRECTION_FILTERS,
};
use gpui::{
    canvas, div, prelude::*, px, rgb, rgb_to_hsla, rgba, size, Bounds, Context, Div, FontWeight,
    HighlightStyle, InteractiveText, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, Pixels, Point, SharedString, Stateful, StyledText, TextLayout, Window,
};
use zagsip_core::{account::Header, desktop_view::Rows, runtime::Command};

impl ZagSipApp {
    fn pcap_button(
        &self,
        id: impl Into<SharedString>,
        call_id: Option<String>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id.into())
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(7.0))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .cursor_pointer()
            .hover(|s| s.bg(p.surface_hover))
            .text_xs()
            .text_color(p.text_secondary)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation(); // A history row also has a redial action.
                let export = call_id.clone().map_or(Export::SessionPcap, Export::CallPcap);
                this.export_data(export, cx);
            }))
            .child("Export PCAP")
    }

    fn text_field(
        &self,
        id: impl Into<SharedString>,
        field: FieldId,
        placeholder: &'static str,
        secret: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.active_field == Some(field);
        let raw = self.field_value(field);
        let empty = raw.is_empty();
        let display = if empty && !focused {
            placeholder.to_string()
        } else if empty {
            " ".to_string()
        } else if secret {
            "•".repeat(raw.chars().count())
        } else {
            raw.to_string()
        };

        let container = div()
            .id(id.into())
            .flex_1()
            .min_w_0()
            .px(px(11.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .bg(p.surface_alt)
            .border_1()
            .border_color(if focused { p.accent } else { p.border })
            .text_xs()
            .text_color(if empty && !focused {
                p.text_muted
            } else {
                p.text
            });
        self.selectable(container, field, display, None, p, cx)
    }

    fn selectable(
        &self,
        container: Stateful<Div>,
        field: FieldId,
        display: String,
        log_id: Option<String>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.active_field == Some(field);
        let mut range = self.selection.range(self.field_value(field));
        if field.is_secret() {
            let password = self.field_value(field);
            let masked = |i| password[..i].chars().count() * '•'.len_utf8();
            range = masked(range.start)..masked(range.end);
        }
        let mut text = StyledText::new(display);
        if focused && !range.is_empty() {
            text = text.with_highlights([(
                range.clone(),
                HighlightStyle {
                    background_color: Some(rgb_to_hsla(p.inbound)),
                    color: Some(rgb_to_hsla(p.bg)),
                    ..Default::default()
                },
            )]);
        }
        let layout = text.layout().clone();
        let down = layout.clone();
        let drag = layout.clone();
        let caret = layout.clone();
        container
            .flex()
            .flex_col()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(id) = &log_id {
                        this.selected_log.clone_from(id);
                    }
                    let extend = event.modifiers.shift && this.active_field == Some(field);
                    this.focus_field(field, window, cx);
                    if event.click_count >= 2 {
                        let mut selection = this.selection;
                        selection.select_all(this.field_value(field));
                        this.selection = selection;
                    } else {
                        this.move_caret(field, &down, event.position, extend);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.dragging() && this.active_field == Some(field) {
                    this.move_caret(field, &drag, event.position, true);
                    cx.notify();
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    if this.active_field == Some(field) {
                        this.move_caret(field, &layout, event.position, true);
                        cx.notify();
                    }
                }),
            )
            .when(focused, |el| {
                el.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.active_field = None;
                    cx.notify();
                }))
            })
            .child(InteractiveText::new("value", text))
            .when(
                focused && range.is_empty() && field != FieldId::RawMessage,
                |el| {
                    el.child(
                        canvas(
                            |_, _, _| (),
                            move |_, _, window, _| {
                                if let Some(origin) = caret.position_for_index(range.start) {
                                    let bounds =
                                        Bounds::new(origin, size(px(1.0), caret.line_height()));
                                    window.paint_quad(PaintQuad::new(bounds).background(p.text));
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                },
            )
    }

    fn move_caret(
        &mut self,
        field: FieldId,
        layout: &TextLayout,
        point: Point<Pixels>,
        extend: bool,
    ) {
        let index = layout.index_for_position(point).unwrap_or_else(|i| i);
        let raw = self.field_value(field);
        let offset = if field.is_secret() {
            raw.char_indices()
                .nth(index / '•'.len_utf8())
                .map_or(raw.len(), |(i, _)| i)
        } else {
            raw.floor_char_boundary(index)
        };
        self.selection.move_to(offset, extend);
    }

    pub fn render_header(
        &self,
        p: Palette,
        rows: &Rows,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current_page = self.page;
        let (status_label, status_kind) = self.status_badge();
        let status_label = match self.snapshot.registration {
            super::Registration::Registered {
                effective_expiry_seconds: Some(seconds),
                ..
            } if status_kind == "ok" => {
                format!("{status_label} ({seconds} s)")
            }
            _ => status_label.to_owned(),
        };
        let (status_dot, status_bg, status_fg) = match status_kind {
            "ok" => (p.accent, p.accent_soft, p.accent_text),
            "disabled" => (p.text_secondary, p.surface_alt, p.text),
            "failed" => (p.danger, p.danger_soft, p.danger),
            "pending" => (p.warn, p.warn_soft, p.warn),
            _ => (p.text_muted, p.surface_alt, p.text_muted),
        };
        let selector = self.selector();
        let has_call = self.has_call(rows);
        let engine = self.snapshot.engine.clone();
        let account_label = if selector.index >= 0 {
            selector
                .labels
                .get(selector.index as usize)
                .cloned()
                .unwrap_or_else(|| self.snapshot.account.clone())
        } else if !self.snapshot.account.is_empty() {
            self.snapshot.account.clone()
        } else {
            "No SIP account".into()
        };
        let transport = selector.transport.to_uppercase();
        let has_multi = self.accounts.accounts.len() > 1;
        let busy = self.busy;

        div()
            .flex()
            .flex_col()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(54.0))
                    .px(px(18.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(20.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(30.0))
                                            .rounded(px(9.0))
                                            .bg(p.accent)
                                            .text_color(rgb(0xffffff))
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Z"),
                                    )
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child("ZagSIP"),
                                    ),
                            )
                            .child(div().flex().items_center().gap(px(4.0)).children(
                                Page::ALL.into_iter().map(|page| {
                                    let active = page == current_page;
                                    div()
                                        .id(SharedString::from(format!("nav-{}", page.label())))
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .text_sm()
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .bg(if active {
                                            p.surface_alt
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .text_color(if active { p.text } else { p.text_secondary })
                                        .hover(|s| s.bg(p.surface_hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.page = page;
                                            this.account_menu_open = false;
                                            cx.notify();
                                        }))
                                        .child(page.label())
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(999.0))
                                    .bg(status_bg)
                                    .child(div().size(px(7.0)).rounded(px(999.0)).bg(status_dot))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(status_fg)
                                            .child(status_label),
                                    ),
                            )
                            .child(
                                div()
                                    .id("hdr-account-pill")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(p.surface_alt)
                                    .border_1()
                                    .border_color(p.border)
                                    .when(has_multi, |s| {
                                        s.cursor_pointer().hover(|h| h.bg(p.surface_hover))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.accounts.accounts.len() > 1 {
                                            this.account_menu_open = !this.account_menu_open;
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(account_label),
                                    )
                                    .when(!transport.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_muted)
                                                .child(transport),
                                        )
                                    })
                                    .when(has_multi, |el| {
                                        el.child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(p.text_muted)
                                                .child("▾"),
                                        )
                                    }),
                            )
                            .when(
                                self.snapshot.account.is_empty() && engine == "offline",
                                |el| {
                                    el.child(
                                        div()
                                            .id("hdr-setup")
                                            .px(px(11.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .bg(p.accent)
                                            .hover(|s| s.bg(p.accent_hover))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xffffff))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.page = Page::Settings;
                                                cx.notify();
                                            }))
                                            .child("Set up account"),
                                    )
                                },
                            )
                            .when(
                                !self.snapshot.account.is_empty()
                                    && engine == "offline"
                                    && self.connect_error.is_empty(),
                                |el| {
                                    el.child(
                                        div()
                                            .id("hdr-connect")
                                            .px(px(11.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .bg(p.accent)
                                            .hover(|s| s.bg(p.accent_hover))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xffffff))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit(Command::Retry, cx);
                                            }))
                                            .child("Connect"),
                                    )
                                },
                            )
                            .when(engine == "connected", |el| {
                                el.child(
                                    div()
                                        .id("hdr-disconnect")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(8.0))
                                        .bg(p.surface_alt)
                                        .border_1()
                                        .border_color(p.border)
                                        .when(!busy && !has_call, |s| {
                                            s.cursor_pointer().hover(|h| h.bg(p.surface_hover))
                                        })
                                        .text_xs()
                                        .text_color(if busy || has_call {
                                            p.text_muted
                                        } else {
                                            p.text_secondary
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.busy && !has_call {
                                                this.submit(Command::Disconnect, cx);
                                            }
                                        }))
                                        .child("Disconnect"),
                                )
                            })
                            .child(
                                div()
                                    .id("hdr-theme")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(p.surface_alt)
                                    .border_1()
                                    .border_color(p.border)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.surface_hover))
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.theme = this.theme.toggle();
                                        cx.notify();
                                    }))
                                    .child(self.theme.label()),
                            ),
                    ),
            )
            .when(self.account_menu_open && has_multi, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(18.0))
                        .py(px(8.0))
                        .bg(p.surface_alt)
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child("Switch account:"),
                        )
                        .children(self.accounts.accounts.iter().map(|acct| {
                            let id = acct.id.clone();
                            let selected = self.accounts.is_selected(&id);
                            div()
                                .id(SharedString::from(format!("sw-acct-{id}")))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(7.0))
                                .bg(if selected { p.accent_soft } else { p.surface })
                                .border_1()
                                .border_color(if selected { p.accent } else { p.border })
                                .cursor_pointer()
                                .hover(|s| s.bg(p.surface_hover))
                                .text_xs()
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected { p.accent_text } else { p.text })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.switch_account(id.clone(), false, false, cx);
                                }))
                                .child(acct.profile.name.clone())
                        })),
                )
            })
    }

    pub fn render_banners(
        &self,
        p: Palette,
        rows: &Rows,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selector = self.selector();
        let apply_text = self.account_apply_text();
        let issue = self.issue_banner();
        let has_call = self.has_call(rows);
        let switch_prompt_id = self.switch_prompt_id.clone();

        div()
            .flex()
            .flex_col()
            .when(!selector.status.is_empty() || !apply_text.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(18.0))
                        .py(px(7.0))
                        .bg(p.warn_soft)
                        .border_b_1()
                        .border_color(p.border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.warn)
                                .child(if !selector.status.is_empty() {
                                    selector.status.clone()
                                } else {
                                    apply_text.to_string()
                                }),
                        )
                        .when(selector.can_cancel, |el| {
                            el.child(
                                div()
                                    .id("btn-cancel-switch")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(p.surface)
                                    .border_1()
                                    .border_color(p.border)
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit(Command::CancelAccountSwitch, cx);
                                    }))
                                    .child("Cancel switch"),
                            )
                        }),
                )
            })
            .when(!switch_prompt_id.is_empty(), |el| {
                let target_id = switch_prompt_id.clone();
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(18.0))
                        .py(px(8.0))
                        .bg(p.warn_soft)
                        .border_b_1()
                        .border_color(p.border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.warn)
                                .child(format!(
                                    "Calls are in progress. Switch to \u{201c}{}\u{201d} after they end?",
                                    self.switch_prompt_label
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("btn-switch-after")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(p.accent)
                                        .cursor_pointer()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.switch_account(target_id.clone(), true, false, cx);
                                        }))
                                        .child("Switch after calls"),
                                )
                                .child(
                                    div()
                                        .id("btn-keep-acct")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(p.surface)
                                        .border_1()
                                        .border_color(p.border)
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(p.text)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.switch_prompt_id.clear();
                                            cx.notify();
                                        }))
                                        .child("Keep current"),
                                ),
                        ),
                )
            })
            .when_some(issue, |el, (title, detail)| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(18.0))
                        .py(px(9.0))
                        .bg(p.danger_soft)
                        .border_b_1()
                        .border_color(p.border)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.danger)
                                        .child(title),
                                )
                                .child(div().text_xs().text_color(p.danger).child(detail)),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("btn-retry")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(p.surface)
                                        .border_1()
                                        .border_color(p.border)
                                        .when(!has_call && !self.busy, |s| s.cursor_pointer())
                                        .text_xs()
                                        .text_color(p.text)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !has_call && !this.busy {
                                                this.submit(Command::Retry, cx);
                                            }
                                        }))
                                        .child("Retry"),
                                )
                                .child(
                                    div()
                                        .id("btn-edit-acct")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(p.surface)
                                        .border_1()
                                        .border_color(p.border)
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(p.text)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.page = Page::Settings;
                                            cx.notify();
                                        }))
                                        .child("Edit account"),
                                )
                                .child(
                                    div()
                                        .id("btn-open-logs")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(p.surface)
                                        .border_1()
                                        .border_color(p.border)
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(p.text)
                                        .on_click(cx.listener(|this, _, _, _| {
                                            this.open_logs();
                                        }))
                                        .child("Open logs"),
                                ),
                        ),
                )
            })
            .when_some(self.snapshot.captures.error.clone(), |el, error| {
                el.child(
                    div()
                        .px(px(18.0))
                        .py(px(6.0))
                        .bg(p.danger_soft)
                        .text_xs()
                        .text_color(p.danger)
                        .child(error),
                )
            })
            .when(!self.notice.is_empty(), |el| {
                let bg = if self.is_error {
                    p.danger_soft
                } else {
                    p.accent_soft
                };
                let fg = if self.is_error {
                    p.danger
                } else {
                    p.accent_text
                };
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(18.0))
                        .py(px(6.0))
                        .bg(bg)
                        .border_b_1()
                        .border_color(p.border)
                        .child(div().text_xs().text_color(fg).child(self.notice.clone()))
                        .child(
                            div()
                                .id("btn-dismiss-notice")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(fg)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notice.clear();
                                    cx.notify();
                                }))
                                .child("Dismiss"),
                        ),
                )
            })
    }

    pub fn render_workspace(
        &self,
        p: Palette,
        rows: &Rows,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .min_h_0()
            .child(self.render_phone_rail(p, rows, cx))
            .child(self.render_inspector(p, rows, cx))
    }

    fn render_phone_rail(
        &self,
        p: Palette,
        rows: &Rows,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let has_call = self.has_call(rows);
        let current = rows.current_call.clone();
        let can_call = !self.busy
            && !has_call
            && self.snapshot.engine == "connected"
            && !self.number.trim().is_empty();

        div()
            .id("gpui-phone-rail")
            .flex()
            .flex_col()
            .w(px(304.0))
            .h_full()
            .p(px(16.0))
            .gap(px(13.0))
            .bg(p.surface)
            .border_r_1()
            .border_color(p.border)
            .overflow_y_scroll()
            .when(has_call, |el| {
                let peer_label = current
                    .as_ref()
                    .map(|c| c.label.clone())
                    .unwrap_or_else(|| self.number.clone());
                let peer_uri = current
                    .as_ref()
                    .map(|c| c.peer.clone())
                    .unwrap_or_default();
                let state = current
                    .as_ref()
                    .map(|c| c.state.clone())
                    .unwrap_or_else(|| "dialing".into());
                let duration = current
                    .as_ref()
                    .map(|c| c.duration.clone())
                    .unwrap_or_else(|| "--:--".into());
                let incoming = current.as_ref().is_some_and(|c| c.incoming);
                let ringing_in = incoming && state == "ringing";
                let established = state == "active" || state == "held";
                let is_held = state == "held";
                let is_muted = current.as_ref().is_some_and(|c| c.muted);
                let security = current
                    .as_ref()
                    .map(|c| c.security.clone())
                    .unwrap_or_default();
                let state_text = if ringing_in {
                    "Incoming call"
                } else if is_held {
                    "On hold"
                } else if established {
                    "In call"
                } else if state == "ringing" {
                    "Ringing"
                } else {
                    "Dialing"
                };
                let (card_bg, card_border) = if is_muted {
                    (p.danger_soft, p.danger)
                } else if is_held || ringing_in {
                    (p.warn_soft, p.warn)
                } else {
                    (p.accent_soft, p.accent)
                };

                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(9.0))
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(card_bg)
                        .border_1()
                        .border_color(card_border)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text)
                                        .child(peer_label),
                                )
                                .when(!peer_uri.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_secondary)
                                            .child(peer_uri),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.text)
                                        .child(if established { duration } else { "--:--".into() }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if established && !is_held {
                                            p.accent_text
                                        } else {
                                            p.warn
                                        })
                                        .child(state_text),
                                ),
                        )
                        .when(!security.is_empty(), |el| {
                            el.child(div().text_xs().text_color(p.text_secondary).child(security))
                        })
                        .when(is_muted, |el| {
                            el.child(
                                div()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(p.danger)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .child("Microphone muted"),
                            )
                        })
                        .when(ringing_in, |el| {
                            el.child(
                                div()
                                    .id("call-answer")
                                    .flex()
                                    .justify_center()
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(p.accent)
                                    .hover(|s| s.bg(p.accent_hover))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit(Command::Answer { call_id: None }, cx);
                                    }))
                                    .child("Answer"),
                            )
                        })
                        .when(established, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("call-mute")
                                            .flex_1()
                                            .flex()
                                            .justify_center()
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .bg(if is_muted { p.danger } else { p.surface })
                                            .border_1()
                                            .border_color(if is_muted { p.danger } else { p.border })
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_muted {
                                                rgb(0xffffff)
                                            } else {
                                                p.text
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit(
                                                    Command::ToggleMute { call_id: None },
                                                    cx,
                                                );
                                            }))
                                            .child(if is_muted { "Unmute" } else { "Mute" }),
                                    )
                                    .child(
                                        div()
                                            .id("call-hold")
                                            .flex_1()
                                            .flex()
                                            .justify_center()
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .bg(if is_held { p.warn } else { p.surface })
                                            .border_1()
                                            .border_color(if is_held { p.warn } else { p.border })
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_held {
                                                rgb(0xffffff)
                                            } else {
                                                p.text
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit(
                                                    Command::ToggleHold { call_id: None },
                                                    cx,
                                                );
                                            }))
                                            .child(if is_held { "Resume" } else { "Hold" }),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("call-hangup")
                                .flex()
                                .justify_center()
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(p.danger)
                                .hover(|s| s.bg(p.danger_hover))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit(Command::Hangup { call_id: None }, cx);
                                }))
                                .child(if ringing_in { "Decline" } else { "Hang up" }),
                        )
                        .when_some(current.as_ref(), |el, call| {
                            el.child(self.pcap_button("pcap-current", Some(call.id.clone()), p, cx))
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_muted)
                            .child("DIALER"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(self.text_field(
                                "fld-dial-number",
                                FieldId::DialNumber,
                                "Number or SIP address",
                                false,
                                p,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("btn-bksp")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(32.0))
                                    .rounded(px(8.0))
                                    .bg(p.surface_alt)
                                    .border_1()
                                    .border_color(p.border)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.surface_hover))
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.number.pop();
                                        cx.notify();
                                    }))
                                    .child("<"),
                            ),
                    ),
            )
            .child(
                div().flex().flex_col().gap(px(6.0)).children((0..4).map(|r| {
                    div().flex().gap(px(6.0)).children((0..3).map(|col| {
                        let (digit, letters) = DIALPAD_KEYS[r * 3 + col];
                        div()
                            .id(SharedString::from(format!("pad-{digit}")))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .h(px(44.0))
                            .rounded(px(10.0))
                            .bg(p.surface_alt)
                            .border_1()
                            .border_color(p.border_subtle)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.surface_hover).border_color(p.border))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.press_key(digit, cx);
                            }))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(digit),
                            )
                            .when(!letters.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_size(px(9.0))
                                        .text_color(p.text_muted)
                                        .child(letters),
                                )
                            })
                    }))
                })),
            )
            .when(!has_call, |el| {
                el.child(
                    div()
                        .id("btn-dial")
                        .flex()
                        .justify_center()
                        .py(px(10.0))
                        .rounded(px(10.0))
                        .bg(if can_call { p.accent } else { p.surface_alt })
                        .when(can_call, |s| s.cursor_pointer().hover(|h| h.bg(p.accent_hover)))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if can_call { rgb(0xffffff) } else { p.text_muted })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_call {
                                let target = this.number.clone();
                                this.submit(
                                    Command::Dial {
                                        target,
                                        account_id: None,
                                    },
                                    cx,
                                );
                            }
                        }))
                        .child("Call"),
                )
            })
            .when(rows.live_calls.len() > 1, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_muted)
                                .child("LIVE CALLS"),
                        )
                        .children(rows.live_calls.iter().map(|call| {
                            let id = call.id.clone();
                            let active = rows
                                .current_call
                                .as_ref()
                                .is_some_and(|c| c.id == call.id);
                            div()
                                .id(SharedString::from(format!("live-{id}")))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(if active { p.selected } else { p.surface_alt })
                                .border_1()
                                .border_color(if active { p.accent } else { p.border })
                                .cursor_pointer()
                                .text_xs()
                                .text_color(p.text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.submit(
                                        Command::SelectCall {
                                            call_id: Some(id.clone()),
                                        },
                                        cx,
                                    );
                                }))
                                .child(format!("{} · {}", call.label, call.state))
                        })),
                )
            })
            .child(div().h(px(1.0)).bg(p.border_subtle))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_muted)
                            .child("RECENT CALLS"),
                    )
                    .when(rows.recent_calls.is_empty(), |el| {
                        el.child(div().text_xs().text_color(p.text_muted).child("No calls yet"))
                    })
                    .children(rows.recent_calls.iter().enumerate().map(|(i, call)| {
                        let peer = call.peer.clone();
                        div()
                            .id(SharedString::from(format!("rec-{i}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.surface_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.number = peer.clone();
                                cx.notify();
                            }))
                            .child(div().text_xs().text_color(p.text).child(call.label.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child(call.time.clone()),
                            )
                    })),
            )
    }

    fn render_inspector(&self, p: Palette, rows: &Rows, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = rows.selected_log.clone();
        let selected_time = rows.selected_log_time.clone();
        let selected_id = selected.as_ref().map(|l| l.id.clone()).unwrap_or_default();
        let current_dir = self.direction.clone();
        let time_width = rows
            .logs
            .iter()
            .map(|l| {
                if l.time.len() > 18 {
                    168.0
                } else if l.time.len() > 12 {
                    136.0
                } else {
                    96.0
                }
            })
            .fold(96.0_f32, f32::max);

        div()
            .flex_1()
            .flex()
            .flex_col()
            .h_full()
            .min_w_0()
            .p(px(18.0))
            .gap(px(11.0))
            .bg(p.bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("SIP Traffic"),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(p.surface_alt)
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(format!("{} / {}", rows.logs.len(), rows.total_logs)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(self.pcap_button("pcap-session", None, p, cx))
                            .child(
                                div()
                                    .id("btn-export-logs")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(p.surface)
                                    .border_1()
                                    .border_color(p.border)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.surface_hover))
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_data(Export::LogsJson, cx);
                                    }))
                                    .child("Export JSON"),
                            )
                            .child(
                                div()
                                    .id("btn-clear-logs")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(p.surface)
                                    .border_1()
                                    .border_color(p.border)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.surface_hover))
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit(Command::ClearLogs, cx);
                                    }))
                                    .child("Clear"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.text_field(
                        "fld-log-query",
                        FieldId::LogQuery,
                        "Search SIP messages...",
                        false,
                        p,
                        cx,
                    ))
                    .child(self.text_field(
                        "fld-call-filter",
                        FieldId::CallFilter,
                        "Filter by Call-ID...",
                        false,
                        p,
                        cx,
                    )),
            )
            .child(div().flex().items_center().gap(px(5.0)).children(
                DIRECTION_FILTERS.into_iter().map(|(key, label)| {
                    let active = current_dir == key;
                    div()
                        .id(SharedString::from(format!("dir-{key}")))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(999.0))
                        .bg(if active { p.accent_soft } else { p.surface })
                        .border_1()
                        .border_color(if active { p.accent } else { p.border })
                        .cursor_pointer()
                        .hover(|s| s.bg(p.surface_hover))
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            p.accent_text
                        } else {
                            p.text_secondary
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.direction = key.to_string();
                            cx.notify();
                        }))
                        .child(label)
                }),
            ))
            .child(
                div()
                    .id("gpui-log-list")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .rounded(px(12.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .overflow_y_scroll()
                    .when(rows.logs.is_empty(), |el| {
                        let empty_msg = match self.empty_kind(rows) {
                            "failed" => "Use Retry, Edit account, or Open logs above to recover.",
                            "filtered" => "No messages match the current filters.",
                            "no-account" => {
                                "Set up a SIP account in Settings to start capturing traffic."
                            }
                            "offline" => {
                                "Disconnected. Click Connect to register and capture SIP traffic."
                            }
                            "connecting" => "Connecting to the SIP registrar...",
                            _ => "Waiting for SIP traffic...",
                        };
                        el.child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .p(px(24.0))
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(empty_msg),
                        )
                    })
                    .children(rows.logs.iter().map(|entry| {
                        let id = entry.id.clone();
                        let is_selected = id == selected_id;
                        let (badge_bg, badge_fg) = match entry.dir.as_str() {
                            "IN" => (p.inbound_soft, p.inbound),
                            "OUT" => (p.accent_soft, p.accent_text),
                            _ => (p.surface_alt, p.text_muted),
                        };
                        let summary_color = if entry.response_code >= 400 {
                            p.danger
                        } else if entry.response_code >= 300 {
                            p.warn
                        } else if entry.response_code >= 200 {
                            p.accent_text
                        } else if entry.dir == "SYS" {
                            p.text_muted
                        } else {
                            p.text
                        };

                        div()
                            .id(SharedString::from(format!("log-{}", entry.id)))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(12.0))
                            .py(px(7.0))
                            .bg(if is_selected {
                                p.selected
                            } else {
                                rgba(0x00000000)
                            })
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.surface_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_log = id.clone();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(time_width))
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child(entry.time.clone()),
                            )
                            .child(
                                div()
                                    .w(px(38.0))
                                    .flex()
                                    .justify_center()
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(badge_bg)
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(badge_fg)
                                    .child(entry.dir.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(summary_color)
                                    .child(entry.summary.clone()),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(p.surface_alt)
                                    .text_size(px(10.0))
                                    .text_color(p.text_muted)
                                    .child(entry.transport.clone()),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h(px(200.0))
                    .rounded(px(12.0))
                    .bg(p.code_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(12.0))
                            .py(px(7.0))
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(
                                                selected
                                                    .as_ref()
                                                    .map(|l| l.summary.clone())
                                                    .unwrap_or_else(|| "No message selected".into()),
                                            ),
                                    )
                                    .when(!selected_time.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .child(selected_time.clone()),
                                        )
                                    }),
                            )
                            .when_some(selected.as_ref(), |el, l| {
                                let raw_copy = l.raw.clone();
                                let cid = l.call_id.clone().unwrap_or_default();
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .when(!cid.is_empty(), |el| {
                                            let cid_filter = cid.clone();
                                            el.child(
                                                div()
                                                    .id("btn-filter-cid")
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .bg(p.surface_alt)
                                                    .cursor_pointer()
                                                    .text_size(px(10.0))
                                                    .text_color(p.text_secondary)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.call_filter = cid_filter.clone();
                                                        cx.notify();
                                                    }))
                                                    .child(format!("Call-ID: {cid}")),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("btn-copy-raw")
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .bg(p.surface_alt)
                                                .cursor_pointer()
                                                .text_size(px(10.0))
                                                .text_color(p.text)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.copy_text(raw_copy.clone(), cx);
                                                }))
                                                .child("Copy"),
                                        ),
                                )
                            }),
                    )
                    .child({
                        let pane = div()
                            .id("gpui-raw-sip")
                            .flex_1()
                            .p(px(12.0))
                            .overflow_y_scroll()
                            .text_xs()
                            .text_color(p.text_secondary);
                        if let Some(log) = selected {
                            self.selectable(pane, FieldId::RawMessage, log.raw, Some(log.id), p, cx)
                                .into_any_element()
                        } else {
                            pane.child("Select a SIP row to inspect raw headers & SDP.")
                                .into_any_element()
                        }
                    }),
            )
    }

    pub fn render_history(&self, p: Palette, rows: &Rows, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .p(px(22.0))
            .gap(px(14.0))
            .bg(p.bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(format!("Call History ({})", rows.calls.len())),
                    )
                    .child(
                        div()
                            .id("btn-export-history")
                            .px(px(11.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.surface_hover))
                            .text_xs()
                            .text_color(p.text)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_data(Export::HistoryJson, cx);
                            }))
                            .child("Export JSON"),
                    ),
            )
            .child(
                div()
                    .id("gpui-history-list")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .rounded(px(12.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .overflow_y_scroll()
                    .when(rows.calls.is_empty(), |el| {
                        el.child(
                            div()
                                .p(px(24.0))
                                .text_xs()
                                .text_color(p.text_muted)
                                .child("No call history recorded yet."),
                        )
                    })
                    .children(rows.calls.iter().enumerate().map(|(i, call)| {
                        let peer = call.peer.clone();
                        div()
                            .id(SharedString::from(format!("hist-{i}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(14.0))
                            .py(px(10.0))
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.surface_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.number = peer.clone();
                                this.page = Page::Workspace;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(call.peer.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child(call.detail.clone()),
                                    )
                                    .when(!call.security.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_muted)
                                                .child(call.security.clone()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(call.duration.clone())
                                    .child(self.pcap_button(
                                        format!("pcap-history-{i}"),
                                        Some(call.id.clone()),
                                        p,
                                        cx,
                                    )),
                            )
                    })),
            )
    }

    pub fn render_settings(
        &self,
        p: Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let editing_id = self.form.account_id.clone();
        let has_id = !editing_id.is_empty();
        let editing_selected = self.form.editing_selected;
        let confirm = self.form.confirm;
        let transport = self.form.transport.clone();

        div()
            .flex_1()
            .flex()
            .min_h_0()
            .bg(p.bg)
            .child(
                // Left account list rail
                div()
                    .id("settings-accounts-rail")
                    .flex()
                    .flex_col()
                    .w(px(270.0))
                    .h_full()
                    .p(px(16.0))
                    .gap(px(10.0))
                    .bg(p.surface)
                    .border_r_1()
                    .border_color(p.border)
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("SIP Accounts"),
                            )
                            .child(
                                div()
                                    .id("btn-new-acct")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(p.accent)
                                    .hover(|s| s.bg(p.accent_hover))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fill_account(None, false);
                                        cx.notify();
                                    }))
                                    .child("+ New"),
                            ),
                    )
                    .children(self.accounts.accounts.iter().map(|acct| {
                        let id = acct.id.clone();
                        let active_edit = id == editing_id;
                        let is_selected = self.accounts.is_selected(&id);
                        let addr = zagsip_core::account::address(&acct.profile);
                        let problem = match (&acct.credential_error, acct.profile.has_password) {
                            (Some(err), _) => err.clone(),
                            (None, false) if acct.profile.register_account => {
                                "No saved password".into()
                            }
                            (None, _)
                                if zagsip_core::account::uses_traversal_credentials(
                                    &acct.profile,
                                ) && !acct.profile.has_traversal_password =>
                            {
                                "No saved TURN password".into()
                            }
                            (None, _) => String::new(),
                        };

                        div()
                            .id(SharedString::from(format!("acct-item-{id}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(10.0))
                            .rounded(px(9.0))
                            .bg(if active_edit { p.selected } else { p.surface_alt })
                            .border_1()
                            .border_color(if active_edit {
                                p.accent
                            } else {
                                p.border_subtle
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(p.surface_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let found = this
                                    .accounts
                                    .accounts
                                    .iter()
                                    .find(|a| a.id == id)
                                    .cloned();
                                let sel = found
                                    .as_ref()
                                    .is_some_and(|a| this.accounts.is_selected(&a.id));
                                this.fill_account(found.as_ref(), sel);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(acct.profile.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(if problem.is_empty() {
                                                p.text_muted
                                            } else {
                                                p.warn
                                            })
                                            .child(if problem.is_empty() { addr } else { problem }),
                                    ),
                            )
                            .when(is_selected, |el| {
                                el.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(999.0))
                                        .bg(p.accent_soft)
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.accent_text)
                                        .child("Selected"),
                                )
                            })
                    })),
            )
            .child(
                // Right form scroll area
                div()
                    .id("settings-form-scroll")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .h_full()
                    .p(px(22.0))
                    .gap(px(16.0))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .p(px(18.0))
                            .rounded(px(12.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(if has_id {
                                                "Edit SIP Account"
                                            } else {
                                                "New SIP Account"
                                            }),
                                    )
                                    .when(has_id && !editing_selected, |el| {
                                        let id1 = editing_id.clone();
                                        let id2 = editing_id.clone();
                                        el.child(
                                            div()
                                                .flex()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .id("btn-switch-this")
                                                        .px(px(10.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .bg(p.surface_alt)
                                                        .border_1()
                                                        .border_color(p.border)
                                                        .cursor_pointer()
                                                        .text_xs()
                                                        .text_color(p.text)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.switch_account(
                                                                    id1.clone(),
                                                                    false,
                                                                    false,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("Switch to this"),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-switch-connect")
                                                        .px(px(10.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .bg(p.accent)
                                                        .cursor_pointer()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xffffff))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.switch_account(
                                                                    id2.clone(),
                                                                    false,
                                                                    true,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("Switch & connect"),
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("toggle-register-account")
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(p.surface_alt)
                                    .text_sm()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.form.register_account = !this.form.register_account;
                                        cx.notify();
                                    }))
                                    .child(if self.form.register_account {
                                        "Register account: On"
                                    } else {
                                        "Register account: Off"
                                    }),
                            )
                            .child(self.labeled_row(
                                "Requested registration expiry (seconds)",
                                "fld-reg-expiry",
                                FieldId::RegistrationExpiry,
                                "1–86400",
                                false,
                                p,
                                cx,
                            ))
                            .child(
                                div().text_xs().text_color(p.text_muted)
                                    .child("The registrar may negotiate a different expiry."),
                            )
                            .child(self.labeled_row(
                                "Account name",
                                "fld-acct-name",
                                FieldId::AccountName,
                                "Optional local label",
                                false,
                                p,
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(10.0))
                                    .child(self.labeled_col(
                                        "Display name",
                                        "fld-disp-name",
                                        FieldId::DisplayName,
                                        "Alex",
                                        false,
                                        p,
                                        cx,
                                    ))
                                    .child(self.labeled_col(
                                        "Server (host[:port])",
                                        "fld-server",
                                        FieldId::Server,
                                        "pbx.example.com:5061",
                                        false,
                                        p,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(10.0))
                                    .child(self.labeled_col(
                                        "Domain (optional)",
                                        "fld-domain",
                                        FieldId::Domain,
                                        "Defaults to server",
                                        false,
                                        p,
                                        cx,
                                    ))
                                    .child(self.labeled_col(
                                        "Username",
                                        "fld-user",
                                        FieldId::Username,
                                        "1001",
                                        false,
                                        p,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(10.0))
                                    .child(self.labeled_col(
                                        "Auth username (optional)",
                                        "fld-auth-user",
                                        FieldId::AuthUsername,
                                        "Defaults to username",
                                        false,
                                        p,
                                        cx,
                                    ))
                                    .child(self.labeled_col(
                                        if self.form.has_password {
                                            "Password (blank keeps saved)"
                                        } else if !self.form.register_account {
                                            "Password (optional)"
                                        } else {
                                            "Password"
                                        },
                                        "fld-pass",
                                        FieldId::Password,
                                        "••••••••",
                                        true,
                                        p,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_end()
                                    .gap(px(10.0))
                                    .child(self.labeled_col(
                                        "Outbound proxy (optional)",
                                        "fld-proxy",
                                        FieldId::OutboundProxy,
                                        "sip:proxy.example.com:5061;transport=tls",
                                        false,
                                        p,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(p.text_secondary)
                                                    .child("Transport"),
                                            )
                                            .child(div().flex().gap(px(4.0)).children(
                                                ["udp", "tcp", "tls"].into_iter().map(|t| {
                                                    let active = transport == t;
                                                    div()
                                                        .id(SharedString::from(format!("tr-{t}")))
                                                        .px(px(10.0))
                                                        .py(px(7.0))
                                                        .rounded(px(7.0))
                                                        .bg(if active {
                                                            p.accent_soft
                                                        } else {
                                                            p.surface_alt
                                                        })
                                                        .border_1()
                                                        .border_color(if active {
                                                            p.accent
                                                        } else {
                                                            p.border
                                                        })
                                                        .cursor_pointer()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if active {
                                                            p.accent_text
                                                        } else {
                                                            p.text_secondary
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.form.transport = t.into();
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(t.to_uppercase())
                                                }),
                                            )),
                                    ),
                            )
                            .child(self.sip_outbound_section(p, cx))
                            .child(self.media_encryption_section(p, cx))
                            .child(self.media_traversal_section(p, cx))
                            .child(self.labeled_row(
                                "User-Agent",
                                "fld-ua",
                                FieldId::UserAgent,
                                "ZagSIP/0.1",
                                false,
                                p,
                                cx,
                            ))
                            // Custom headers
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.text_secondary)
                                                    .child("Custom SIP Headers"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-add-hdr")
                                                    .px(px(9.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .bg(p.surface_alt)
                                                    .border_1()
                                                    .border_color(p.border)
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .text_color(p.text)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.form.headers.push(Header {
                                                            name: String::new(),
                                                            value: String::new(),
                                                        });
                                                        cx.notify();
                                                    }))
                                                    .child("+ Add header"),
                                            ),
                                    )
                                    .children((0..self.form.headers.len()).map(|i| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(self.text_field(
                                                format!("hdr-n-{i}"),
                                                FieldId::HeaderName(i),
                                                "X-Header-Name",
                                                false,
                                                p,
                                                cx,
                                            ))
                                            .child(self.text_field(
                                                format!("hdr-v-{i}"),
                                                FieldId::HeaderValue(i),
                                                "Value",
                                                false,
                                                p,
                                                cx,
                                            ))
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("rm-hdr-{i}")))
                                                    .px(px(8.0))
                                                    .py(px(6.0))
                                                    .rounded(px(6.0))
                                                    .bg(p.danger_soft)
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .text_color(p.danger)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if i < this.form.headers.len() {
                                                            this.form.headers.remove(i);
                                                            this.active_field = None;
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            )
                                    })),
                            )
                            // Actions + confirmations
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .pt(px(4.0))
                                    .child(
                                        div()
                                            .id("btn-save-acct")
                                            .px(px(14.0))
                                            .py(px(8.0))
                                            .rounded(px(8.0))
                                            .bg(p.accent)
                                            .hover(|s| s.bg(p.accent_hover))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xffffff))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_account(cx);
                                            }))
                                            .child(if editing_selected || self.accounts.accounts.is_empty() {
                                                "Save & connect"
                                            } else {
                                                "Save account"
                                            }),
                                    )
                                    .when(has_id, |el| {
                                        el.child(
                                            div()
                                                .id("btn-dup-acct")
                                                .px(px(11.0))
                                                .py(px(8.0))
                                                .rounded(px(8.0))
                                                .bg(p.surface_alt)
                                                .border_1()
                                                .border_color(p.border)
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(p.text)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.form.confirm = AccountConfirm::Duplicate;
                                                    cx.notify();
                                                }))
                                                .child("Duplicate"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-del-acct")
                                                .px(px(11.0))
                                                .py(px(8.0))
                                                .rounded(px(8.0))
                                                .bg(p.danger_soft)
                                                .border_1()
                                                .border_color(p.danger)
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(p.danger)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.form.confirm = AccountConfirm::Delete;
                                                    cx.notify();
                                                }))
                                                .child("Delete"),
                                        )
                                    }),
                            )
                            .when(confirm == AccountConfirm::Duplicate, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(p.surface_alt)
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text)
                                                .child("Copy saved SIP and TURN passwords?"),
                                        )
                                        .child(
                                            div()
                                                .id("dup-yes")
                                                .px(px(9.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(p.accent)
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let id = this.form.account_id.clone();
                                                    this.form.confirm = AccountConfirm::None;
                                                    this.submit(
                                                        Command::DuplicateAccount {
                                                            id,
                                                            copy_password: true,
                                                        },
                                                        cx,
                                                    );
                                                }))
                                                .child("With passwords"),
                                        )
                                        .child(
                                            div()
                                                .id("dup-no")
                                                .px(px(9.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(p.surface)
                                                .border_1()
                                                .border_color(p.border)
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(p.text)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let id = this.form.account_id.clone();
                                                    this.form.confirm = AccountConfirm::None;
                                                    this.submit(
                                                        Command::DuplicateAccount {
                                                            id,
                                                            copy_password: false,
                                                        },
                                                        cx,
                                                    );
                                                }))
                                                .child("Without passwords"),
                                        ),
                                )
                            })
                            .when(confirm == AccountConfirm::Delete, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(p.danger_soft)
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.danger)
                                                .child("Delete this account and its saved passwords?"),
                                        )
                                        .child(
                                            div()
                                                .id("del-confirm")
                                                .px(px(9.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(p.danger)
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let id = this.form.account_id.clone();
                                                    this.form.confirm = AccountConfirm::None;
                                                    this.submit(Command::DeleteAccount { id }, cx);
                                                }))
                                                .child("Confirm delete"),
                                        )
                                        .child(
                                            div()
                                                .id("del-cancel")
                                                .px(px(9.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(p.surface)
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(p.text)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.form.confirm = AccountConfirm::None;
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        ),
                                )
                            }),
                    )
                    // Connection & Diagnostics card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(18.0))
                            .rounded(px(12.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Connection & Logs"),
                            )
                            .child(
                                div()
                                    .id("toggle-autoconnect")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(p.surface_alt)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = !this.auto_connect;
                                        this.auto_connect = next;
                                        this.submit(Command::SetAutoConnect { enabled: next }, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text)
                                            .child("Connect automatically on launch"),
                                    )
                                    .child(
                                        div()
                                            .px(px(9.0))
                                            .py(px(3.0))
                                            .rounded(px(999.0))
                                            .bg(if self.auto_connect {
                                                p.accent_soft
                                            } else {
                                                p.surface
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if self.auto_connect {
                                                p.accent_text
                                            } else {
                                                p.text_muted
                                            })
                                            .child(if self.auto_connect { "On" } else { "Off" }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child(format!(
                                                "Log folder: {}",
                                                self.snapshot.log_directory
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("settings-open-logs")
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .bg(p.surface_alt)
                                            .border_1()
                                            .border_color(p.border)
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(p.text)
                                            .on_click(cx.listener(|this, _, _, _| {
                                                this.open_logs();
                                            }))
                                            .child("Open folder"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Diagnostics"),
                            )
                            .child(
                                div().flex().gap(px(10.0))
                                    .child(self.labeled_col("Keep calls (days)", "keep-days",
                                        FieldId::KeepDays, "1–3650", false, p, cx))
                                    .child(self.labeled_col("Max calls", "max-calls",
                                        FieldId::MaxCalls, "1–10000", false, p, cx))
                                    .child(self.labeled_col("RTP limit (MB)", "rtp-mb",
                                        FieldId::RtpMb, "1–100000", false, p, cx)),
                            )
                            .child(
                                div().text_xs().text_color(p.text_muted)
                                    .child("Saving removes ended calls and their captures beyond either limit. The RTP limit removes only audio files."),
                            )
                            .child(
                                div().flex().items_center().justify_between()
                                    .child(
                                        div().text_xs().text_color(p.text_secondary)
                                            .child(format!("Capture disk use  {:.2} MB",
                                                self.snapshot.captures.bytes as f64 / 1_000_000.0)),
                                    )
                                    .child(
                                        div().id("save-retention")
                                            .px(px(10.0)).py(px(6.0)).rounded(px(7.0))
                                            .bg(p.accent_soft).text_color(p.accent_text)
                                            .cursor_pointer().text_xs()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_retention(cx);
                                            }))
                                            .child("Save retention"),
                                    ),
                            ),
                    ),
            )
    }

    fn labeled_row(
        &self,
        label: &'static str,
        id: &'static str,
        field: FieldId,
        placeholder: &'static str,
        secret: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().text_size(px(11.0)).text_color(p.text_secondary).child(label))
            .child(self.text_field(id, field, placeholder, secret, p, cx))
    }

    fn labeled_col(
        &self,
        label: &'static str,
        id: &'static str,
        field: FieldId,
        placeholder: &'static str,
        secret: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().text_size(px(11.0)).text_color(p.text_secondary).child(label))
            .child(self.text_field(id, field, placeholder, secret, p, cx))
    }

    fn choice_chip(
        &self,
        id: String,
        label: &'static str,
        active: bool,
        p: Palette,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self) + 'static,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(id))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(7.0))
            .bg(if active { p.accent_soft } else { p.surface_alt })
            .border_1()
            .border_color(if active { p.accent } else { p.border })
            .cursor_pointer()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if active {
                p.accent_text
            } else {
                p.text_secondary
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_field = None;
                pick(this);
                cx.notify();
            }))
            .child(label)
    }

    /// SIP signaling NAT: the RFC 5626 outbound flow and what the registrar negotiated for it.
    fn sip_outbound_section(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.form.sip_outbound;
        let effective = match &self.snapshot.registration {
            super::Registration::Registered {
                sip_outbound: Some(flow),
                ..
            } if self.snapshot.is_applied(&self.form.account_id) => Some(flow.summary()),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child("SIP signaling NAT"),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .child(self.choice_chip("sipnat-off".into(), "Off", !on, p, cx, |this| {
                        this.form.sip_outbound = false
                    }))
                    .child(self.choice_chip(
                        "sipnat-outbound".into(),
                        "SIP outbound (RFC 5626)",
                        on,
                        p,
                        cx,
                        |this| this.form.sip_outbound = true,
                    )),
            )
            .child(div().text_xs().text_color(p.text_muted).child(if on {
                "Registers with reg-id and +sip.instance through the outbound proxy, or the server when none is set. Keep-alives start only if the registrar answers Require: outbound: STUN on UDP, CRLF on TCP/TLS, at its Flow-Timer or the engine default (29 s UDP, 120 s TCP/TLS)."
            } else {
                "No SIP keep-alive. The Contact and Via use this device's local address."
            }))
            .when_some(effective, |el, line| {
                el.child(div().text_xs().text_color(p.text).child(line))
            })
    }

    /// Media traversal mode with only the fields the chosen mode uses.
    fn media_encryption_section(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let policy = self.form.media_encryption.clone();
        let help = match policy.as_str() {
            "optional" => "Offers SRTP. If the other side does not accept it, the call continues with unencrypted audio.",
            "required" => "Allows SRTP audio only. A call without it is rejected or ended.",
            _ => "Call audio is sent unencrypted.",
        };
        let exposed = policy != "off" && self.form.transport != "tls";
        let chips: Vec<_> = [
            ("off", "Off"),
            ("optional", "Optional SRTP"),
            ("required", "Required SRTP"),
        ]
        .into_iter()
        .map(|(value, label)| {
            self.choice_chip(
                format!("srtp-{value}"),
                label,
                policy == value,
                p,
                cx,
                move |this| this.form.media_encryption = value.into(),
            )
        })
        .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child("Audio encryption"),
            )
            .child(div().flex().gap(px(4.0)).children(chips))
            .child(div().text_xs().text_color(p.text_muted).child(help))
            .when(exposed, |el| {
                el.child(div().text_xs().text_color(p.warn).child(
                    "The SRTP key travels in the SIP messages. Choose TLS transport, or anyone who can read them can decrypt the audio.",
                ))
            })
    }

    fn media_traversal_section(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.form.media_traversal.clone();
        let ice_turn = self.form.ice_server_kind == "turn";
        let relay = mode == "turn" || (mode == "ice" && ice_turn);
        let help = match mode.as_str() {
            "stun" => "Media advertises the public address a STUN server reports (UDP).",
            "turn" => "Media is relayed through a TURN server, over UDP or TCP.",
            "ice" => "Offers local candidates, plus reflexive or relayed ones when a STUN or TURN server is set (UDP).",
            _ => "Media uses this device's local address.",
        };
        let server_label = match mode.as_str() {
            "stun" => "STUN server (host[:port])",
            "turn" => "TURN server (host[:port])",
            _ if ice_turn => "ICE TURN server (host[:port])",
            _ => "ICE STUN server (optional host[:port])",
        };
        let modes = [
            ("off", "Off"),
            ("stun", "STUN"),
            ("turn", "TURN"),
            ("ice", "ICE"),
        ];
        let chips: Vec<_> = modes
            .into_iter()
            .map(|(value, label)| {
                self.choice_chip(
                    format!("nat-{value}"),
                    label,
                    mode == value,
                    p,
                    cx,
                    move |this| {
                        this.form.media_traversal = value.into();
                    },
                )
            })
            .collect();
        let transport = self.form.traversal_transport.clone();
        let transports: Vec<_> = [("udp", "UDP"), ("tcp", "TCP")]
            .into_iter()
            .map(|(value, label)| {
                self.choice_chip(
                    format!("nat-tr-{value}"),
                    label,
                    transport == value,
                    p,
                    cx,
                    move |this| {
                        this.form.traversal_transport = value.into();
                    },
                )
            })
            .collect();
        let kinds: Vec<_> = [("stun", "STUN server"), ("turn", "TURN server")]
            .into_iter()
            .map(|(value, label)| {
                self.choice_chip(
                    format!("nat-ice-{value}"),
                    label,
                    self.form.ice_server_kind == value,
                    p,
                    cx,
                    move |this| this.form.ice_server_kind = value.into(),
                )
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child("Media traversal"),
            )
            .child(div().flex().gap(px(4.0)).children(chips))
            .child(div().text_xs().text_color(p.text_muted).child(help))
            .when(mode == "ice", |el| el.child(div().flex().gap(px(4.0)).children(kinds)))
            .when(mode == "turn", |el| {
                el.child(div().flex().gap(px(4.0)).children(transports))
            })
            .when(mode != "off", |el| {
                el.child(self.labeled_row(
                    server_label,
                    "fld-nat-server",
                    FieldId::TraversalServer,
                    "turn.example.com:3478",
                    false,
                    p,
                    cx,
                ))
            })
            .when(relay, |el| {
                el.child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .child(self.labeled_col(
                            "TURN username",
                            "fld-nat-user",
                            FieldId::TraversalUsername,
                            "relay-user",
                            false,
                            p,
                            cx,
                        ))
                        .child(self.labeled_col(
                            if self.form.has_traversal_password {
                                "TURN password (blank keeps saved)"
                            } else {
                                "TURN password"
                            },
                            "fld-nat-pass",
                            FieldId::TraversalPassword,
                            "••••••••",
                            true,
                            p,
                            cx,
                        )),
                )
            })
            .child(div().text_xs().text_color(p.text_muted).child(
                "The SIP proxy routes signaling. SIP keep-alive maintains that path. These media settings affect RTP only. No traversal server is selected by default.",
            ))
    }

    pub fn render_ai_access(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.snapshot.mcp_enabled;
        let discovery = self.discovery.clone();
        let config = self.mcp_config.clone();

        div()
            .id("gpui-ai-scroll")
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .p(px(22.0))
            .gap(px(16.0))
            .bg(p.bg)
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Allow AI access (Local MCP Bridge)"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child("Starts disabled on every launch. Loopback-only with per-session bearer token."),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-toggle-mcp")
                            .px(px(14.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .bg(if enabled { p.danger } else { p.accent })
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.submit(Command::SetMcp { enabled: !enabled }, cx);
                            }))
                            .child(if enabled { "Disable" } else { "Enable" }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Discovery file"),
                            )
                            .child(
                                div()
                                    .id("btn-copy-disc")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(p.surface_alt)
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(p.text)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_text(discovery.clone(), cx);
                                    }))
                                    .child("Copy path"),
                            ),
                    )
                    .child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(p.code_bg)
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(self.discovery.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Assistant configuration"),
                            )
                            .when(self.mcp_config_available, |el| {
                                let cfg_copy = config.clone();
                                el.child(
                                    div()
                                        .id("btn-copy-mcp-cfg")
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .bg(p.accent)
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_text(cfg_copy.clone(), cx);
                                        }))
                                        .child("Copy configuration"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(p.code_bg)
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(self.mcp_config.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("Exposed MCP tools"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(self.mcp_tools.iter().map(|tool| {
                                div()
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(p.surface_alt)
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(tool.clone())
                            })),
                    ),
            )
    }

    pub fn render_call_bar(&self, p: Palette, rows: &Rows, cx: &mut Context<Self>) -> impl IntoElement {
        let current = rows.current_call.clone();
        let peer = current
            .as_ref()
            .map(|c| c.label.clone())
            .unwrap_or_else(|| self.number.clone());
        let duration = current
            .as_ref()
            .map(|c| c.duration.clone())
            .unwrap_or_default();
        let is_muted = current.as_ref().is_some_and(|c| c.muted);
        let ringing_in = current
            .as_ref()
            .is_some_and(|c| c.incoming && c.state == "ringing");

        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(18.0))
            .py(px(10.0))
            .bg(if is_muted { p.danger_soft } else { p.accent_soft })
            .border_t_1()
            .border_color(if is_muted { p.danger } else { p.accent })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(peer),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .child(duration),
                    )
                    .when(is_muted, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.danger)
                                .child("Microphone muted"),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .when(ringing_in, |el| {
                        el.child(
                            div()
                                .id("bar-answer")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(p.accent)
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit(Command::Answer { call_id: None }, cx);
                                }))
                                .child("Answer"),
                        )
                    })
                    .child(
                        div()
                            .id("bar-hangup")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(p.danger)
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit(Command::Hangup { call_id: None }, cx);
                            }))
                            .child(if ringing_in { "Decline" } else { "Hang up" }),
                    ),
            )
    }
}
