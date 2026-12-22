use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, FontWeight, Rgba, SharedString, Window,
    WindowBounds, WindowOptions,
};
use zagsip_mockup_shared::{
    CallPhase, LogDirection, LogFilter, MockupState, Palette, Rgb, Tab, DIALPAD_KEYS,
};

fn c(color: Rgb) -> Rgba {
    rgb(color.as_u32())
}

struct ZagSipGpui {
    state: MockupState,
}

impl ZagSipGpui {
    fn new() -> Self {
        Self {
            state: MockupState::new(),
        }
    }

    fn render_header(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let current_tab = self.state.tab;
        let acct = self.state.current_account();
        let connected = self.state.connected;
        let theme_label = self.state.theme.label();
        let status_dot = if connected && acct.registered {
            c(p.accent)
        } else if connected {
            c(p.warn)
        } else {
            c(p.text_muted)
        };
        let status_bg = if connected && acct.registered {
            c(p.accent_soft)
        } else if connected {
            c(p.warn_soft)
        } else {
            c(p.surface_alt)
        };
        let status_fg = if connected && acct.registered {
            c(p.accent_text)
        } else if connected {
            c(p.warn)
        } else {
            c(p.text_muted)
        };
        let status_text = if !connected {
            "Offline"
        } else if acct.registered {
            "Registered"
        } else {
            "Registering"
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(56.0))
            .px(px(18.0))
            .bg(c(p.surface))
            .border_b_1()
            .border_color(c(p.border))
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
                                    .bg(c(p.accent))
                                    .text_color(rgb(0xffffff))
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Z"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(c(p.text))
                                            .child("ZagSIP"),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .bg(c(p.inbound_soft))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(c(p.inbound))
                                            .child("GPUI"),
                                    ),
                            ),
                    )
                    .child(div().flex().items_center().gap(px(4.0)).children(
                        Tab::ALL.into_iter().map(|tab| {
                            let active = tab == current_tab;
                            div()
                                .id(SharedString::from(format!("tab-{}", tab.label())))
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
                                    c(p.surface_alt)
                                } else {
                                    gpui::rgba(0x00000000)
                                })
                                .text_color(if active { c(p.text) } else { c(p.text_secondary) })
                                .hover(|s| s.bg(c(p.surface_hover)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state.tab = tab;
                                    cx.notify();
                                }))
                                .child(tab.label())
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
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
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div()
                            .id("acct-cycle")
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(11.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(c(p.surface_alt))
                            .border_1()
                            .border_color(c(p.border))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(p.surface_hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.cycle_account();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c(p.text))
                                    .child(acct.label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c(p.text_muted))
                                    .child(acct.transport),
                            ),
                    )
                    .child(
                        div()
                            .id("toggle-conn")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(c(p.surface_alt))
                            .border_1()
                            .border_color(c(p.border))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(p.surface_hover)))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(p.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.toggle_connection();
                                cx.notify();
                            }))
                            .child(if connected { "Disconnect" } else { "Connect" }),
                    )
                    .child(
                        div()
                            .id("toggle-theme")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(c(p.surface_alt))
                            .border_1()
                            .border_color(c(p.border))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(p.surface_hover)))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(p.text))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.theme = this.state.theme.toggle();
                                cx.notify();
                            }))
                            .child(theme_label),
                    ),
            )
    }

    fn render_phone_rail(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let active_call = self.state.active_call.clone();
        let dial_display = if self.state.dial_input.is_empty() {
            "Enter number or SIP URI...".to_string()
        } else {
            self.state.dial_input.clone()
        };
        let dial_empty = self.state.dial_input.is_empty();
        let can_call = self.state.connected && !dial_empty && active_call.is_none();

        div()
            .id("phone-rail")
            .flex()
            .flex_col()
            .w(px(304.0))
            .h_full()
            .p(px(16.0))
            .gap(px(14.0))
            .bg(c(p.surface))
            .border_r_1()
            .border_color(c(p.border))
            .overflow_y_scroll()
            .when_some(active_call, |el, call| {
                let is_muted = call.muted;
                let is_held = call.phase == CallPhase::Held;
                let is_incoming = call.phase == CallPhase::Incoming;
                let card_bg = if is_muted {
                    c(p.danger_soft)
                } else if is_held || is_incoming {
                    c(p.warn_soft)
                } else {
                    c(p.accent_soft)
                };
                let card_border = if is_muted {
                    c(p.danger)
                } else if is_held || is_incoming {
                    c(p.warn)
                } else {
                    c(p.accent)
                };
                let initials: String = call
                    .peer_name
                    .split_whitespace()
                    .filter_map(|w| w.chars().next())
                    .take(2)
                    .collect();

                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(card_bg)
                        .border_1()
                        .border_color(card_border)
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
                                        .size(px(38.0))
                                        .rounded(px(999.0))
                                        .bg(c(p.surface))
                                        .border_1()
                                        .border_color(card_border)
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(c(p.text))
                                        .child(initials),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(c(p.text))
                                                .child(call.peer_name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(c(p.text_secondary))
                                                .child(call.peer_uri.clone()),
                                        ),
                                ),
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
                                        .text_color(c(p.text))
                                        .child(call.duration.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_held || is_incoming {
                                            c(p.warn)
                                        } else {
                                            c(p.accent_text)
                                        })
                                        .child(call.phase.label()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(c(p.text_secondary))
                                .child(call.codec),
                        )
                        .when(is_muted, |el| {
                            el.child(
                                div()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(c(p.danger))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .child("Microphone muted"),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .when(is_incoming, |el| {
                                    el.child(
                                        div()
                                            .id("btn-answer")
                                            .flex_1()
                                            .flex()
                                            .justify_center()
                                            .py(px(8.0))
                                            .rounded(px(8.0))
                                            .bg(c(p.accent))
                                            .hover(|s| s.bg(c(p.accent_hover)))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xffffff))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.state.answer_call();
                                                cx.notify();
                                            }))
                                            .child("Answer"),
                                    )
                                })
                                .when(!is_incoming, |el| {
                                    el.child(
                                        div()
                                            .id("btn-mute")
                                            .flex_1()
                                            .flex()
                                            .justify_center()
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .bg(if is_muted {
                                                c(p.danger)
                                            } else {
                                                c(p.surface)
                                            })
                                            .border_1()
                                            .border_color(if is_muted {
                                                c(p.danger)
                                            } else {
                                                c(p.border)
                                            })
                                            .cursor_pointer()
                                            .hover(|s| s.bg(c(p.surface_hover)))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_muted {
                                                rgb(0xffffff)
                                            } else {
                                                c(p.text)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.state.toggle_mute();
                                                cx.notify();
                                            }))
                                            .child(if is_muted { "Unmute" } else { "Mute" }),
                                    )
                                    .child(
                                        div()
                                            .id("btn-hold")
                                            .flex_1()
                                            .flex()
                                            .justify_center()
                                            .py(px(7.0))
                                            .rounded(px(8.0))
                                            .bg(if is_held {
                                                c(p.warn)
                                            } else {
                                                c(p.surface)
                                            })
                                            .border_1()
                                            .border_color(if is_held {
                                                c(p.warn)
                                            } else {
                                                c(p.border)
                                            })
                                            .cursor_pointer()
                                            .hover(|s| s.bg(c(p.surface_hover)))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_held {
                                                rgb(0xffffff)
                                            } else {
                                                c(p.text)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.state.toggle_hold();
                                                cx.notify();
                                            }))
                                            .child(if is_held { "Resume" } else { "Hold" }),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("btn-hangup")
                                .flex()
                                .justify_center()
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(c(p.danger))
                                .hover(|s| s.bg(c(p.danger_hover)))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.hangup_call();
                                    cx.notify();
                                }))
                                .child(if is_incoming { "Decline" } else { "Hang up" }),
                        ),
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
                            .text_color(c(p.text_muted))
                            .child("DIALER"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .rounded(px(9.0))
                                    .bg(c(p.surface_alt))
                                    .border_1()
                                    .border_color(c(p.border))
                                    .text_sm()
                                    .text_color(if dial_empty {
                                        c(p.text_muted)
                                    } else {
                                        c(p.text)
                                    })
                                    .child(dial_display),
                            )
                            .child(
                                div()
                                    .id("btn-backspace")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(36.0))
                                    .rounded(px(9.0))
                                    .bg(c(p.surface_alt))
                                    .border_1()
                                    .border_color(c(p.border))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(c(p.surface_hover)))
                                    .text_sm()
                                    .text_color(c(p.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.backspace();
                                        cx.notify();
                                    }))
                                    .child("<"),
                            ),
                    ),
            )
            .child(
                div().flex().flex_col().gap(px(6.0)).children(
                    (0..4).map(|row| {
                        div().flex().gap(px(6.0)).children((0..3).map(|col| {
                            let (digit, letters) = DIALPAD_KEYS[row * 3 + col];
                            div()
                                .id(SharedString::from(format!("key-{digit}")))
                                .flex_1()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .h(px(46.0))
                                .rounded(px(10.0))
                                .bg(c(p.surface_alt))
                                .border_1()
                                .border_color(c(p.border_subtle))
                                .cursor_pointer()
                                .hover(|s| s.bg(c(p.surface_hover)).border_color(c(p.border)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state.press_digit(digit);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(c(p.text))
                                        .child(digit),
                                )
                                .when(!letters.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(9.0))
                                            .text_color(c(p.text_muted))
                                            .child(letters),
                                    )
                                })
                        }))
                    }),
                ),
            )
            .when(self.state.active_call.is_none(), |el| {
                el.child(
                    div()
                        .id("btn-call")
                        .flex()
                        .justify_center()
                        .py(px(10.0))
                        .rounded(px(10.0))
                        .bg(if can_call {
                            c(p.accent)
                        } else {
                            c(p.surface_alt)
                        })
                        .when(can_call, |s| s.cursor_pointer().hover(|h| h.bg(c(p.accent_hover))))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if can_call {
                            rgb(0xffffff)
                        } else {
                            c(p.text_muted)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.start_dial();
                            cx.notify();
                        }))
                        .child("Start Call"),
                )
            })
            .child(div().h(px(1.0)).bg(c(p.border_subtle)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(p.text_muted))
                            .child("RECENT CALLS"),
                    )
                    .children(self.state.recent_calls.iter().enumerate().map(|(i, call)| {
                        let number = call.number;
                        div()
                            .id(SharedString::from(format!("recent-{i}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(p.surface_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.dial_input = number.to_string();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(c(p.text))
                                            .child(call.peer_name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(c(p.text_muted))
                                            .child(format!("{} · {}", call.direction, call.duration)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c(p.text_muted))
                                    .child(call.when),
                            )
                    })),
            )
    }

    fn render_inspector(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered = self.state.filtered_logs();
        let selected_id = self.state.selected_log;
        let selected_entry = self.state.selected_log_entry().cloned();
        let total = self.state.logs.len();
        let shown = filtered.len();
        let current_filter = self.state.log_filter;

        div()
            .flex_1()
            .flex()
            .flex_col()
            .h_full()
            .p(px(18.0))
            .gap(px(12.0))
            .bg(c(p.bg))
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
                                    .text_color(c(p.text))
                                    .child("SIP Traffic Inspector"),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(c(p.surface_alt))
                                    .border_1()
                                    .border_color(c(p.border))
                                    .text_xs()
                                    .text_color(c(p.text_secondary))
                                    .child(format!("{shown} / {total}")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("btn-sim-in")
                                    .px(px(11.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(c(p.inbound_soft))
                                    .border_1()
                                    .border_color(c(p.inbound))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c(p.inbound))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.simulate_incoming();
                                        cx.notify();
                                    }))
                                    .child("Simulate Incoming"),
                            )
                            .child(
                                div()
                                    .id("btn-clear-logs")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(c(p.surface))
                                    .border_1()
                                    .border_color(c(p.border))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(c(p.surface_hover)))
                                    .text_xs()
                                    .text_color(c(p.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.clear_logs();
                                        cx.notify();
                                    }))
                                    .child("Clear"),
                            ),
                    ),
            )
            .child(div().flex().items_center().gap(px(6.0)).children(
                LogFilter::ALL.into_iter().map(|filter| {
                    let active = filter == current_filter;
                    div()
                        .id(SharedString::from(format!("flt-{}", filter.label())))
                        .px(px(11.0))
                        .py(px(5.0))
                        .rounded(px(999.0))
                        .bg(if active {
                            c(p.accent_soft)
                        } else {
                            c(p.surface)
                        })
                        .border_1()
                        .border_color(if active { c(p.accent) } else { c(p.border) })
                        .cursor_pointer()
                        .hover(|s| s.bg(c(p.surface_hover)))
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            c(p.accent_text)
                        } else {
                            c(p.text_secondary)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.log_filter = filter;
                            cx.notify();
                        }))
                        .child(filter.label())
                }),
            ))
            .child(
                div()
                    .id("log-list")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .rounded(px(12.0))
                    .bg(c(p.surface))
                    .border_1()
                    .border_color(c(p.border))
                    .overflow_y_scroll()
                    .children(filtered.into_iter().map(|entry| {
                        let id = entry.id;
                        let is_selected = id == selected_id;
                        let (badge_bg, badge_fg) = match entry.dir {
                            LogDirection::In => (c(p.inbound_soft), c(p.inbound)),
                            LogDirection::Out => (c(p.accent_soft), c(p.accent_text)),
                            LogDirection::Sys => (c(p.surface_alt), c(p.text_muted)),
                        };
                        let summary_color = if entry.response_code >= 400 {
                            c(p.danger)
                        } else if entry.response_code >= 300 {
                            c(p.warn)
                        } else if entry.response_code >= 200 {
                            c(p.accent_text)
                        } else if entry.dir == LogDirection::Sys {
                            c(p.text_muted)
                        } else {
                            c(p.text)
                        };

                        div()
                            .id(SharedString::from(format!("log-row-{id}")))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(12.0))
                            .py(px(8.0))
                            .bg(if is_selected {
                                c(p.selected)
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .border_b_1()
                            .border_color(c(p.border_subtle))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(p.surface_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.selected_log = id;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(88.0))
                                    .text_xs()
                                    .text_color(c(p.text_muted))
                                    .child(entry.time.clone()),
                            )
                            .child(
                                div()
                                    .w(px(40.0))
                                    .flex()
                                    .justify_center()
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(badge_bg)
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(badge_fg)
                                    .child(entry.dir.label()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(summary_color)
                                    .child(entry.summary.clone()),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(c(p.surface_alt))
                                    .text_size(px(10.0))
                                    .text_color(c(p.text_muted))
                                    .child(entry.transport),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h(px(210.0))
                    .rounded(px(12.0))
                    .bg(c(p.code_bg))
                    .border_1()
                    .border_color(c(p.border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(12.0))
                            .py(px(8.0))
                            .border_b_1()
                            .border_color(c(p.border_subtle))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c(p.text))
                                    .child(
                                        selected_entry
                                            .as_ref()
                                            .map(|e| e.summary.clone())
                                            .unwrap_or_else(|| "No message selected".into()),
                                    ),
                            )
                            .when_some(selected_entry.as_ref(), |el, e| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(c(p.text_muted))
                                        .child(format!("Call-ID: {}", e.call_id)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("raw-sip")
                            .flex_1()
                            .p(px(12.0))
                            .overflow_y_scroll()
                            .text_xs()
                            .text_color(c(p.text_secondary))
                            .child(
                                selected_entry
                                    .map(|e| e.raw)
                                    .unwrap_or_else(|| "Select a SIP packet to inspect headers & SDP.".into()),
                            ),
                    ),
            )
    }

    fn render_secondary_tab(&self, p: Palette) -> impl IntoElement {
        let title = self.state.tab.label();
        let subtitle = match self.state.tab {
            Tab::History => "200 ended calls stored locally · searchable & exportable to JSON",
            Tab::Settings => "Multi-account SIP profiles · TLS/SRTP · custom headers · OS credential store",
            Tab::AiAccess => "Local loopback MCP bridge · bearer token auth · 11 call & diagnostic tools",
            Tab::Workspace => "",
        };

        div()
            .flex_1()
            .flex()
            .flex_col()
            .p(px(28.0))
            .gap(px(16.0))
            .bg(c(p.bg))
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c(p.text))
                    .child(title),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(c(p.text_secondary))
                    .child(subtitle),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(c(p.surface))
                    .border_1()
                    .border_color(c(p.border))
                    .children(self.state.accounts.iter().map(|acct| {
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(c(p.surface_alt))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(c(p.text))
                                            .child(acct.label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(c(p.text_secondary))
                                            .child(format!("{} · {}", acct.identity, acct.server)),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(999.0))
                                    .bg(if acct.registered {
                                        c(p.accent_soft)
                                    } else {
                                        c(p.warn_soft)
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if acct.registered {
                                        c(p.accent_text)
                                    } else {
                                        c(p.warn)
                                    })
                                    .child(if acct.registered { "Registered" } else { "Standby" }),
                            )
                    })),
            )
    }
}

impl Render for ZagSipGpui {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.state.palette();
        let is_workspace = self.state.tab == Tab::Workspace;

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(c(p.bg))
            .text_color(c(p.text))
            .child(self.render_header(p, cx))
            .child(if is_workspace {
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    .child(self.render_phone_rail(p, cx))
                    .child(self.render_inspector(p, cx))
                    .into_any_element()
            } else {
                self.render_secondary_tab(p).into_any_element()
            })
    }
}

fn main() {
    gpui_ce_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1140.0), px(740.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| ZagSipGpui::new()),
        )
        .expect("open gpui window");
        cx.activate(true);
    });
}
