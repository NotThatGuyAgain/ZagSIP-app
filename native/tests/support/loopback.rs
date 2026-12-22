use std::{path::Path, sync::Arc, time::Duration};
use zagsip_core::{
    baresip::{EmbeddedConfig, EmbeddedFactory},
    runtime::Runtime,
};

pub async fn wait(runtime: &Runtime, predicate: impl Fn(&zagsip_core::model::Snapshot) -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !predicate(&runtime.snapshot()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        let snapshot = runtime.snapshot();
        panic!(
            "Native state: engine={} registration={:?} calls={:?}; recent diagnostics={:?}",
            snapshot.engine,
            snapshot.registration,
            snapshot.calls.iter().map(|c| &c.state).collect::<Vec<_>>(),
            snapshot
                .logs
                .iter()
                .rev()
                .take(20)
                .map(|l| &l.summary)
                .collect::<Vec<_>>()
        );
    });
}
pub fn header<'a>(raw: &'a str, key: &str) -> &'a str {
    raw.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case(key).then_some(value.trim())
        })
        .unwrap_or("")
}
pub fn response(request: &str, code: &str, extra: &str) -> String {
    format!("SIP/2.0 {code}\r\nVia: {}\r\nFrom: {}\r\nTo: {};tag=loopback\r\nCall-ID: {}\r\nCSeq: {}\r\n{extra}Content-Length: 0\r\n\r\n", header(request,"Via"), header(request,"From"), header(request,"To"), header(request,"Call-ID"), header(request,"CSeq"))
}

pub async fn embedded(folder: &Path, config: EmbeddedConfig) -> Arc<Runtime> {
    Runtime::new_with_factory(
        folder.into(),
        |_| {},
        Arc::new(EmbeddedFactory::new(config)),
    )
    .await
    .unwrap()
}
