//! All libre/baresip access runs on one named OS thread. Only mqueue_push is cross-thread.
use crate::{
    backlog::Backlog,
    baresip::*,
    model::EngineSettings,
};
use serde_json::json;
use std::{
    collections::HashSet,
    ffi::{c_char, c_void, CStr, CString},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, RwLock,
    },
    thread::JoinHandle,
};
use tokio::sync::{oneshot, Mutex as AsyncMutex};
static ACQUIRED: AtomicBool = AtomicBool::new(false);
#[derive(Clone)]
pub struct EmbeddedConfig {
    config: String,
    modules: String,
    #[cfg(feature = "test-fixture")]
    faults: NativeFaults,
}
/// Faults at the linked native adapter boundary, available only in fixture builds.
#[cfg(feature = "test-fixture")]
#[derive(Clone, Default)]
pub struct NativeFaults {
    /// Cancel the actual native loop on a native timer and return EIO from zs_run.
    pub exit_after: Option<std::time::Duration>,
    /// Fail every native queue write.
    pub reject_queue: bool,
}
impl Default for EmbeddedConfig {
    fn default() -> Self {
        let audio = if cfg!(windows) {
            "wasapi"
        } else if cfg!(target_os = "macos") {
            "coreaudio"
        } else {
            "pulse"
        };
        let mut config=format!("sip_listen 0.0.0.0:0\nsip_transports udp,tcp,tls\nsip_verify_server yes\ncall_accept yes\ncall_max_calls 2\ncall_hold_other_calls yes\nrtp_ports 10000-20000\nrtp_stats yes\naudio_player {audio},default\naudio_source {audio},default\naudio_alert {audio},default\nausrc_format s16\nauplay_format s16\nauenc_format s16\naudec_format s16\n");
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                let assets = if cfg!(target_os = "macos") && parent.ends_with("Contents/MacOS") {
                    parent.join("../Resources/engine")
                } else {
                    parent.join("engine")
                };
                let ca = assets.join("ca-bundle.crt");
                if ca.is_file() {
                    config.push_str(&format!(
                        "sip_cafile {}\n",
                        ca.to_string_lossy().replace('\\', "/")
                    ));
                }
                let audio = assets.join("audio");
                if audio.is_dir() {
                    config.push_str(&format!(
                        "audio_path {}\n",
                        audio.to_string_lossy().replace('\\', "/")
                    ));
                }
            }
        }
        Self {
            config,
            modules: format!("g711;auconv;auresamp;{audio};stun;turn;ice;srtp"),
            #[cfg(feature = "test-fixture")]
            faults: NativeFaults::default(),
        }
    }
}
impl EmbeddedConfig {
    /// Test-only synthetic media configuration: never consults a saved profile or device.
    pub fn loopback() -> Self {
        Self { config:"net_interface 127.0.0.1\nsip_listen 127.0.0.1:0\nsip_transports udp\ncall_accept yes\ncall_max_calls 2\ncall_hold_other_calls yes\naudio_player aufile,NUL\naudio_source ausine,440\naudio_alert aufile,NUL\nausrc_format s16\nauplay_format s16\nauenc_format s16\naudec_format s16\n".into(), modules:"g711;auconv;auresamp;aufile;ausine".into(), #[cfg(feature = "test-fixture")] faults: NativeFaults::default() }
    }
    #[cfg(feature = "test-fixture")]
    pub fn with_faults(mut self, faults: NativeFaults) -> Self {
        self.faults = faults;
        self
    }
    /// Explicit engine configuration for loopback integration tests, never product settings.
    pub fn with_loopback_media(mut self, port: u16, wav: &std::path::Path) -> Self {
        self.config = self
            .config
            .replace(
                "sip_listen 127.0.0.1:0",
                &format!("sip_listen 127.0.0.1:{port}"),
            )
            .replace(
                "aufile,NUL",
                &format!("aufile,{}", wav.to_string_lossy().replace('\\', "/")),
            );
        self
    }
    /// Let the engine see every local interface, not only loopback, while SIP stays on the
    /// loopback listener. ICE skips loopback addresses, so its host candidates need this.
    pub fn with_all_interfaces(mut self) -> Self {
        self.config = self.config.replace("net_interface 127.0.0.1\n", "");
        self
    }
    /// Also listen for SIP over TCP on loopback, for tests of TCP signaling.
    pub fn with_tcp(mut self) -> Self {
        self.config = self
            .config
            .replace("sip_transports udp\n", "sip_transports udp,tcp\n");
        self
    }
    pub fn with_required_module(mut self, name: &str) -> Self {
        self.modules.push(';');
        self.modules.push_str(name);
        self
    }
}
pub struct EmbeddedFactory {
    config: EmbeddedConfig,
    engine: AsyncMutex<Option<Arc<NativeEngine>>>,
}
impl Default for EmbeddedFactory {
    fn default() -> Self {
        Self::new(EmbeddedConfig::default())
    }
}
impl EmbeddedFactory {
    /// Number of Call-IDs currently receiving live-call queue priority.
    pub async fn prioritized_call_count(&self) -> usize {
        self.engine
            .lock()
            .await
            .as_ref()
            .map_or(0, |engine| engine.shared.live.lock().unwrap().len())
    }

