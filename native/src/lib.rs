#[cfg(all(
    feature = "desktop",
    not(any(feature = "embedded-engine", feature = "test-fixture"))
))]
compile_error!(
    "Desktop requires embedded-engine; fixture desktop builds must explicitly enable test-fixture"
);
pub mod account;
mod backlog;
pub mod baresip;
pub mod bridge;
mod call_history;
pub mod control;
#[path = "desktop/view_model.rs"]
pub mod desktop_view;
pub mod diagnostics;
#[cfg(feature = "embedded-engine")]
mod embedded;
pub mod model;
pub mod pcapng;
pub mod query;
pub mod registration;
pub mod runtime;
mod secret;
