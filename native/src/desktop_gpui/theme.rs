use gpui::{rgb, Rgba};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Light",
            Self::Light => "Dark",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Rgba,
    pub surface: Rgba,
    pub surface_alt: Rgba,
    pub surface_hover: Rgba,
    pub border: Rgba,
    pub border_subtle: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub accent_soft: Rgba,
    pub accent_text: Rgba,
    pub inbound: Rgba,
    pub inbound_soft: Rgba,
    pub warn: Rgba,
    pub warn_soft: Rgba,
    pub danger: Rgba,
    pub danger_hover: Rgba,
    pub danger_soft: Rgba,
    pub selected: Rgba,
    pub code_bg: Rgba,
}

impl Palette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                bg: rgb(0x0B0F14),
                surface: rgb(0x121821),
                surface_alt: rgb(0x18212E),
                surface_hover: rgb(0x202C3D),
                border: rgb(0x263447),
                border_subtle: rgb(0x1B2533),
                text: rgb(0xF1F5F9),
                text_secondary: rgb(0x94A3B8),
                text_muted: rgb(0x64748B),
                accent: rgb(0x10B981),
                accent_hover: rgb(0x059669),
                accent_soft: rgb(0x0D2E25),
                accent_text: rgb(0x34D399),
                inbound: rgb(0x38BDF8),
                inbound_soft: rgb(0x0D2538),
                warn: rgb(0xF59E0B),
                warn_soft: rgb(0x2F220B),
                danger: rgb(0xF43F5E),
                danger_hover: rgb(0xE11D48),
                danger_soft: rgb(0x35121B),
                selected: rgb(0x1A2B40),
                code_bg: rgb(0x080C11),
            },
            ThemeMode::Light => Self {
                bg: rgb(0xF3F6FA),
                surface: rgb(0xFFFFFF),
                surface_alt: rgb(0xF1F5F9),
                surface_hover: rgb(0xE6EDF5),
                border: rgb(0xD8E1EC),
                border_subtle: rgb(0xE8EEF5),
                text: rgb(0x0F172A),
                text_secondary: rgb(0x475569),
                text_muted: rgb(0x64748B),
                accent: rgb(0x0D9488),
                accent_hover: rgb(0x0F766E),
                accent_soft: rgb(0xE6F7F4),
                accent_text: rgb(0x0F766E),
                inbound: rgb(0x0284C7),
                inbound_soft: rgb(0xE0F2FE),
                warn: rgb(0xB45309),
                warn_soft: rgb(0xFEF3C7),
                danger: rgb(0xE11D48),
                danger_hover: rgb(0xBE123C),
                danger_soft: rgb(0xFFE4E6),
                selected: rgb(0xE4EFFB),
                code_bg: rgb(0xF8FAFC),
            },
        }
    }
}