    pub fn new(config: EmbeddedConfig) -> Self {
        Self {
            config,
            engine: AsyncMutex::new(None),
        }
    }
}
impl EngineFactory for EmbeddedFactory {
    fn start(
        &self,
        settings: EngineSettings,
        sink: Sink,
    ) -> Task<'_, Result<Arc<dyn Engine>, EngineError>> {
        Box::pin(async move {
            let mut engine = self.engine.lock().await;
            if let Some(existing) = engine.as_ref() {
                // Bind the sink and loop-exit notification to the same generation.
                let queue = existing.shared.queue.lock().unwrap();
                if existing.is_closed() || queue.stopping {
                    return Err(EngineError::Startup(
                        "Embedded engine has stopped; restart the application".into(),
                    ));
                }
                *existing.shared.sink.write().unwrap() = sink;
                return Ok(existing.clone() as Arc<dyn Engine>);
            }
            let started = NativeEngine::start(self.config.clone(), settings, sink).await?;
            *engine = Some(started.clone());
            Ok(started as Arc<dyn Engine>)
        })
    }
    fn shutdown(&self) -> Task<'_, ()> {
        Box::pin(async move {
            if let Some(engine) = self.engine.lock().await.take() {
                engine.stop().await;
            }
        })
    }
}
#[repr(C)]
struct Event {
    kind: i32,
    name: *const c_char,
    id: *const c_char,
    peer: *const c_char,
    aor: *const c_char,
    text: *const c_char,
    outgoing: i32,
    len: usize,
    src_ip: *const c_char,
    dst_ip: *const c_char,
    src_port: u16,
    dst_port: u16,
    captured_at_us: u64,
}
extern "C" {
    #[cfg(feature = "test-fixture")]
    fn zs_test_configure(exit_after_ms: u64, reject_queue: i32);
    fn zs_init(
        config: *const c_char,
        software: *const c_char,
        modules: *const c_char,
        event: extern "C" fn(*const Event, *mut c_void),
        command: extern "C" fn(*mut c_void, *mut c_void),
        stopping: extern "C" fn(*mut c_void) -> i32,
        ctx: *mut c_void,
        queue: *mut *mut c_void,
    ) -> i32;
    fn zs_push(queue: *mut c_void, data: *mut c_void) -> i32;
    fn zs_run() -> i32;
    fn zs_close();
    fn zs_disconnect();
    fn zs_account(
        uri: *const c_char,
        user: *const c_char,
        password: *const c_char,
        display: *const c_char,
        proxy: *const c_char,
        expiry_seconds: u32,
    ) -> i32;
    fn zs_header(name: *const c_char, value: *const c_char) -> i32;
    fn zs_media_nat(
        module: *const c_char,
        server: *const c_char,
        user: *const c_char,
        password: *const c_char,
    ) -> i32;
    fn zs_sip_outbound(instance: *const c_char) -> i32;
    fn zs_media_security(policy: i32) -> i32;
    fn zs_media_required() -> i32;
    fn zs_effective_expiry() -> u32;
    fn zs_register() -> i32;
    fn zs_registered() -> i32;
    fn zs_call(op: i32, id: *const c_char, value: *const c_char, on: i32) -> i32;
}
// Engine-thread state for the applied account's SIP outbound flow. libre traces each SIP
// message and emits registration events on this thread, in the order it handles them.
thread_local! {
    static SIP_FLOW: std::cell::RefCell<crate::registration::FlowTracker> =
        std::cell::RefCell::new(Default::default());
}
struct Shared {
    sink: RwLock<Sink>,
    closed: AtomicBool,
    stop_requested: AtomicBool,
    shutdown_started: AtomicBool,
    queued: AtomicUsize,
    events: Mutex<Option<std::sync::mpsc::Sender<(Sink, EngineEvent)>>>,
    backlog: Arc<Backlog>,
    // Call-IDs with a lifecycle event and no CALL_CLOSED. Only the engine thread
    // writes it; it ranks queued SIP packets under a flood.
    live: Mutex<HashSet<String>>,
    queue: Mutex<Queue>,
}
struct Queue {
    pointer: usize,
    stopping: bool,
    pending: HashSet<usize>,
}
struct NativeEngine {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
    dispatch: Mutex<Option<JoinHandle<()>>>,
}
struct Command {
    intent: Intent,
    reply: oneshot::Sender<Result<Reply, EngineError>>,
}
fn cstr(value: &str) -> Result<CString, EngineError> {
    CString::new(value).map_err(|_| EngineError::Rejected("Engine text contains a NUL byte".into()))
}
fn check(code: i32) -> Result<(), EngineError> {
    if code == 0 {
        Ok(())
    } else {
        Err(EngineError::Rejected(format!(
            "Native engine rejected operation (error {code})"
        )))
    }
}
unsafe fn owned(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}
unsafe fn endpoint(ip: *const c_char, port: u16) -> Option<std::net::SocketAddr> {
    if ip.is_null() {
        return None;
    }
    let ip = CStr::from_ptr(ip).to_str().ok()?.parse().ok()?;
    Some(std::net::SocketAddr::new(ip, port))
}

