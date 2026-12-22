use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Stroke, Vec2};
use zagsip_mockup_shared::{
    CallPhase, LogDirection, LogFilter, MockupState, Palette, Rgb, Tab, ThemeMode, DIALPAD_KEYS,
};

fn c(rgb: Rgb) -> Color32 {
    Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

struct ZagSipEgui {
    state: MockupState,
}

impl ZagSipEgui {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let state = MockupState::new();
        Self::apply_theme(&cc.egui_ctx, state.theme);
        Self { state }
    }

    fn apply_theme(ctx: &egui::Context, mode: ThemeMode) {
        let p = Palette::for_mode(mode);
        let mut visuals = match mode {
            ThemeMode::Dark => egui::Visuals::dark(),
            ThemeMode::Light => egui::Visuals::light(),
        };
        visuals.panel_fill = c(p.bg);
        visuals.window_fill = c(p.surface);
        visuals.extreme_bg_color = c(p.surface_alt);
        visuals.faint_bg_color = c(p.surface_alt);
        visuals.widgets.noninteractive.bg_fill = c(p.surface);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c(p.text));
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c(p.border));
        visuals.widgets.inactive.bg_fill = c(p.surface_alt);
        visuals.widgets.inactive.weak_bg_fill = c(p.surface_alt);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, c(p.border));
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, c(p.text));
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        visuals.widgets.hovered.bg_fill = c(p.surface_hover);
        visuals.widgets.hovered.weak_bg_fill = c(p.surface_hover);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, c(p.accent));
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        visuals.widgets.active.bg_fill = c(p.selected);
        visuals.widgets.active.corner_radius = CornerRadius::same(8);
        visuals.selection.bg_fill = c(p.selected);
        visuals.selection.stroke = Stroke::new(1.0, c(p.accent));
        ctx.set_visuals(visuals);
    }

    fn pill_button(
        ui: &mut egui::Ui,
        label: &str,
        bg: Color32,
        fg: Color32,
        border: Color32,
    ) -> egui::Response {
        ui.add(
            egui::Button::new(RichText::new(label).color(fg).size(12.5).strong())
                .fill(bg)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(0.0, 28.0)),
        )
    }

    fn render_header(&mut self, ui: &mut egui::Ui, p: Palette) {
        egui::Frame::new()
            .fill(c(p.surface))
            .inner_margin(Margin::symmetric(18, 10))
            .stroke(Stroke::new(1.0, c(p.border)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;

                    // Brand mark
                    egui::Frame::new()
                        .fill(c(p.accent))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(9, 4))
                        .show(ui, |ui| {
                            ui.label(RichText::new("Z").color(Color32::WHITE).strong().size(14.0));
                        });
                    ui.label(RichText::new("ZagSIP").color(c(p.text)).strong().size(16.0));
                    egui::Frame::new()
                        .fill(c(p.inbound_soft))
                        .corner_radius(CornerRadius::same(5))
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(RichText::new("egui").color(c(p.inbound)).strong().size(11.0));
                        });

                    ui.add_space(12.0);
                    for tab in Tab::ALL {
                        let active = self.state.tab == tab;
                        let resp = Self::pill_button(
                            ui,
                            tab.label(),
                            if active {
                                c(p.surface_alt)
                            } else {
                                Color32::TRANSPARENT
                            },
                            if active {
                                c(p.text)
                            } else {
                                c(p.text_secondary)
                            },
                            if active {
                                c(p.border)
                            } else {
                                Color32::TRANSPARENT
                            },
                        );
                        if resp.clicked() {
                            self.state.tab = tab;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;

                        if Self::pill_button(
                            ui,
                            self.state.theme.label(),
                            c(p.surface_alt),
                            c(p.text),
                            c(p.border),
                        )
                        .clicked()
                        {
                            self.state.theme = self.state.theme.toggle();
                            Self::apply_theme(ui.ctx(), self.state.theme);
                        }

                        let conn_label = if self.state.connected {
                            "Disconnect"
                        } else {
                            "Connect"
                        };
                        if Self::pill_button(
                            ui,
                            conn_label,
                            c(p.surface_alt),
                            c(p.text_secondary),
                            c(p.border),
                        )
                        .clicked()
                        {
                            self.state.toggle_connection();
                        }

                        let acct = self.state.current_account().clone();
                        if Self::pill_button(
                            ui,
                            &format!("{} · {}", acct.label, acct.transport),
                            c(p.surface_alt),
                            c(p.text),
                            c(p.border),
                        )
                        .clicked()
                        {
                            self.state.cycle_account();
                        }

                        let (s_bg, s_fg, s_txt) = if !self.state.connected {
                            (c(p.surface_alt), c(p.text_muted), "Offline")
                        } else if acct.registered {
                            (c(p.accent_soft), c(p.accent_text), "● Registered")
                        } else {
                            (c(p.warn_soft), c(p.warn), "● Registering")
                        };
                        egui::Frame::new()
                            .fill(s_bg)
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.label(RichText::new(s_txt).color(s_fg).strong().size(11.5));
                            });
                    });
                });
            });
    }

    fn render_phone_rail(&mut self, ui: &mut egui::Ui, p: Palette) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0;

            if let Some(call) = self.state.active_call.clone() {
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

                egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0, card_border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let initials: String = call
                                .peer_name
                                .split_whitespace()
                                .filter_map(|w| w.chars().next())
                                .take(2)
                                .collect();
                            egui::Frame::new()
                                .fill(c(p.surface))
                                .stroke(Stroke::new(1.0, card_border))
                                .corner_radius(CornerRadius::same(18))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(initials).color(c(p.text)).strong().size(13.0),
                                    );
                                });
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&call.peer_name)
                                        .color(c(p.text))
                                        .strong()
                                        .size(15.0),
                                );
                                ui.label(
                                    RichText::new(&call.peer_uri)
                                        .color(c(p.text_secondary))
                                        .size(11.5),
                                );
                            });
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&call.duration)
                                    .font(FontId::monospace(26.0))
                                    .color(c(p.text))
                                    .strong(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(call.phase.label())
                                            .color(if is_held || is_incoming {
                                                c(p.warn)
                                            } else {
                                                c(p.accent_text)
                                            })
                                            .strong()
                                            .size(12.0),
                                    );
                                },
                            );
                        });
                        ui.label(RichText::new(call.codec).color(c(p.text_secondary)).size(11.0));

                        if is_muted {
                            egui::Frame::new()
                                .fill(c(p.danger))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Microphone muted")
                                            .color(Color32::WHITE)
                                            .strong()
                                            .size(11.5),
                                    );
                                });
                        }

                        ui.add_space(4.0);
                        let half = (ui.available_width() - 8.0) / 2.0;
                        ui.horizontal(|ui| {
                            if is_incoming {
                                if ui
                                    .add_sized(
                                        Vec2::new(ui.available_width(), 32.0),
                                        egui::Button::new(
                                            RichText::new("Answer").color(Color32::WHITE).strong(),
                                        )
                                        .fill(c(p.accent))
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    self.state.answer_call();
                                }
                            } else {
                                if ui
                                    .add_sized(
                                        Vec2::new(half, 30.0),
                                        egui::Button::new(
                                            RichText::new(if is_muted { "Unmute" } else { "Mute" })
                                                .color(if is_muted {
                                                    Color32::WHITE
                                                } else {
                                                    c(p.text)
                                                })
                                                .strong(),
                                        )
                                        .fill(if is_muted {
                                            c(p.danger)
                                        } else {
                                            c(p.surface)
                                        })
                                        .stroke(Stroke::new(1.0, c(p.border)))
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    self.state.toggle_mute();
                                }
                                if ui
                                    .add_sized(
                                        Vec2::new(half, 30.0),
                                        egui::Button::new(
                                            RichText::new(if is_held { "Resume" } else { "Hold" })
                                                .color(if is_held {
                                                    Color32::WHITE
                                                } else {
                                                    c(p.text)
                                                })
                                                .strong(),
                                        )
                                        .fill(if is_held { c(p.warn) } else { c(p.surface) })
                                        .stroke(Stroke::new(1.0, c(p.border)))
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    self.state.toggle_hold();
                                }
                            }
                        });

                        if ui
                            .add_sized(
                                Vec2::new(ui.available_width(), 32.0),
                                egui::Button::new(
                                    RichText::new(if is_incoming { "Decline" } else { "Hang up" })
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .fill(c(p.danger))
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.state.hangup_call();
                        }
                    });
            }

            ui.label(
                RichText::new("DIALER")
                    .color(c(p.text_muted))
                    .strong()
                    .size(11.0),
            );
            ui.horizontal(|ui| {
                let w = ui.available_width() - 40.0;
                let resp = ui.add_sized(
                    Vec2::new(w, 34.0),
                    egui::TextEdit::singleline(&mut self.state.dial_input)
                        .hint_text("Number or SIP URI")
                        .font(FontId::proportional(14.0)),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.state.start_dial();
                }
                if ui
                    .add_sized(
                        Vec2::new(34.0, 34.0),
                        egui::Button::new("<")
                            .fill(c(p.surface_alt))
                            .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    self.state.backspace();
                }
            });

            // 3x4 keypad
            let key_w = (ui.available_width() - 12.0) / 3.0;
            for row in 0..4 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for col in 0..3 {
                        let (digit, letters) = DIALPAD_KEYS[row * 3 + col];
                        let label = if letters.is_empty() {
                            digit.to_string()
                        } else {
                            format!("{digit}\n{letters}")
                        };
                        if ui
                            .add_sized(
                                Vec2::new(key_w, 46.0),
                                egui::Button::new(RichText::new(label).color(c(p.text)).size(14.0))
                                    .fill(c(p.surface_alt))
                                    .stroke(Stroke::new(1.0, c(p.border_subtle)))
                                    .corner_radius(CornerRadius::same(10)),
                            )
                            .clicked()
                        {
                            self.state.press_digit(digit);
                        }
                    }
                });
            }

            if self.state.active_call.is_none() {
                let can_call = self.state.connected && !self.state.dial_input.trim().is_empty();
                let resp = ui.add_enabled(
                    can_call,
                    egui::Button::new(
                        RichText::new("Start Call")
                            .color(if can_call {
                                Color32::WHITE
                            } else {
                                c(p.text_muted)
                            })
                            .strong()
                            .size(14.0),
                    )
                    .fill(if can_call {
                        c(p.accent)
                    } else {
                        c(p.surface_alt)
                    })
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(ui.available_width(), 38.0)),
                );
                if resp.clicked() {
                    self.state.start_dial();
                }
            }

            ui.separator();
            ui.label(
                RichText::new("RECENT CALLS")
                    .color(c(p.text_muted))
                    .strong()
                    .size(11.0),
            );
            let recents = self.state.recent_calls.clone();
            for call in recents {
                let resp = egui::Frame::new()
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(call.peer_name)
                                        .color(c(p.text))
                                        .strong()
                                        .size(12.5),
                                );
                                ui.label(
                                    RichText::new(format!("{} · {}", call.direction, call.duration))
                                        .color(c(p.text_muted))
                                        .size(10.5),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(call.when)
                                            .color(c(p.text_muted))
                                            .size(11.0),
                                    );
                                },
                            );
                        });
                    })
                    .response
                    .interact(egui::Sense::click());
                if resp.clicked() {
                    self.state.dial_input = call.number.to_string();
                }
            }
        });
    }

    fn render_inspector(&mut self, ui: &mut egui::Ui, p: Palette) {
        ui.spacing_mut().item_spacing.y = 10.0;
        let total = self.state.logs.len();
        let filtered: Vec<_> = self.state.filtered_logs().into_iter().cloned().collect();

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("SIP Traffic Inspector")
                    .color(c(p.text))
                    .strong()
                    .size(18.0),
            );
            egui::Frame::new()
                .fill(c(p.surface_alt))
                .stroke(Stroke::new(1.0, c(p.border)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(9, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("{} / {}", filtered.len(), total))
                            .color(c(p.text_secondary))
                            .size(11.5),
                    );
                });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Self::pill_button(ui, "Clear", c(p.surface), c(p.text_secondary), c(p.border))
                    .clicked()
                {
                    self.state.clear_logs();
                }
                if Self::pill_button(
                    ui,
                    "Simulate Incoming",
                    c(p.inbound_soft),
                    c(p.inbound),
                    c(p.inbound),
                )
                .clicked()
                {
                    self.state.simulate_incoming();
                }
            });
        });

        ui.horizontal(|ui| {
            for filter in LogFilter::ALL {
                let active = self.state.log_filter == filter;
                if Self::pill_button(
                    ui,
                    filter.label(),
                    if active {
                        c(p.accent_soft)
                    } else {
                        c(p.surface)
                    },
                    if active {
                        c(p.accent_text)
                    } else {
                        c(p.text_secondary)
                    },
                    if active { c(p.accent) } else { c(p.border) },
                )
                .clicked()
                {
                    self.state.log_filter = filter;
                }
            }
            ui.add_space(6.0);
            ui.add_sized(
                Vec2::new(ui.available_width(), 28.0),
                egui::TextEdit::singleline(&mut self.state.search_query)
                    .hint_text("Search SIP methods, Call-ID, headers..."),
            );
        });

        let list_h = (ui.available_height() - 220.0).max(160.0);
        egui::Frame::new()
            .fill(c(p.surface))
            .stroke(Stroke::new(1.0, c(p.border)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(4))
            .show(ui, |ui| {
                ui.set_min_height(list_h);
                egui::ScrollArea::vertical()
                    .id_salt("sip_log_scroll")
                    .max_height(list_h)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for entry in &filtered {
                            let selected = entry.id == self.state.selected_log;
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

                            let resp = egui::Frame::new()
                                .fill(if selected {
                                    c(p.selected)
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&entry.time)
                                                .font(FontId::monospace(11.5))
                                                .color(c(p.text_muted)),
                                        );
                                        egui::Frame::new()
                                            .fill(badge_bg)
                                            .corner_radius(CornerRadius::same(4))
                                            .inner_margin(Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(entry.dir.label())
                                                        .color(badge_fg)
                                                        .strong()
                                                        .size(10.0),
                                                );
                                            });
                                        ui.label(
                                            RichText::new(&entry.summary)
                                                .color(summary_color)
                                                .size(12.5),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(entry.transport)
                                                        .color(c(p.text_muted))
                                                        .size(10.5),
                                                );
                                            },
                                        );
                                    });
                                })
                                .response
                                .interact(egui::Sense::click());
                            if resp.clicked() {
                                self.state.selected_log = entry.id;
                            }
                        }
                    });
            });

        // Raw packet drawer
        let selected = self.state.selected_log_entry().cloned();
        egui::Frame::new()
            .fill(c(p.code_bg))
            .stroke(Stroke::new(1.0, c(p.border)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(185.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(
                            selected
                                .as_ref()
                                .map(|e| e.summary.as_str())
                                .unwrap_or("No message selected"),
                        )
                        .color(c(p.text))
                        .strong()
                        .size(12.5),
                    );
                    if let Some(e) = &selected {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("Call-ID: {}", e.call_id))
                                    .font(FontId::monospace(11.0))
                                    .color(c(p.text_muted)),
                            );
                        });
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("raw_sip_scroll")
                    .max_height(145.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                selected
                                    .as_ref()
                                    .map(|e| e.raw.as_str())
                                    .unwrap_or("Select a SIP row to inspect raw headers & SDP."),
                            )
                            .font(FontId::monospace(11.5))
                            .color(c(p.text_secondary)),
                        );
                    });
            });
    }

    fn render_secondary_tab(&self, ui: &mut egui::Ui, p: Palette) {
        ui.add_space(12.0);
        ui.label(
            RichText::new(self.state.tab.label())
                .color(c(p.text))
                .strong()
                .size(22.0),
        );
        ui.label(
            RichText::new(match self.state.tab {
                Tab::History => "200 ended calls stored locally · searchable & exportable to JSON",
                Tab::Settings => {
                    "Multi-account SIP profiles · TLS/SRTP · custom headers · OS credential store"
                }
                Tab::AiAccess => {
                    "Local loopback MCP bridge · bearer token auth · 11 call & diagnostic tools"
                }
                Tab::Workspace => "",
            })
            .color(c(p.text_secondary))
            .size(13.5),
        );
        ui.add_space(12.0);
        egui::Frame::new()
            .fill(c(p.surface))
            .stroke(Stroke::new(1.0, c(p.border)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for acct in &self.state.accounts {
                    egui::Frame::new()
                        .fill(c(p.surface_alt))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(acct.label)
                                            .color(c(p.text))
                                            .strong()
                                            .size(13.5),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · {}",
                                            acct.identity, acct.server
                                        ))
                                        .color(c(p.text_secondary))
                                        .size(12.0),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(if acct.registered {
                                                "Registered"
                                            } else {
                                                "Standby"
                                            })
                                            .color(if acct.registered {
                                                c(p.accent_text)
                                            } else {
                                                c(p.warn)
                                            })
                                            .strong(),
                                        );
                                    },
                                );
                            });
                        });
                    ui.add_space(6.0);
                }
            });
    }
}

impl eframe::App for ZagSipEgui {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let p = self.state.palette();

        egui::Panel::top("top_header")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                self.render_header(ui, p);
            });

        if self.state.tab == Tab::Workspace {
            egui::Panel::left("phone_rail")
                .exact_size(304.0)
                .frame(
                    egui::Frame::new()
                        .fill(c(p.surface))
                        .stroke(Stroke::new(1.0, c(p.border)))
                        .inner_margin(Margin::same(16)),
                )
                .show(ui, |ui| {
                    self.render_phone_rail(ui, p);
                });
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(c(p.bg))
                    .inner_margin(Margin::same(18)),
            )
            .show(ui, |ui| {
                if self.state.tab == Tab::Workspace {
                    self.render_inspector(ui, p);
                } else {
                    self.render_secondary_tab(ui, p);
                }
            });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ZagSIP · egui Mockup")
            .with_inner_size([1140.0, 740.0])
            .with_min_inner_size([920.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ZagSIP · egui Mockup",
        options,
        Box::new(|cc| Ok(Box::new(ZagSipEgui::new(cc)))),
    )
}
