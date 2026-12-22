use iced::widget::{button, column, container, row, scrollable, space, text, text_input, Column};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Padding, Theme};
use zagsip_mockup_shared::{
    CallPhase, LogDirection, LogFilter, MockupState, Palette, Rgb, Tab, ThemeMode, DIALPAD_KEYS,
};

fn c(rgb: Rgb) -> Color {
    Color::from_rgb8(rgb.0, rgb.1, rgb.2)
}

#[derive(Debug, Clone)]
enum Message {
    SelectTab(Tab),
    ToggleTheme,
    CycleAccount,
    ToggleConnection,
    DialInputChanged(String),
    PressDigit(&'static str),
    Backspace,
    StartDial,
    AnswerCall,
    HangupCall,
    ToggleMute,
    ToggleHold,
    SimulateIncoming,
    ClearLogs,
    SetFilter(LogFilter),
    SearchChanged(String),
    SelectLog(usize),
    PickRecent(&'static str),
}

struct ZagSipIced {
    state: MockupState,
}

impl Default for ZagSipIced {
    fn default() -> Self {
        Self {
            state: MockupState::new(),
        }
    }
}

fn update(app: &mut ZagSipIced, msg: Message) {
    match msg {
        Message::SelectTab(tab) => app.state.tab = tab,
        Message::ToggleTheme => app.state.theme = app.state.theme.toggle(),
        Message::CycleAccount => app.state.cycle_account(),
        Message::ToggleConnection => app.state.toggle_connection(),
        Message::DialInputChanged(s) => app.state.dial_input = s,
        Message::PressDigit(d) => app.state.press_digit(d),
        Message::Backspace => app.state.backspace(),
        Message::StartDial => app.state.start_dial(),
        Message::AnswerCall => app.state.answer_call(),
        Message::HangupCall => app.state.hangup_call(),
        Message::ToggleMute => app.state.toggle_mute(),
        Message::ToggleHold => app.state.toggle_hold(),
        Message::SimulateIncoming => app.state.simulate_incoming(),
        Message::ClearLogs => app.state.clear_logs(),
        Message::SetFilter(f) => app.state.log_filter = f,
        Message::SearchChanged(q) => app.state.search_query = q,
        Message::SelectLog(id) => app.state.selected_log = id,
        Message::PickRecent(num) => app.state.dial_input = num.to_string(),
    }
}

fn theme(app: &ZagSipIced) -> Theme {
    match app.state.theme {
        ThemeMode::Dark => Theme::Dark,
        ThemeMode::Light => Theme::Light,
    }
}

fn pill_style(
    bg: Color,
    hover_bg: Color,
    fg: Color,
    border: Color,
    radius: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let background = match status {
            button::Status::Hovered | button::Status::Pressed => hover_bg,
            _ => bg,
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: fg,
            border: Border {
                color: border,
                width: 1.0,
                radius: radius.into(),
            },
            ..Default::default()
        }
    }
}

fn card_style(bg: Color, border: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border,
            width: 1.0,
            radius: radius.into(),
        },
        ..Default::default()
    }
}

