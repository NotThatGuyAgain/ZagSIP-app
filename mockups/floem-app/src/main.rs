use floem::kurbo::Size;
use floem::peniko::Color;
use floem::prelude::*;
use floem::reactive::create_effect;
use floem::style::{AlignItems, CursorStyle, FlexDirection, JustifyContent};
use floem::text::Weight;
use floem::views::{
    container, dyn_container, dyn_stack, empty, h_stack, h_stack_from_iter, label, scroll,
    text_input, v_stack, v_stack_from_iter,
};
use floem::window::WindowConfig;
use zagsip_mockup_shared::{
    CallPhase, LogDirection, LogFilter, MockupState, Rgb, Tab, DIALPAD_KEYS,
};

fn c(rgb: Rgb) -> Color {
    Color::rgb8(rgb.0, rgb.1, rgb.2)
}

fn app_view() -> impl IntoView {
    let state = RwSignal::new(MockupState::new());
    let dial_buf = RwSignal::new(String::new());
    let search_buf = RwSignal::new(String::new());

    // Keep shared MockupState synced when user types into Floem's text_inputs
    create_effect(move |_| {
        let val = dial_buf.get();
        state.update(|s| s.dial_input = val);
    });
    create_effect(move |_| {
        let val = search_buf.get();
        state.update(|s| s.search_query = val);
    });

    let header = h_stack((
        h_stack((
            // Brand
            h_stack((
                container(
                    label(|| "Z")
                        .style(|s| s.color(Color::WHITE).font_size(14.0).font_weight(Weight::BOLD)),
                )
                .style(move |s| {
                    let p = state.get().palette();
                    s.size(30.0, 30.0)
                        .items_center()
                        .justify_center()
                        .border_radius(9.0)
                        .background(c(p.accent))
                }),
                label(|| "ZagSIP").style(move |s| {
                    let p = state.get().palette();
                    s.font_size(16.0)
                        .font_weight(Weight::SEMIBOLD)
                        .color(c(p.text))
                }),
                label(|| "Floem").style(move |s| {
                    let p = state.get().palette();
                    s.padding_horiz(8.0)
                        .padding_vert(2.0)
                        .border_radius(5.0)
                        .background(c(p.inbound_soft))
                        .color(c(p.inbound))
                        .font_size(11.0)
                        .font_weight(Weight::SEMIBOLD)
                }),
            ))
            .style(|s| s.items_center().gap(9.0)),
            // Nav tabs
            h_stack_from_iter(Tab::ALL.into_iter().map(|tab| {
                label(move || tab.label())
                    .on_click_stop(move |_| state.update(|s| s.tab = tab))
                    .style(move |s| {
                        let st = state.get();
                        let p = st.palette();
                        let active = st.tab == tab;
                        s.padding_horiz(12.0)
                            .padding_vert(6.0)
                            .border_radius(7.0)
                            .font_size(13.0)
                            .font_weight(if active {
                                Weight::SEMIBOLD
                            } else {
                                Weight::MEDIUM
                            })
                            .color(if active {
                                c(p.text)
                            } else {
                                c(p.text_secondary)
                            })
                            .background(if active {
                                c(p.surface_alt)
                            } else {
                                Color::TRANSPARENT
                            })
                            .cursor(CursorStyle::Pointer)
                            .hover(|s| s.background(c(p.surface_hover)))
                    })
            }))
            .style(|s| s.items_center().gap(4.0)),
        ))
        .style(|s| s.items_center().gap(20.0)),
        // Right controls
        h_stack((
            // Status badge
            label(move || {
                let st = state.get();
                let acct = st.current_account();
                if !st.connected {
                    "Offline"
                } else if acct.registered {
                    "● Registered"
                } else {
                    "● Registering"
                }
            })
            .style(move |s| {
                let st = state.get();
                let p = st.palette();
                let acct = st.current_account();
                let (bg, fg) = if !st.connected {
                    (c(p.surface_alt), c(p.text_muted))
                } else if acct.registered {
                    (c(p.accent_soft), c(p.accent_text))
                } else {
                    (c(p.warn_soft), c(p.warn))
                };
                s.padding_horiz(10.0)
                    .padding_vert(4.0)
                    .border_radius(99.0)
                    .background(bg)
                    .color(fg)
                    .font_size(11.5)
                    .font_weight(Weight::SEMIBOLD)
            }),
            // Account switcher
            label(move || {
                let st = state.get();
                let acct = st.current_account();
                format!("{} · {}", acct.label, acct.transport)
            })
            .on_click_stop(move |_| state.update(|s| s.cycle_account()))
            .style(move |s| {
                let p = state.get().palette();
                s.padding_horiz(11.0)
                    .padding_vert(5.0)
                    .border_radius(8.0)
                    .background(c(p.surface_alt))
                    .border(1.0)
                    .border_color(c(p.border))
                    .color(c(p.text))
                    .font_size(12.0)
                    .font_weight(Weight::SEMIBOLD)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(c(p.surface_hover)))
            }),
            // Connect / Disconnect
            label(move || {
                if state.get().connected {
                    "Disconnect"
                } else {
                    "Connect"
                }
            })
            .on_click_stop(move |_| state.update(|s| s.toggle_connection()))
            .style(move |s| {
                let p = state.get().palette();
                s.padding_horiz(10.0)
                    .padding_vert(5.0)
                    .border_radius(8.0)
                    .background(c(p.surface_alt))
                    .border(1.0)
                    .border_color(c(p.border))
                    .color(c(p.text_secondary))
                    .font_size(12.0)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(c(p.surface_hover)))
            }),
            // Theme toggle
            label(move || state.get().theme.label())
                .on_click_stop(move |_| state.update(|s| s.theme = s.theme.toggle()))
                .style(move |s| {
                    let p = state.get().palette();
                    s.padding_horiz(10.0)
                        .padding_vert(5.0)
                        .border_radius(8.0)
                        .background(c(p.surface_alt))
                        .border(1.0)
                        .border_color(c(p.border))
                        .color(c(p.text))
                        .font_size(12.0)
                        .cursor(CursorStyle::Pointer)
                        .hover(|s| s.background(c(p.surface_hover)))
                }),
        ))
        .style(|s| s.items_center().gap(8.0)),
    ))
    .style(move |s| {
        let p = state.get().palette();
        s.width_full()
            .height(56.0)
            .padding_horiz(18.0)
            .items_center()
            .justify_between()
            .background(c(p.surface))
            .border_bottom(1.0)
            .border_color(c(p.border))
    });

    // Active call card (reactive)
    let call_card = dyn_container(
        move || state.get().active_call,
        move |call_opt| {
            let Some(call) = call_opt else {
                return empty().into_any();
            };
            let is_muted = call.muted;
            let is_held = call.phase == CallPhase::Held;
            let is_incoming = call.phase == CallPhase::Incoming;
            let initials: String = call
                .peer_name
                .split_whitespace()
                .filter_map(|w| w.chars().next())
                .take(2)
                .collect();
            let peer_name = call.peer_name.clone();
            let peer_uri = call.peer_uri.clone();
            let duration = call.duration.clone();
            let phase_label = call.phase.label();
            let codec = call.codec;

            let actions = if is_incoming {
                label(|| "Answer")
                    .on_click_stop(move |_| state.update(|s| s.answer_call()))
                    .style(move |s| {
                        let p = state.get().palette();
                        s.width_full()
                            .padding_vert(8.0)
                            .justify_center()
                            .border_radius(8.0)
                            .background(c(p.accent))
                            .color(Color::WHITE)
                            .font_size(12.0)
                            .font_weight(Weight::SEMIBOLD)
                            .cursor(CursorStyle::Pointer)
                            .hover(|s| s.background(c(p.accent_hover)))
                    })
                    .into_any()
            } else {
                h_stack((
                    label(move || if is_muted { "Unmute" } else { "Mute" })
                        .on_click_stop(move |_| state.update(|s| s.toggle_mute()))
                        .style(move |s| {
                            let p = state.get().palette();
                            s.flex_grow(1.0_f32)
                                .flex_basis(0.0)
                                .padding_vert(7.0)
                                .justify_center()
                                .border_radius(8.0)
                                .background(if is_muted { c(p.danger) } else { c(p.surface) })
                                .border(1.0)
                                .border_color(if is_muted { c(p.danger) } else { c(p.border) })
                                .color(if is_muted { Color::WHITE } else { c(p.text) })
                                .font_size(12.0)
                                .font_weight(Weight::SEMIBOLD)
                                .cursor(CursorStyle::Pointer)
                        }),
                    label(move || if is_held { "Resume" } else { "Hold" })
                        .on_click_stop(move |_| state.update(|s| s.toggle_hold()))
                        .style(move |s| {
                            let p = state.get().palette();
                            s.flex_grow(1.0_f32)
                                .flex_basis(0.0)
                                .padding_vert(7.0)
                                .justify_center()
                                .border_radius(8.0)
                                .background(if is_held { c(p.warn) } else { c(p.surface) })
                                .border(1.0)
                                .border_color(if is_held { c(p.warn) } else { c(p.border) })
                                .color(if is_held { Color::WHITE } else { c(p.text) })
                                .font_size(12.0)
                                .font_weight(Weight::SEMIBOLD)
                                .cursor(CursorStyle::Pointer)
                        }),
                ))
                .style(|s| s.width_full().gap(8.0))
                .into_any()
            };

            let mute_badge = if is_muted {
                label(|| "Microphone muted")
                    .style(move |s| {
                        let p = state.get().palette();
                        s.width_full()
                            .padding_horiz(8.0)
                            .padding_vert(4.0)
                            .border_radius(6.0)
                            .background(c(p.danger))
                            .color(Color::WHITE)
                            .font_size(11.0)
                            .font_weight(Weight::SEMIBOLD)
                    })
                    .into_any()
            } else {
                empty().into_any()
            };

            v_stack((
                h_stack((
                    container(
                        label(move || initials.clone()).style(move |s| {
                            let p = state.get().palette();
                            s.font_size(13.0)
                                .font_weight(Weight::BOLD)
                                .color(c(p.text))
                        }),
                    )
                    .style(move |s| {
                        let p = state.get().palette();
                        let border = if is_muted {
                            c(p.danger)
                        } else if is_held || is_incoming {
                            c(p.warn)
                        } else {
                            c(p.accent)
                        };
                        s.size(38.0, 38.0)
                            .items_center()
                            .justify_center()
                            .border_radius(99.0)
                            .background(c(p.surface))
                            .border(1.0)
                            .border_color(border)
                    }),
                    v_stack((
                        label(move || peer_name.clone()).style(move |s| {
                            let p = state.get().palette();
                            s.font_size(15.0)
                                .font_weight(Weight::SEMIBOLD)
                                .color(c(p.text))
                        }),
                        label(move || peer_uri.clone()).style(move |s| {
                            let p = state.get().palette();
                            s.font_size(11.5).color(c(p.text_secondary))
                        }),
                    ))
                    .style(|s| s.gap(2.0)),
                ))
                .style(|s| s.items_center().gap(10.0)),
                h_stack((
                    label(move || duration.clone()).style(move |s| {
                        let p = state.get().palette();
                        s.font_size(26.0)
                            .font_weight(Weight::BOLD)
                            .font_family("monospace".to_string())
                            .color(c(p.text))
                    }),
                    label(move || phase_label).style(move |s| {
                        let p = state.get().palette();
                        s.font_size(12.0)
                            .font_weight(Weight::SEMIBOLD)
                            .color(if is_held || is_incoming {
                                c(p.warn)
                            } else {
                                c(p.accent_text)
                            })
                    }),
                ))
                .style(|s| s.width_full().items_center().justify_between()),
                label(move || codec).style(move |s| {
                    let p = state.get().palette();
                    s.font_size(11.0).color(c(p.text_secondary))
                }),
                mute_badge,
                actions,
                label(move || if is_incoming { "Decline" } else { "Hang up" })
                    .on_click_stop(move |_| state.update(|s| s.hangup_call()))
                    .style(move |s| {
                        let p = state.get().palette();
                        s.width_full()
                            .padding_vert(8.0)
                            .justify_center()
                            .border_radius(8.0)
                            .background(c(p.danger))
                            .color(Color::WHITE)
                            .font_size(12.0)
                            .font_weight(Weight::SEMIBOLD)
                            .cursor(CursorStyle::Pointer)
                            .hover(|s| s.background(c(p.danger_hover)))
                    }),
            ))
            .style(move |s| {
                let p = state.get().palette();
                let (bg, border) = if is_muted {
                    (c(p.danger_soft), c(p.danger))
                } else if is_held || is_incoming {
                    (c(p.warn_soft), c(p.warn))
                } else {
                    (c(p.accent_soft), c(p.accent))
                };
                s.width_full()
                    .padding(14.0)
                    .gap(9.0)
                    .border_radius(12.0)
                    .background(bg)
                    .border(1.0)
                    .border_color(border)
            })
            .into_any()
        },
    );

    // Keypad 3x4
    let keypad = v_stack_from_iter((0..4).map(|row| {
        h_stack_from_iter((0..3).map(move |col| {
            let (digit, letters) = DIALPAD_KEYS[row * 3 + col];
            v_stack((
                label(move || digit).style(move |s| {
                    let p = state.get().palette();
                    s.font_size(15.0)
                        .font_weight(Weight::SEMIBOLD)
                        .color(c(p.text))
                }),
                label(move || letters).style(move |s| {
                    let p = state.get().palette();
                    s.font_size(9.0).color(c(p.text_muted))
                }),
            ))
            .on_click_stop(move |_| {
                if state.get_untracked().active_call.is_some() {
                    state.update(|s| s.press_digit(digit));
                } else {
                    dial_buf.update(|b| b.push_str(digit));
                }
            })
            .style(move |s| {
                let p = state.get().palette();
                s.flex_grow(1.0_f32)
                    .flex_basis(0.0)
                    .height(46.0)
                    .items_center()
                    .justify_center()
                    .border_radius(10.0)
                    .background(c(p.surface_alt))
                    .border(1.0)
                    .border_color(c(p.border_subtle))
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(c(p.surface_hover)).border_color(c(p.border)))
            })
        }))
        .style(|s| s.width_full().gap(6.0))
    }))
    .style(|s| s.width_full().gap(6.0));

    let dial_btn = dyn_container(
        move || state.get().active_call.is_some(),
        move |has_call| {
            if has_call {
                return empty().into_any();
            }
            label(|| "Start Call")
                .on_click_stop(move |_| state.update(|s| s.start_dial()))
                .style(move |s| {
                    let st = state.get();
                    let p = st.palette();
                    let can_call = st.connected && !st.dial_input.trim().is_empty();
                    s.width_full()
                        .padding_vert(10.0)
                        .justify_center()
                        .border_radius(10.0)
                        .background(if can_call {
                            c(p.accent)
                        } else {
                            c(p.surface_alt)
                        })
                        .color(if can_call {
                            Color::WHITE
                        } else {
                            c(p.text_muted)
                        })
                        .font_size(13.5)
                        .font_weight(Weight::SEMIBOLD)
                        .cursor(if can_call {
                            CursorStyle::Pointer
                        } else {
                            CursorStyle::Default
                        })
                })
                .into_any()
        },
    );

    let recent_calls = state.get_untracked().recent_calls;
    let recents_view = v_stack_from_iter(recent_calls.into_iter().map(|call| {
        h_stack((
            v_stack((
                label(move || call.peer_name).style(move |s| {
                    let p = state.get().palette();
                    s.font_size(12.5)
                        .font_weight(Weight::MEDIUM)
                        .color(c(p.text))
                }),
                label(move || format!("{} · {}", call.direction, call.duration)).style(move |s| {
                    let p = state.get().palette();
                    s.font_size(10.5).color(c(p.text_muted))
                }),
            ))
            .style(|s| s.gap(1.0)),
            label(move || call.when).style(move |s| {
                let p = state.get().palette();
                s.font_size(11.0).color(c(p.text_muted))
            }),
        ))
        .on_click_stop(move |_| dial_buf.set(call.number.to_string()))
        .style(move |s| {
            let p = state.get().palette();
            s.width_full()
                .padding_horiz(9.0)
                .padding_vert(6.0)
                .border_radius(8.0)
                .items_center()
                .justify_between()
                .cursor(CursorStyle::Pointer)
                .hover(|s| s.background(c(p.surface_hover)))
        })
    }))
    .style(|s| s.width_full().gap(4.0));

    let phone_rail = scroll(
        v_stack((
            call_card,
            label(|| "DIALER").style(move |s| {
                let p = state.get().palette();
                s.font_size(11.0)
                    .font_weight(Weight::SEMIBOLD)
                    .color(c(p.text_muted))
            }),
            h_stack((
                text_input(dial_buf)
                    .placeholder("Number or SIP URI...")
                    .style(move |s| {
                        let p = state.get().palette();
                        s.flex_grow(1.0_f32)
                            .flex_basis(0.0)
                            .padding(8.0)
                            .border_radius(8.0)
                            .background(c(p.surface_alt))
                            .border(1.0)
                            .border_color(c(p.border))
                            .color(c(p.text))
                            .font_size(13.5)
                    }),
                label(|| "<")
                    .on_click_stop(move |_| {
                        dial_buf.update(|b| {
                            b.pop();
                        });
                    })
                    .style(move |s| {
                        let p = state.get().palette();
                        s.size(36.0, 36.0)
                            .items_center()
                            .justify_center()
                            .border_radius(8.0)
                            .background(c(p.surface_alt))
                            .border(1.0)
                            .border_color(c(p.border))
                            .color(c(p.text_secondary))
                            .cursor(CursorStyle::Pointer)
                            .hover(|s| s.background(c(p.surface_hover)))
                    }),
            ))
            .style(|s| s.width_full().gap(6.0).items_center()),
            keypad,
            dial_btn,
            empty().style(move |s| {
                let p = state.get().palette();
                s.width_full().height(1.0).background(c(p.border_subtle))
            }),
            label(|| "RECENT CALLS").style(move |s| {
                let p = state.get().palette();
                s.font_size(11.0)
                    .font_weight(Weight::SEMIBOLD)
                    .color(c(p.text_muted))
            }),
            recents_view,
        ))
        .style(|s| s.width_full().padding(16.0).gap(12.0)),
    )
    .style(move |s| {
        let p = state.get().palette();
        s.width(304.0)
            .height_full()
            .background(c(p.surface))
            .border_right(1.0)
            .border_color(c(p.border))
    });

    // SIP Inspector
    let log_list = scroll(
        dyn_stack(
            move || {
                state
                    .get()
                    .filtered_logs()
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>()
            },
            |entry| entry.id,
            move |entry| {
                let id = entry.id;
                let dir = entry.dir;
                let code = entry.response_code;
                let time = entry.time;
                let summary = entry.summary;
                let transport = entry.transport;

                h_stack((
                    label(move || time.clone()).style(move |s| {
                        let p = state.get().palette();
                        s.width(88.0)
                            .font_size(11.0)
                            .font_family("monospace".to_string())
                            .color(c(p.text_muted))
                    }),
                    label(move || dir.label()).style(move |s| {
                        let p = state.get().palette();
                        let (bg, fg) = match dir {
                            LogDirection::In => (c(p.inbound_soft), c(p.inbound)),
                            LogDirection::Out => (c(p.accent_soft), c(p.accent_text)),
                            LogDirection::Sys => (c(p.surface_alt), c(p.text_muted)),
                        };
                        s.width(40.0)
                            .padding_vert(2.0)
                            .justify_center()
                            .border_radius(5.0)
                            .background(bg)
                            .color(fg)
                            .font_size(10.0)
                            .font_weight(Weight::BOLD)
                    }),
                    label(move || summary.clone()).style(move |s| {
                        let p = state.get().palette();
                        let fg = if code >= 400 {
                            c(p.danger)
                        } else if code >= 300 {
                            c(p.warn)
                        } else if code >= 200 {
                            c(p.accent_text)
                        } else if dir == LogDirection::Sys {
                            c(p.text_muted)
                        } else {
                            c(p.text)
                        };
                        s.flex_grow(1.0_f32)
                            .flex_basis(0.0)
                            .font_size(12.0)
                            .font_weight(Weight::MEDIUM)
                            .color(fg)
                    }),
                    label(move || transport).style(move |s| {
                        let p = state.get().palette();
                        s.padding_horiz(6.0)
                            .padding_vert(2.0)
                            .border_radius(4.0)
                            .background(c(p.surface_alt))
                            .color(c(p.text_muted))
                            .font_size(10.0)
                    }),
                ))
                .on_click_stop(move |_| state.update(|s| s.selected_log = id))
                .style(move |s| {
                    let st = state.get();
                    let p = st.palette();
                    let selected = st.selected_log == id;
                    s.width_full()
                        .padding_horiz(12.0)
                        .padding_vert(8.0)
                        .gap(10.0)
                        .items_center()
                        .background(if selected {
                            c(p.selected)
                        } else {
                            Color::TRANSPARENT
                        })
                        .border_bottom(1.0)
                        .border_color(c(p.border_subtle))
                        .cursor(CursorStyle::Pointer)
                        .hover(|s| s.background(c(p.surface_hover)))
                })
            },
        )
        .style(|s| s.width_full().flex_direction(FlexDirection::Column)),
    )
    .style(move |s| {
        let p = state.get().palette();
        s.width_full()
            .flex_grow(1.0_f32)
            .flex_basis(0.0)
            .border_radius(12.0)
            .background(c(p.surface))
            .border(1.0)
            .border_color(c(p.border))
    });

    let raw_drawer = v_stack((
        h_stack((
            label(move || {
                state
                    .get()
                    .selected_log_entry()
                    .map(|e| e.summary.clone())
                    .unwrap_or_else(|| "No message selected".into())
            })
            .style(move |s| {
                let p = state.get().palette();
                s.font_size(12.0)
                    .font_weight(Weight::SEMIBOLD)
                    .color(c(p.text))
            }),
            label(move || {
                state
                    .get()
                    .selected_log_entry()
                    .map(|e| format!("Call-ID: {}", e.call_id))
                    .unwrap_or_default()
            })
            .style(move |s| {
                let p = state.get().palette();
                s.font_size(11.0)
                    .font_family("monospace".to_string())
                    .color(c(p.text_muted))
            }),
        ))
        .style(move |s| {
            let p = state.get().palette();
            s.width_full()
                .padding_horiz(12.0)
                .padding_vert(8.0)
                .items_center()
                .justify_between()
                .border_bottom(1.0)
                .border_color(c(p.border_subtle))
        }),
        scroll(
            label(move || {
                state
                    .get()
                    .selected_log_entry()
                    .map(|e| e.raw.clone())
                    .unwrap_or_else(|| "Select a SIP row to inspect raw headers & SDP.".into())
            })
            .style(move |s| {
                let p = state.get().palette();
                s.padding(12.0)
                    .font_size(11.5)
                    .font_family("monospace".to_string())
                    .color(c(p.text_secondary))
            }),
        )
        .style(|s| s.width_full().flex_grow(1.0_f32).flex_basis(0.0)),
    ))
    .style(move |s| {
        let p = state.get().palette();
        s.width_full()
            .height(205.0)
            .border_radius(12.0)
            .background(c(p.code_bg))
            .border(1.0)
            .border_color(c(p.border))
    });

    let inspector = v_stack((
        h_stack((
            h_stack((
                label(|| "SIP Traffic Inspector").style(move |s| {
                    let p = state.get().palette();
                    s.font_size(18.0)
                        .font_weight(Weight::SEMIBOLD)
                        .color(c(p.text))
                }),
                label(move || {
                    let st = state.get();
                    format!("{} / {}", st.filtered_logs().len(), st.logs.len())
                })
                .style(move |s| {
                    let p = state.get().palette();
                    s.padding_horiz(9.0)
                        .padding_vert(2.0)
                        .border_radius(99.0)
                        .background(c(p.surface_alt))
                        .border(1.0)
                        .border_color(c(p.border))
                        .color(c(p.text_secondary))
                        .font_size(11.5)
                }),
            ))
            .style(|s| s.items_center().gap(10.0)),
            h_stack((
                label(|| "Simulate Incoming")
                    .on_click_stop(move |_| state.update(|s| s.simulate_incoming()))
                    .style(move |s| {
                        let p = state.get().palette();
                        s.padding_horiz(11.0)
                            .padding_vert(5.0)
                            .border_radius(7.0)
                            .background(c(p.inbound_soft))
                            .border(1.0)
                            .border_color(c(p.inbound))
                            .color(c(p.inbound))
                            .font_size(12.0)
                            .font_weight(Weight::SEMIBOLD)
                            .cursor(CursorStyle::Pointer)
                    }),
                label(|| "Clear")
                    .on_click_stop(move |_| state.update(|s| s.clear_logs()))
                    .style(move |s| {
                        let p = state.get().palette();
                        s.padding_horiz(10.0)
                            .padding_vert(5.0)
                            .border_radius(7.0)
                            .background(c(p.surface))
                            .border(1.0)
                            .border_color(c(p.border))
                            .color(c(p.text_secondary))
                            .font_size(12.0)
                            .cursor(CursorStyle::Pointer)
                            .hover(|s| s.background(c(p.surface_hover)))
                    }),
            ))
            .style(|s| s.items_center().gap(8.0)),
        ))
        .style(|s| s.width_full().items_center().justify_between()),
        h_stack((
            h_stack_from_iter(LogFilter::ALL.into_iter().map(|filter| {
                label(move || filter.label())
                    .on_click_stop(move |_| state.update(|s| s.log_filter = filter))
                    .style(move |s| {
                        let st = state.get();
                        let p = st.palette();
                        let active = st.log_filter == filter;
                        s.padding_horiz(11.0)
                            .padding_vert(5.0)
                            .border_radius(99.0)
                            .background(if active {
                                c(p.accent_soft)
                            } else {
                                c(p.surface)
                            })
                            .border(1.0)
                            .border_color(if active { c(p.accent) } else { c(p.border) })
                            .color(if active {
                                c(p.accent_text)
                            } else {
                                c(p.text_secondary)
                            })
                            .font_size(12.0)
                            .font_weight(if active {
                                Weight::SEMIBOLD
                            } else {
                                Weight::MEDIUM
                            })
                            .cursor(CursorStyle::Pointer)
                    })
            }))
            .style(|s| s.items_center().gap(6.0)),
            text_input(search_buf)
                .placeholder("Search SIP methods, Call-ID, headers...")
                .style(move |s| {
                    let p = state.get().palette();
                    s.flex_grow(1.0_f32)
                        .flex_basis(0.0)
                        .padding_horiz(10.0)
                        .padding_vert(6.0)
                        .border_radius(8.0)
                        .background(c(p.surface))
                        .border(1.0)
                        .border_color(c(p.border))
                        .color(c(p.text))
                        .font_size(12.5)
                }),
        ))
        .style(|s| s.width_full().gap(10.0).items_center()),
        log_list,
        raw_drawer,
    ))
    .style(move |s| {
        let p = state.get().palette();
        s.flex_grow(1.0_f32)
            .flex_basis(0.0)
            .height_full()
            .padding(18.0)
            .gap(12.0)
            .background(c(p.bg))
    });

    let workspace = h_stack((phone_rail, inspector))
        .style(|s| s.width_full().flex_grow(1.0_f32).flex_basis(0.0));

    let secondary = v_stack((
        label(move || state.get().tab.label()).style(move |s| {
            let p = state.get().palette();
            s.font_size(22.0).font_weight(Weight::BOLD).color(c(p.text))
        }),
        label(move || match state.get().tab {
            Tab::History => "200 ended calls stored locally · searchable & exportable to JSON",
            Tab::Settings => {
                "Multi-account SIP profiles · TLS/SRTP · custom headers · OS credential store"
            }
            Tab::AiAccess => {
                "Local loopback MCP bridge · bearer token auth · 11 call & diagnostic tools"
            }
            Tab::Workspace => "",
        })
        .style(move |s| {
            let p = state.get().palette();
            s.font_size(13.5).color(c(p.text_secondary))
        }),
        v_stack_from_iter(state.get_untracked().accounts.into_iter().map(|acct| {
            h_stack((
                v_stack((
                    label(move || acct.label).style(move |s| {
                        let p = state.get().palette();
                        s.font_size(14.0)
                            .font_weight(Weight::SEMIBOLD)
                            .color(c(p.text))
                    }),
                    label(move || format!("{} · {}", acct.identity, acct.server)).style(move |s| {
                        let p = state.get().palette();
                        s.font_size(12.0).color(c(p.text_secondary))
                    }),
                ))
                .style(|s| s.gap(2.0)),
                label(move || if acct.registered { "Registered" } else { "Standby" }).style(
                    move |s| {
                        let p = state.get().palette();
                        s.padding_horiz(10.0)
                            .padding_vert(4.0)
                            .border_radius(99.0)
                            .background(if acct.registered {
                                c(p.accent_soft)
                            } else {
                                c(p.warn_soft)
                            })
                            .color(if acct.registered {
                                c(p.accent_text)
                            } else {
                                c(p.warn)
                            })
                            .font_size(11.5)
                            .font_weight(Weight::SEMIBOLD)
                    },
                ),
            ))
            .style(move |s| {
                let p = state.get().palette();
                s.width_full()
                    .padding(12.0)
                    .border_radius(8.0)
                    .background(c(p.surface_alt))
                    .items_center()
                    .justify_between()
            })
        }))
        .style(move |s| {
            let p = state.get().palette();
            s.width_full()
                .padding(16.0)
                .gap(8.0)
                .border_radius(12.0)
                .background(c(p.surface))
                .border(1.0)
                .border_color(c(p.border))
        }),
    ))
    .style(move |s| {
        let p = state.get().palette();
        s.width_full()
            .flex_grow(1.0_f32)
            .flex_basis(0.0)
            .padding(28.0)
            .gap(14.0)
            .background(c(p.bg))
    });

    let body = container((
        workspace.style(move |s| {
            s.apply_if(state.get().tab != Tab::Workspace, |s| s.hide())
                .width_full()
                .height_full()
        }),
        secondary.style(move |s| {
            s.apply_if(state.get().tab == Tab::Workspace, |s| s.hide())
                .width_full()
                .height_full()
        }),
    ))
    .style(|s| {
        s.width_full()
            .flex_grow(1.0_f32)
            .flex_basis(0.0)
            .align_items(AlignItems::Stretch)
            .justify_content(JustifyContent::Start)
    });

    v_stack((header, body)).style(move |s| {
        let p = state.get().palette();
        s.size_full().background(c(p.bg))
    })
}

fn main() {
    let config = WindowConfig::default()
        .title("ZagSIP · Floem Mockup")
        .size(Size::new(1140.0, 740.0));
    floem::Application::new()
        .window(|_| app_view(), Some(config))
        .run();
}