extern "C" fn event_cb(event: *const Event, ctx: *mut c_void) {
    let _ = std::panic::catch_unwind(|| unsafe {
        let shared = &*(ctx as *const Shared);
        let e = &*event;
        let event = match e.kind {
            1 => {
                let mut message = json!({"type":owned(e.name),"id":owned(e.id),"peeruri":crate::diagnostics::redact(&owned(e.peer)),"accountaor":crate::diagnostics::redact(&owned(e.aor)),"direction":if e.outgoing!=0 {"outgoing"} else {"incoming"},"param":crate::diagnostics::redact(&owned(e.text))});
                let name = owned(e.name);
                let id = owned(e.id);
                let mut live = shared.live.lock().unwrap();
                if name == "CALL_CLOSED" {
                    live.remove(&id);
                } else if name.starts_with("CALL_") && !id.is_empty() && live.len() < 1024 {
                    live.insert(id);
                }
                drop(live);
                // Without a negotiated key such a call has no audio, rather than plain RTP.
                if message["type"] == "CALL_ESTABLISHED" && zs_media_required() != 0 {
                    message["srtpRequired"] = json!(true);
                }
                if message["type"] == "REGISTER_OK" {
                    let expiry = zs_effective_expiry();
                    if expiry > 0 {
                        message["effectiveExpirySeconds"] = json!(expiry);
                    }
                    if let Some(flow) = SIP_FLOW.with_borrow(|f| f.registered()) {
                        message["sipOutbound"] = json!(flow);
                    }
                }
                if message["type"] == "REGISTER_FAIL"
                    && SIP_FLOW.with_borrow_mut(|f| f.failed(&owned(e.text)))
                {
                    message["sipOutboundFlowFailed"] = json!(true);
                }
                EngineEvent::Message(message)
            }
            2 => {
                let raw = String::from_utf8_lossy(std::slice::from_raw_parts(e.text.cast(), e.len));
                let transport = owned(e.name);
                SIP_FLOW.with_borrow_mut(|f| f.trace(e.outgoing != 0, &transport, &raw));
                EngineEvent::Log(EngineLog::native(
                    e.outgoing != 0,
                    &transport,
                    &raw,
                    crate::model::SipCapture {
                        source: endpoint(e.src_ip, e.src_port),
                        destination: endpoint(e.dst_ip, e.dst_port),
                        captured_at_us: i64::try_from(e.captured_at_us).ok().filter(|t| *t > 0),
                    },
                ))
            }
            _ => EngineEvent::Log(EngineLog::system(
                &owned(e.text),
                &owned(e.name),
            )),
        };
        // Copy/redact before returning to C; UI/disk work must never run in a C callback.
        // Bound memory by queued bytes. A SIP packet can belong to a call even
        // before its first lifecycle event, so it may use more of the queue
        // than diagnostics and REGISTER traffic; a live call may use the most.
        if let EngineEvent::Log(log) = &event {
            let priority = log.priority(|id| shared.live.lock().unwrap().contains(id));
            if !shared.backlog.admit(priority, log.cost()) {
                return;
            }
        }
        let sink = shared.sink.read().unwrap().clone();
        if let Some(events) = shared.events.lock().unwrap().as_ref() {
            let _ = events.send((sink, event));
        }
    });
}
extern "C" fn command_cb(data: *mut c_void, ctx: *mut c_void) {
    let shared = unsafe { &*(ctx as *const Shared) };
    shared
        .queue
        .lock()
        .unwrap()
        .pending
        .remove(&(data as usize));
    let Command { intent, reply } = *unsafe { Box::from_raw(data as *mut Command) };
    let replaces = matches!(intent, Intent::ApplyAccount { .. });
    let result = if shared.stop_requested.load(Ordering::Acquire) {
        Err(EngineError::Disconnected)
    } else {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            perform(intent, shared)
        }))
        .unwrap_or_else(|_| {
            Err(EngineError::Transport(
                "Native command handler panicked".into(),
            ))
        });
        // Queued on the engine thread, after every event of the retired account.
        if replaces {
            let sink = shared.sink.read().unwrap().clone();
            if let Some(events) = shared.events.lock().unwrap().as_ref() {
                let _ = events.send((sink, EngineEvent::AccountReplaced));
            }
        }
        result
    };
    unsafe {
        (&*(ctx as *const Shared))
            .queued
            .fetch_sub(1, Ordering::AcqRel);
    }
    let _ = reply.send(result);
}
// Called only by the engine's native timer. No locks or native calls cross threads.
extern "C" fn stopping_cb(ctx: *mut c_void) -> i32 {
    let shared = unsafe { &*(ctx as *const Shared) };
    let requested = shared.stop_requested.load(Ordering::Acquire);
    if requested {
        shared.shutdown_started.store(true, Ordering::Release);
    }
    requested as i32
}
unsafe fn perform(intent: Intent, shared: &Shared) -> Result<Reply, EngineError> {
    match intent {
        Intent::ApplyAccount {
            profile,
            password,
            traversal_password,
            sip_instance,
        } => {
            // The retired account's flow never describes the new one.
            SIP_FLOW.with_borrow_mut(|f| f.reset(false));
            let instance = cstr(if profile.sip_outbound {
                &sip_instance
            } else {
                ""
            })?;
            let nat = crate::account::media_nat(&profile);
            let nat_module = cstr(nat.module)?;
            let nat_server = cstr(&nat.server)?;
            let nat_user = cstr(&nat.username)?;
            let nat_password = cstr(if nat.credentials {
                &traversal_password
            } else {
                ""
            })?;
            let addressing = crate::account::addressing(&profile);
            let uri = cstr(&format!(
                "<{}>;regint=0;audio_codecs=PCMU/8000/1,PCMA/8000/1",
                addressing.aor
            ))?;
            let user = cstr(&addressing.auth_username)?;
            let password = cstr(&password)?;
            let display = cstr(&profile.display_name)?;
            let proxy = cstr(&addressing.route)?;
            // zs_account first disconnects the old UA, even if allocation
            // fails. The shim suppresses CALL_CLOSED from a retired UA.
            shared.live.lock().unwrap().clear();
            check(zs_account(
                uri.as_ptr(),
                user.as_ptr(),
                password.as_ptr(),
                display.as_ptr(),
                proxy.as_ptr(),
                profile.register_interval(),
            ))?;
            if let Err(e) = check(zs_sip_outbound(instance.as_ptr())) {
                zs_disconnect();
                return Err(e);
            }
            SIP_FLOW.with_borrow_mut(|f| f.reset(profile.sip_outbound));
            for header in &profile.headers {
                let name = cstr(&header.name)?;
                let value = cstr(&header.value)?;
                if let Err(e) = check(zs_header(name.as_ptr(), value.as_ptr())) {
                    zs_disconnect();
                    return Err(e);
                }
            }
            let code = zs_media_nat(
                nat_module.as_ptr(),
                nat_server.as_ptr(),
                nat_user.as_ptr(),
                nat_password.as_ptr(),
            );
            if code != 0 {
                zs_disconnect();
                // The message names the mode and error code only, never the credentials.
                return Err(EngineError::Rejected(format!(
                    "The SIP engine cannot use the {} media traversal settings (error {code}). Check the traversal server and mode.",
                    nat.module.to_uppercase()
                )));
            }
            // Fail closed: an account whose policy cannot be set must not place calls.
            let code = zs_media_security(crate::account::media_security(&profile.media_encryption));
            if code != 0 {
                zs_disconnect();
                return Err(EngineError::Rejected(format!(
                    "The SIP engine cannot use the SRTP setting (error {code})."
                )));
            }
        }
        Intent::Register => check(zs_register())?,
        Intent::RegistrationInfo => {}
        Intent::Disconnect => {
            zs_disconnect();
            shared.live.lock().unwrap().clear();
        }
        other => {
            let (op, id, value, on) = match other {
                Intent::Dial(v) => (1, String::new(), v, false),
                Intent::Answer(id) => (2, id, String::new(), false),
                Intent::Hangup(id) => (3, id.unwrap_or_default(), String::new(), false),
                Intent::Hold(id, on) => (4, id, String::new(), on),
                Intent::Mute(id, on) => (5, id, String::new(), on),
                Intent::Dtmf(id, v) => (6, id, v, false),
                _ => unreachable!(),
            };
            let id = cstr(&id)?;
            let value = cstr(&value)?;
            check(zs_call(op, id.as_ptr(), value.as_ptr(), on as i32))?;
        }
    }
    Ok(Reply {
        registered: zs_registered() != 0,
    })
}
impl NativeEngine {
    async fn start(
        config: EmbeddedConfig,
        settings: EngineSettings,
        sink: Sink,
    ) -> Result<Arc<Self>, EngineError> {
        settings.validate().map_err(EngineError::Startup)?;
        if ACQUIRED.swap(true, Ordering::AcqRel) {
            return Err(EngineError::Startup(
                "Only one embedded engine can be initialized in this process".into(),
            ));
        }
        let (events, incoming) = std::sync::mpsc::channel::<(Sink, EngineEvent)>();
        let backlog = Arc::new(Backlog::default());
        let remaining = backlog.clone();
        let runtime = tokio::runtime::Handle::current();
        let dispatch = std::thread::Builder::new()
            .name("zagsip-events".into())
            .spawn(move || {
                let _runtime = runtime.enter();
                let mut last: Option<Sink> = None;
                let mut reported = std::time::Instant::now();
                loop {
                    match incoming.recv_timeout(std::time::Duration::from_secs(1)) {
                        Ok((sink, event)) => {
                            if let EngineEvent::Log(log) = &event {
                                remaining.release(log.cost());
                            }
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                sink(event)
                            }));
                            last = Some(sink);
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    // Report drops at most once a second, so a flood cannot flood the log.
                    if reported.elapsed() >= std::time::Duration::from_secs(1) {
                        reported = std::time::Instant::now();
                        let dropped = remaining.take_dropped();
                        if let (Some(sink), true) = (&last, dropped > 0) {
                            let log = EngineLog::system(
                                &format!("Dropped {dropped} SIP or diagnostic messages: the engine event queue was full"),
                                "warn",
                            );
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                sink(EngineEvent::Log(log))
                            }));
                        }
                    }
                }
            })
            .map_err(|e| {
                ACQUIRED.store(false, Ordering::Release);
                EngineError::Startup(e.to_string())
            })?;
        let shared = Arc::new(Shared {
            sink: RwLock::new(sink),
            closed: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            shutdown_started: AtomicBool::new(false),
            queued: AtomicUsize::new(0),
            events: Mutex::new(Some(events)),
            backlog,
            live: Mutex::new(HashSet::new()),
            queue: Mutex::new(Queue {
                pointer: 0,
                stopping: false,
                pending: HashSet::new(),
            }),
        });
        let context = shared.clone();
        let (tx, rx) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("zagsip-engine".into())
            .spawn(move || {
                let result = (|| {
                    #[cfg(feature = "test-fixture")]
                    let faults = config.faults.clone();
                    let modules = cstr(&config.modules)?;
                    let config = cstr(&config.config)?;
                    let software = cstr(&settings.user_agent)?;
                    let mut queue = std::ptr::null_mut();
                    unsafe {
                        #[cfg(feature = "test-fixture")]
                        zs_test_configure(
                            faults
                                .exit_after
                                .map(|d| d.as_millis().max(1) as u64)
                                .unwrap_or(0),
                            faults.reject_queue as i32,
                        );
                        check(zs_init(
                            config.as_ptr(),
                            software.as_ptr(),
                            modules.as_ptr(),
                            event_cb,
                            command_cb,
                            stopping_cb,
                            Arc::as_ptr(&context) as *mut c_void,
                            &mut queue,
                        ))?;
                    }
                    Ok(queue as usize)
                })();
                match result {
                    Ok(queue) => {
                        context.queue.lock().unwrap().pointer = queue;
                        let exit = tx.send(Ok(queue)).is_ok().then(|| unsafe { zs_run() });
                        // Synchronize producers before the C queue is destroyed. Reclaim any
                        // payloads left by an unexpected loop exit; each reply fails on drop.
                        let mut queue = context.queue.lock().unwrap();
                        queue.stopping = true;
                        context.closed.store(true, Ordering::Release);
                        for payload in queue.pending.drain() {
                            unsafe {
                                drop(Box::from_raw(payload as *mut Command));
                            }
                        }
                        unsafe {
                            zs_close();
                        }
                        if let Some(code) = exit {
                            if code != 0 || !context.shutdown_started.load(Ordering::Acquire) {
                                let sink = context.sink.read().unwrap().clone();
                                if let Some(events) = context.events.lock().unwrap().as_ref() {
                                    let _ = events.send((
                                        sink,
                                        EngineEvent::Stopped(format!(
                                            "Native engine loop exited unexpectedly (error {code})"
                                        )),
                                    ));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
                context.closed.store(true, Ordering::Release);
                ACQUIRED.store(false, Ordering::Release);
            })
            .map_err(|e| {
                ACQUIRED.store(false, Ordering::Release);
                EngineError::Startup(e.to_string())
            })?;
        match rx
            .await
            .map_err(|_| EngineError::Startup("Engine startup thread stopped".into()))?
        {
            Ok(_pointer) => Ok(Arc::new(Self {
                shared,
                thread: Mutex::new(Some(thread)),
                dispatch: Mutex::new(Some(dispatch)),
            })),
            Err(error) => {
                let _ = thread.join();
                shared.events.lock().unwrap().take();
                let _ = dispatch.join();
                Err(error)
            }
        }
    }
    fn enqueue(
        &self,
        intent: Intent,
    ) -> Result<oneshot::Receiver<Result<Reply, EngineError>>, EngineError> {
        let mut queue = self.shared.queue.lock().unwrap();
        if queue.stopping || self.is_closed() {
            return Err(EngineError::Disconnected);
        }
        if self.shared.queued.load(Ordering::Acquire) >= 128 {
            return Err(EngineError::Rejected(
                "Native engine queue is full; action was not sent".into(),
            ));
        }
        let (tx, rx) = oneshot::channel();
        let command = Box::into_raw(Box::new(Command { intent, reply: tx }));
        self.shared.queued.fetch_add(1, Ordering::AcqRel);
        queue.pending.insert(command as usize);
        let code = unsafe { zs_push(queue.pointer as *mut c_void, command.cast()) };
        if code != 0 {
            queue.pending.remove(&(command as usize));
            unsafe {
                drop(Box::from_raw(command));
            }
            self.shared.queued.fetch_sub(1, Ordering::AcqRel);
            check(code)?;
        }
        Ok(rx)
    }
    fn request_stop(&self) -> Result<(), EngineError> {
        let mut queue = self.shared.queue.lock().unwrap();
        if self.is_closed() {
            return Err(EngineError::Disconnected);
        }
        // Admission cannot depend on the fallible nonblocking mqueue write.
        // The native timer observes this durable request on the owning thread.
        queue.stopping = true;
        self.shared.stop_requested.store(true, Ordering::Release);
        Ok(())
    }
    async fn stop(&self) {
        let _ = self.request_stop();
        let thread = self.thread.lock().unwrap().take();
        if let Some(thread) = thread {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
        self.shared.events.lock().unwrap().take();
        let dispatch = self.dispatch.lock().unwrap().take();
        if let Some(dispatch) = dispatch {
            let _ = tokio::task::spawn_blocking(move || dispatch.join()).await;
        }
    }
}
impl Engine for NativeEngine {
    fn execute(&self, intent: Intent) -> Task<'_, Result<Reply, EngineError>> {
        Box::pin(async move {
            if matches!(intent, Intent::Stop) {
                self.request_stop()?;
                return Ok(Reply::default());
            }
            let rx = self.enqueue(intent)?;
            tokio::time::timeout(std::time::Duration::from_secs(4), rx)
                .await
                .map_err(|_| EngineError::AcknowledgmentTimeout)?
                .map_err(|_| EngineError::Disconnected)?
        })
    }
    fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }
}
impl Drop for NativeEngine {
    fn drop(&mut self) {
        let _ = self.request_stop();
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
        self.shared.events.lock().unwrap().take();
        if let Some(dispatch) = self.dispatch.lock().unwrap().take() {
            let _ = dispatch.join();
        }
    }
}