fn render_header<'a>(app: &'a ZagSipIced, p: Palette) -> Element<'a, Message> {
    let acct = app.state.current_account();
    let connected = app.state.connected;

    let brand = row![
        container(text("Z").size(14).color(Color::WHITE))
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(30.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(card_style(c(p.accent), c(p.accent), 9.0)),
        text("ZagSIP").size(16).color(c(p.text)),
        container(text("Iced").size(11).color(c(p.inbound)))
            .padding([3, 8])
            .style(card_style(c(p.inbound_soft), c(p.inbound_soft), 6.0)),
    ]
    .spacing(9)
    .align_y(Alignment::Center);

    let mut tabs = row![].spacing(4).align_y(Alignment::Center);
    for tab in Tab::ALL {
        let active = app.state.tab == tab;
        tabs = tabs.push(
            button(text(tab.label()).size(13))
                .padding([6, 12])
                .style(pill_style(
                    if active {
                        c(p.surface_alt)
                    } else {
                        Color::TRANSPARENT
                    },
                    c(p.surface_hover),
                    if active {
                        c(p.text)
                    } else {
                        c(p.text_secondary)
                    },
                    if active {
                        c(p.border)
                    } else {
                        Color::TRANSPARENT
                    },
                    7.0,
                ))
                .on_press(Message::SelectTab(tab)),
        );
    }

    let (status_bg, status_fg, status_label) = if !connected {
        (c(p.surface_alt), c(p.text_muted), "Offline")
    } else if acct.registered {
        (c(p.accent_soft), c(p.accent_text), "● Registered")
    } else {
        (c(p.warn_soft), c(p.warn), "● Registering")
    };

    let right_controls = row![
        container(text(status_label).size(11.5).color(status_fg))
            .padding([5, 10])
            .style(card_style(status_bg, status_bg, 99.0)),
        button(text(format!("{} · {}", acct.label, acct.transport)).size(12))
            .padding([6, 11])
            .style(pill_style(
                c(p.surface_alt),
                c(p.surface_hover),
                c(p.text),
                c(p.border),
                8.0,
            ))
            .on_press(Message::CycleAccount),
        button(text(if connected { "Disconnect" } else { "Connect" }).size(12))
            .padding([6, 11])
            .style(pill_style(
                c(p.surface_alt),
                c(p.surface_hover),
                c(p.text_secondary),
                c(p.border),
                8.0,
            ))
            .on_press(Message::ToggleConnection),
        button(text(app.state.theme.label()).size(12))
            .padding([6, 11])
            .style(pill_style(
                c(p.surface_alt),
                c(p.surface_hover),
                c(p.text),
                c(p.border),
                8.0,
            ))
            .on_press(Message::ToggleTheme),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    container(
        row![brand, tabs, space::horizontal(), right_controls]
            .spacing(20)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([12, 18])
    .style(card_style(c(p.surface), c(p.border), 0.0))
    .into()
}

fn render_phone_rail<'a>(app: &'a ZagSipIced, p: Palette) -> Element<'a, Message> {
    let mut rail = Column::new().spacing(13).width(Length::Fill);

    if let Some(call) = &app.state.active_call {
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

        let mut card = column![
            row![
                container(text(initials).size(13).color(c(p.text)))
                    .width(Length::Fixed(38.0))
                    .height(Length::Fixed(38.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(card_style(c(p.surface), card_border, 99.0)),
                column![
                    text(&call.peer_name).size(15).color(c(p.text)),
                    text(&call.peer_uri).size(11.5).color(c(p.text_secondary)),
                ]
                .spacing(2),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                text(&call.duration)
                    .size(26)
                    .font(Font::MONOSPACE)
                    .color(c(p.text)),
                space::horizontal(),
                text(call.phase.label()).size(12).color(if is_held || is_incoming {
                    c(p.warn)
                } else {
                    c(p.accent_text)
                }),
            ]
            .align_y(Alignment::Center),
            text(call.codec).size(11).color(c(p.text_secondary)),
        ]
        .spacing(8);

        if is_muted {
            card = card.push(
                container(text("Microphone muted").size(11.5).color(Color::WHITE))
                    .width(Length::Fill)
                    .padding([4, 8])
                    .style(card_style(c(p.danger), c(p.danger), 6.0)),
            );
        }

        if is_incoming {
            card = card.push(
                button(text("Answer").size(12.5).align_x(Alignment::Center))
                    .width(Length::Fill)
                    .padding([8, 10])
                    .style(pill_style(
                        c(p.accent),
                        c(p.accent_hover),
                        Color::WHITE,
                        c(p.accent),
                        8.0,
                    ))
                    .on_press(Message::AnswerCall),
            );
        } else {
            card = card.push(
                row![
                    button(
                        text(if is_muted { "Unmute" } else { "Mute" })
                            .size(12)
                            .align_x(Alignment::Center)
                    )
                    .width(Length::Fill)
                    .padding([7, 8])
                    .style(pill_style(
                        if is_muted { c(p.danger) } else { c(p.surface) },
                        if is_muted {
                            c(p.danger_hover)
                        } else {
                            c(p.surface_hover)
                        },
                        if is_muted { Color::WHITE } else { c(p.text) },
                        if is_muted { c(p.danger) } else { c(p.border) },
                        8.0,
                    ))
                    .on_press(Message::ToggleMute),
                    button(
                        text(if is_held { "Resume" } else { "Hold" })
                            .size(12)
                            .align_x(Alignment::Center)
                    )
                    .width(Length::Fill)
                    .padding([7, 8])
                    .style(pill_style(
                        if is_held { c(p.warn) } else { c(p.surface) },
                        c(p.surface_hover),
                        if is_held { Color::WHITE } else { c(p.text) },
                        if is_held { c(p.warn) } else { c(p.border) },
                        8.0,
                    ))
                    .on_press(Message::ToggleHold),
                ]
                .spacing(8),
            );
        }

        card = card.push(
            button(
                text(if is_incoming { "Decline" } else { "Hang up" })
                    .size(12.5)
                    .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 10])
            .style(pill_style(
                c(p.danger),
                c(p.danger_hover),
                Color::WHITE,
                c(p.danger),
                8.0,
            ))
            .on_press(Message::HangupCall),
        );

        rail = rail.push(
            container(card)
                .width(Length::Fill)
                .padding(14)
                .style(card_style(card_bg, card_border, 12.0)),
        );
    }

    rail = rail.push(text("DIALER").size(11).color(c(p.text_muted)));

    let input_row = row![
        text_input("Number or SIP URI...", &app.state.dial_input)
            .on_input(Message::DialInputChanged)
            .on_submit(Message::StartDial)
            .padding(9)
            .size(13.5),
        button(text("<").size(13).align_x(Alignment::Center))
            .width(Length::Fixed(36.0))
            .padding([9, 6])
            .style(pill_style(
                c(p.surface_alt),
                c(p.surface_hover),
                c(p.text_secondary),
                c(p.border),
                8.0,
            ))
            .on_press(Message::Backspace),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    rail = rail.push(input_row);

    let mut keypad = Column::new().spacing(6);
    for r in 0..4 {
        let mut r_row = row![].spacing(6);
        for col in 0..3 {
            let (digit, letters) = DIALPAD_KEYS[r * 3 + col];
            let content: Element<'_, Message> = if letters.is_empty() {
                text(digit).size(16).align_x(Alignment::Center).into()
            } else {
                column![
                    text(digit).size(15).color(c(p.text)),
                    text(letters).size(9).color(c(p.text_muted)),
                ]
                .align_x(Alignment::Center)
                .spacing(1)
                .into()
            };
            r_row = r_row.push(
                button(
                    container(content)
                        .width(Length::Fill)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fixed(46.0))
                .style(pill_style(
                    c(p.surface_alt),
                    c(p.surface_hover),
                    c(p.text),
                    c(p.border_subtle),
                    10.0,
                ))
                .on_press(Message::PressDigit(digit)),
            );
        }
        keypad = keypad.push(r_row);
    }
    rail = rail.push(keypad);

    if app.state.active_call.is_none() {
        let can_call = app.state.connected && !app.state.dial_input.trim().is_empty();
        let mut call_btn = button(text("Start Call").size(13.5).align_x(Alignment::Center))
            .width(Length::Fill)
            .padding([10, 12])
            .style(pill_style(
                if can_call {
                    c(p.accent)
                } else {
                    c(p.surface_alt)
                },
                c(p.accent_hover),
                if can_call {
                    Color::WHITE
                } else {
                    c(p.text_muted)
                },
                if can_call { c(p.accent) } else { c(p.border) },
                10.0,
            ));
        if can_call {
            call_btn = call_btn.on_press(Message::StartDial);
        }
        rail = rail.push(call_btn);
    }

    rail = rail.push(text("RECENT CALLS").size(11).color(c(p.text_muted)));
    for call in &app.state.recent_calls {
        rail = rail.push(
            button(
                row![
                    column![
                        text(call.peer_name).size(12.5).color(c(p.text)),
                        text(format!("{} · {}", call.direction, call.duration))
                            .size(10.5)
                            .color(c(p.text_muted)),
                    ]
                    .spacing(1),
                    space::horizontal(),
                    text(call.when).size(11).color(c(p.text_muted)),
                ]
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(pill_style(
                Color::TRANSPARENT,
                c(p.surface_hover),
                c(p.text),
                Color::TRANSPARENT,
                8.0,
            ))
            .on_press(Message::PickRecent(call.number)),
        );
    }

    container(scrollable(rail).height(Length::Fill))
        .width(Length::Fixed(304.0))
        .height(Length::Fill)
        .padding(16)
        .style(card_style(c(p.surface), c(p.border), 0.0))
        .into()
}

fn render_inspector<'a>(app: &'a ZagSipIced, p: Palette) -> Element<'a, Message> {
    let filtered = app.state.filtered_logs();
    let total = app.state.logs.len();
    let selected = app.state.selected_log_entry();

    let top_bar = row![
        text("SIP Traffic Inspector").size(18).color(c(p.text)),
        container(
            text(format!("{} / {}", filtered.len(), total))
                .size(11.5)
                .color(c(p.text_secondary))
        )
        .padding([3, 9])
        .style(card_style(c(p.surface_alt), c(p.border), 99.0)),
        space::horizontal(),
        button(text("Simulate Incoming").size(12))
            .padding([6, 11])
            .style(pill_style(
                c(p.inbound_soft),
                c(p.surface_hover),
                c(p.inbound),
                c(p.inbound),
                7.0,
            ))
            .on_press(Message::SimulateIncoming),
        button(text("Clear").size(12))
            .padding([6, 11])
            .style(pill_style(
                c(p.surface),
                c(p.surface_hover),
                c(p.text_secondary),
                c(p.border),
                7.0,
            ))
            .on_press(Message::ClearLogs),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut filter_bar = row![].spacing(6).align_y(Alignment::Center);
    for filter in LogFilter::ALL {
        let active = app.state.log_filter == filter;
        filter_bar = filter_bar.push(
            button(text(filter.label()).size(12))
                .padding([5, 11])
                .style(pill_style(
                    if active {
                        c(p.accent_soft)
                    } else {
                        c(p.surface)
                    },
                    c(p.surface_hover),
                    if active {
                        c(p.accent_text)
                    } else {
                        c(p.text_secondary)
                    },
                    if active { c(p.accent) } else { c(p.border) },
                    99.0,
                ))
                .on_press(Message::SetFilter(filter)),
        );
    }
    filter_bar = filter_bar.push(
        text_input("Search SIP methods, Call-ID, headers...", &app.state.search_query)
            .on_input(Message::SearchChanged)
            .padding(7)
            .size(12.5),
    );

    let mut rows_col = Column::new().spacing(2).width(Length::Fill);
    for entry in filtered {
        let is_selected = entry.id == app.state.selected_log;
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

        rows_col = rows_col.push(
            button(
                row![
                    text(&entry.time)
                        .size(11.5)
                        .font(Font::MONOSPACE)
                        .color(c(p.text_muted))
                        .width(Length::Fixed(92.0)),
                    container(text(entry.dir.label()).size(10).color(badge_fg))
                        .width(Length::Fixed(40.0))
                        .align_x(Alignment::Center)
                        .padding([2, 4])
                        .style(card_style(badge_bg, badge_bg, 5.0)),
                    text(&entry.summary)
                        .size(12.5)
                        .color(summary_color)
                        .width(Length::Fill),
                    container(text(entry.transport).size(10).color(c(p.text_muted)))
                        .padding([2, 6])
                        .style(card_style(c(p.surface_alt), c(p.surface_alt), 4.0)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(pill_style(
                if is_selected {
                    c(p.selected)
                } else {
                    Color::TRANSPARENT
                },
                c(p.surface_hover),
                c(p.text),
                Color::TRANSPARENT,
                6.0,
            ))
            .on_press(Message::SelectLog(entry.id)),
        );
    }

    let list_card = container(scrollable(rows_col).height(Length::Fill))
        .width(Length::Fill)
        .height(Length::FillPortion(3))
        .padding(6)
        .style(card_style(c(p.surface), c(p.border), 12.0));

    let drawer_header = row![
        text(
            selected
                .map(|e| e.summary.as_str())
                .unwrap_or("No message selected")
        )
        .size(12.5)
        .color(c(p.text)),
        space::horizontal(),
        text(
            selected
                .map(|e| format!("Call-ID: {}", e.call_id))
                .unwrap_or_default()
        )
        .size(11.5)
        .font(Font::MONOSPACE)
        .color(c(p.text_muted)),
    ]
    .align_y(Alignment::Center);

    let drawer = container(
        column![
            container(drawer_header).padding(Padding {
                top: 8.0,
                right: 12.0,
                bottom: 8.0,
                left: 12.0,
            }),
            container(
                scrollable(
                    text(
                        selected
                            .map(|e| e.raw.as_str())
                            .unwrap_or("Select a SIP packet to inspect headers & SDP.")
                    )
                    .size(12)
                    .font(Font::MONOSPACE)
                    .color(c(p.text_secondary))
                )
                .height(Length::Fill)
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(12)
            .style(card_style(c(p.code_bg), c(p.border_subtle), 0.0)),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::FillPortion(2))
    .style(card_style(c(p.code_bg), c(p.border), 12.0));

    container(
        column![top_bar, filter_bar, list_card, drawer]
            .spacing(12)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(18)
    .style(card_style(c(p.bg), c(p.bg), 0.0))
    .into()
}

fn render_secondary_tab<'a>(app: &'a ZagSipIced, p: Palette) -> Element<'a, Message> {
    let subtitle = match app.state.tab {
        Tab::History => "200 ended calls stored locally · searchable & exportable to JSON",
        Tab::Settings => {
            "Multi-account SIP profiles · TLS/SRTP · custom headers · OS credential store"
        }
        Tab::AiAccess => {
            "Local loopback MCP bridge · bearer token auth · 11 call & diagnostic tools"
        }
        Tab::Workspace => "",
    };

    let mut list = Column::new().spacing(8);
    for acct in &app.state.accounts {
        list = list.push(
            container(
                row![
                    column![
                        text(acct.label).size(14).color(c(p.text)),
                        text(format!("{} · {}", acct.identity, acct.server))
                            .size(12)
                            .color(c(p.text_secondary)),
                    ]
                    .spacing(2),
                    space::horizontal(),
                    container(
                        text(if acct.registered { "Registered" } else { "Standby" })
                            .size(11.5)
                            .color(if acct.registered {
                                c(p.accent_text)
                            } else {
                                c(p.warn)
                            })
                    )
                    .padding([4, 10])
                    .style(card_style(
                        if acct.registered {
                            c(p.accent_soft)
                        } else {
                            c(p.warn_soft)
                        },
                        Color::TRANSPARENT,
                        99.0,
                    )),
                ]
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(12)
            .style(card_style(c(p.surface_alt), c(p.border_subtle), 8.0)),
        );
    }

    container(
        column![
            text(app.state.tab.label()).size(22).color(c(p.text)),
            text(subtitle).size(13.5).color(c(p.text_secondary)),
            container(list)
                .width(Length::Fill)
                .padding(16)
                .style(card_style(c(p.surface), c(p.border), 12.0)),
        ]
        .spacing(14),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(28)
    .style(card_style(c(p.bg), c(p.bg), 0.0))
    .into()
}

fn view(app: &ZagSipIced) -> Element<'_, Message> {
    let p = app.state.palette();
    let body: Element<'_, Message> = if app.state.tab == Tab::Workspace {
        row![render_phone_rail(app, p), render_inspector(app, p)]
            .height(Length::Fill)
            .into()
    } else {
        render_secondary_tab(app, p)
    };

    container(column![render_header(app, p), body].height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(card_style(c(p.bg), c(p.bg), 0.0))
        .into()
}

fn main() -> iced::Result {
    iced::application(ZagSipIced::default, update, view)
        .title("ZagSIP · Iced Mockup")
        .theme(theme)
        .window_size((1140.0, 740.0))
        .run()
}
