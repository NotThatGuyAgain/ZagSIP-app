//! In-process intent fixture. No executable, sockets, config or credential files.
use super::*;
use serde_json::json;
use std::sync::{atomic::AtomicU32, Mutex};
#[derive(Default)]
pub struct Fixture {
    observed: Arc<Mutex<Vec<Value>>>,
    latest: Mutex<Option<Arc<Instance>>>,
    pub incoming: AtomicBool,
    pub multiple_calls: AtomicBool,
    pub reject_register: Arc<AtomicBool>,
    pub reject_next_start: AtomicBool,
    /// The retired account reports a registration failure while being replaced.
    pub retired_event: Arc<AtomicBool>,
    /// The TURN password of the latest applied account. Kept out of `observations`, which
    /// record only whether one was passed.
    traversal_password: Arc<Mutex<String>>,
}
impl Fixture {
    pub fn observations(&self) -> Vec<Value> {
        self.observed.lock().unwrap().clone()
    }
    /// The TURN password the engine received with the latest account.
    pub fn traversal_password(&self) -> String {
        self.traversal_password.lock().unwrap().clone()
    }
    pub fn emit(&self, event: EngineEvent) {
        if let Some(engine) = self.latest.lock().unwrap().as_ref() {
            (engine.sink)(event);
        }
    }
}
struct Instance {
    observed: Arc<Mutex<Vec<Value>>>,
    sink: Sink,
    closed: AtomicBool,
    registered: AtomicBool,
    expiry: AtomicU32,
    fail: AtomicBool,
    sip_outbound: AtomicBool,
    incoming: bool,
    multiple_calls: bool,
    reject_register: Arc<AtomicBool>,
    retired_event: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    traversal_password: Arc<Mutex<String>>,
}
impl EngineFactory for Fixture {
    fn start(
        &self,
        _: EngineSettings,
        sink: Sink,
    ) -> Task<'_, Result<Arc<dyn Engine>, EngineError>> {
        Box::pin(async move {
            if self.reject_next_start.swap(false, Ordering::AcqRel) {
                return Err(EngineError::Rejected("Fixture cannot start engine".into()));
            }
            self.observed
                .lock()
                .unwrap()
                .push(json!({"intent":"start"}));
            let engine = Arc::new(Instance {
                observed: self.observed.clone(),
                sink,
                closed: AtomicBool::new(false),
                registered: AtomicBool::new(false),
                expiry: AtomicU32::new(0),
                fail: AtomicBool::new(false),
                sip_outbound: AtomicBool::new(false),
                incoming: self.incoming.load(Ordering::Acquire),
                multiple_calls: self.multiple_calls.load(Ordering::Acquire),
                reject_register: self.reject_register.clone(),
                retired_event: self.retired_event.clone(),
                active: Arc::new(AtomicBool::new(false)),
                traversal_password: self.traversal_password.clone(),
            });
            *self.latest.lock().unwrap() = Some(engine.clone());
            Ok(engine as Arc<dyn Engine>)
        })
    }
}
fn call(sink: &Sink, kind: &str, direction: &str) {
    call_id(sink, kind, direction, "fixture-call-1");
}
fn call_id(sink: &Sink, kind: &str, direction: &str, id: &str) {
    sink(EngineEvent::Message(
        json!({"type":kind,"id":id,"peeruri":"sip:204@example.test","direction":direction,"param":""}),
    ));
}
impl Engine for Instance {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
    fn execute(&self, intent: Intent) -> Task<'_, Result<Reply, EngineError>> {
        Box::pin(async move {
            if self.is_closed() {
                return Err(EngineError::Disconnected);
            }
            let observation = match &intent {
                Intent::ApplyAccount {
                    profile,
                    traversal_password,
                    sip_instance,
                    ..
                } => {
                    let nat = crate::account::media_nat(profile);
                    let instance = if profile.sip_outbound { sip_instance.as_str() } else { "" };
                    json!({"intent":"applyAccount","profile":profile,"mediaNat":{"module":nat.module,"server":nat.server,"username":nat.username,"credentials":nat.credentials,"hasPassword":!traversal_password.is_empty()},"sipInstance":instance})
                }
                Intent::Register => {
                    json!({"intent":"register","expirySeconds":self.expiry.load(Ordering::Acquire)})
                }
                Intent::RegistrationInfo => json!({"intent":"registrationInfo"}),
                Intent::Dial(target) => json!({"intent":"dial","target":target}),
                Intent::Answer(id) => json!({"intent":"answer","id":id}),
                Intent::Hangup(id) => json!({"intent":"hangup","id":id}),
                Intent::Hold(id, on) => json!({"intent":"hold","id":id,"on":on}),
                Intent::Mute(id, on) => json!({"intent":"mute","id":id,"on":on}),
                Intent::Dtmf(id, digits) => json!({"intent":"dtmf","id":id,"digits":digits}),
                Intent::Disconnect => json!({"intent":"disconnect"}),
                Intent::Stop => json!({"intent":"stop"}),
            };
            self.observed.lock().unwrap().push(observation);
            match intent {
                Intent::ApplyAccount {
                    profile,
                    traversal_password,
                    ..
                } => {
                    *self.traversal_password.lock().unwrap() = traversal_password;
                    if self.retired_event.load(Ordering::Acquire) {
                        (self.sink)(EngineEvent::Message(
                            json!({"type":"REGISTER_FAIL","param":"Retired account"}),
                        ));
                    }
                    (self.sink)(EngineEvent::AccountReplaced);
                    self.expiry
                        .store(profile.register_interval(), Ordering::Release);
                    self.registered.store(false, Ordering::Release);
                    self.fail
                        .store(profile.server == "register-fail.test", Ordering::Release);
                    self.sip_outbound
                        .store(profile.sip_outbound, Ordering::Release);
                    if profile.headers.iter().any(|h| h.name == "X-Fail") {
                        let sink = self.sink.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                            sink(EngineEvent::Message(json!({"type":"REGISTER_OK"})));
                        });
                        return Err(EngineError::Rejected("Fixture rejected header".into()));
                    }
                }
                Intent::Register if self.expiry.load(Ordering::Acquire) == 0 => {}
                Intent::Register => {
                    if self.reject_register.load(Ordering::Acquire) {
                        return Err(EngineError::Rejected("Fixture cannot register now".into()));
                    }
                    let fail = self.fail.load(Ordering::Acquire);
                    self.registered.store(!fail, Ordering::Release);
                    let mut event = json!({"type":if fail {"REGISTER_FAIL"} else {"REGISTER_OK"},"param":if fail {"408 Request Timeout"} else {"200 OK"}});
                    if !fail && self.sip_outbound.load(Ordering::Acquire) {
                        // As if the registrar answered Require: outbound without a Flow-Timer.
                        event["sipOutbound"] = json!({"negotiated":true,"transport":"udp","keepAlive":"stun","intervalSeconds":29,"flowTimer":false});
                    }
                    (self.sink)(EngineEvent::Message(event));
                }
                Intent::RegistrationInfo
                    if self.multiple_calls && !self.active.swap(true, Ordering::AcqRel) =>
                {
                    call_id(&self.sink, "CALL_INCOMING", "incoming", "fixture-call-2");
                    call(&self.sink, "CALL_ESTABLISHED", "outgoing");
                }
                Intent::RegistrationInfo
                    if self.incoming && !self.active.swap(true, Ordering::AcqRel) =>
                {
                    call(&self.sink, "CALL_INCOMING", "incoming")
                }
                Intent::Dial(target) => {
                    if target == "ack-timeout" {
                        return Err(EngineError::AcknowledgmentTimeout);
                    }
                    if target == "sip:timed-out-rejection@example.test" {
                        return Err(EngineError::Rejected(
                            "Fixture rejected target after upstream timed out".into(),
                        ));
                    }
                    if target == "sip:reject@example.test" {
                        return Err(EngineError::Rejected("Fixture rejected the target".into()));
                    }
                    self.active.store(true, Ordering::Release);
                    if target == "pending-with-incoming" {
                        call_id(&self.sink, "CALL_INCOMING", "incoming", "fixture-call-2");
                    } else if target != "pending" {
                        let sink = self.sink.clone();
                        let active = self.active.clone();
                        tokio::spawn(async move {
                            if target == "slow" {
                                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                            }
                            if !active.load(Ordering::Acquire) {
                                return;
                            }
                            call(&sink, "CALL_OUTGOING", "outgoing");
                            call(&sink, "CALL_ESTABLISHED", "outgoing");
                            sink(EngineEvent::Log(EngineLog::native(
                                true,
                                "UDP",
                                "INVITE sip:204@example.test SIP/2.0\r\nCall-ID: fixture-call-1\r\nCSeq: 1 INVITE\r\nAuthorization: Digest username=\"fixture\", realm=\"example.test\", nonce=\"fixture-nonce\", uri=\"sip:204@example.test\", response=\"secret-fixture-value\", qop=auth, cnonce=\"secret-fixture-cnonce\", nc=00000001\r\nContent-Length: 0\r\n\r\n",
                                crate::model::SipCapture {
                                    source: Some(std::net::SocketAddr::from(([192, 0, 2, 10], 5060))),
                                    destination: Some(std::net::SocketAddr::from(([192, 0, 2, 20], 5080))),
                                    captured_at_us: Some(chrono::Utc::now().timestamp_micros()),
                                },
                            )));
                        });
                    }
                }
                Intent::Answer(id) => call_id(&self.sink, "CALL_ESTABLISHED", "incoming", &id),
                Intent::Hangup(id) => {
                    self.active.store(false, Ordering::Release);
                    call_id(
                        &self.sink,
                        "CALL_CLOSED",
                        "outgoing",
                        id.as_deref().unwrap_or("fixture-call-1"),
                    );
                }
                Intent::Dtmf(_, digits) if digits == "888" => {
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await
                }
                Intent::Dtmf(_, digits) if digits == "999" => {
                    self.closed.store(true, Ordering::Release);
                    (self.sink)(EngineEvent::Stopped("Fixture engine stopped".into()));
                }
                Intent::Disconnect | Intent::Stop => {
                    self.traversal_password.lock().unwrap().clear();
                    self.active.store(false, Ordering::Release);
                    self.closed.store(true, Ordering::Release);
                }
                _ => {}
            }
            Ok(Reply {
                registered: self.registered.load(Ordering::Acquire),
            })
        })
    }
}
