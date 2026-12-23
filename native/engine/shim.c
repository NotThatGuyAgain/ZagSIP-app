/* Pin-specific API stays in C. No upstream layouts/enums/varargs cross into Rust. */
#include <string.h>
#ifdef _MSC_VER
#pragma warning(push)
#pragma warning(disable: 4115 4100)
#endif
#include <re.h>
#include <baresip.h>
#ifdef _MSC_VER
#undef warning
#pragma warning(pop)
#endif
#ifdef _WIN32
#include <windows.h>
#endif

struct zs_event {
    int kind;
    const char *name, *id, *peer, *aor, *text;
    int outgoing;
    size_t len;
    const char *src_ip, *dst_ip;
    uint16_t src_port, dst_port;
    uint64_t captured_at_us;
};
typedef void (event_h)(const struct zs_event *, void *);
typedef void (command_h)(void *, void *);
typedef int (stopping_h)(void *);
static struct ua *current;
static uint32_t requested_expiry;
static struct play *tone;
static event_h *host_event;
static command_h *host_command;
static stopping_h *host_stopping;
static void *host;
static bool ready_re, ready_conf, ready_async, ready_baresip, ready_ua, ready_event;
static struct config pristine;
static struct mqueue *queue;
static struct tmr stop_timer;
static struct tmr admission_timer;
/* RFC 5626 flow retirement. On UDP libre stops a flow's keep-alive once its registration
   client is gone; a TCP/TLS connection keeps pinging (transp.c reschedules it regardless).
   A registration client holds the SIP stack, so references above the idle count are
   clients still unregistering. Once they are done (or after FLOW_RETIRE_MS), the SIP
   transports are rebuilt, which closes the retired flow, and a deferred REGISTER goes out
   on a fresh one. */
enum { FLOW_RETIRE_MS = 4000 };
static struct tmr flow_timer;
static uint32_t idle_sip_refs;
static uint64_t flow_deadline;
static bool flow_used, flow_retiring, register_deferred;
/* SRTP is required for the current account; see zs_media_security. */
static bool require_srtp;
static struct tmr secure_timer;
#define SRTP_REQUIRED "Secure audio was not negotiated; this account requires SRTP"
#ifdef ZAGSIP_TEST_FIXTURE
static struct tmr fault_timer;
static uint64_t fault_after_ms;
static int fault_error, reject_queue;
void zs_test_configure(uint64_t after_ms, int reject) {
    fault_after_ms=after_ms; reject_queue=reject; fault_error=0;
}
static void fail_loop(void *arg) { (void)arg; fault_error=EIO; re_cancel(); }
#endif
static void exited(void *arg) { (void)arg; re_cancel(); }
static void force_stop(void *arg) { (void)arg; ua_stop_all(true); }
void zs_stop(void) {
    current=NULL; flow_retiring=register_deferred=false; tmr_cancel(&flow_timer);
    tone=mem_deref(tone);
    tmr_start(&stop_timer,1500,force_stop,NULL);
    ua_stop_all(false);
}
/* Independent of the command queue: even a broken/full wake socket cannot
   strand shutdown admission. All libre calls still run on the engine thread. */
static void poll_shutdown(void *arg) {
    (void)arg;
    if (host_stopping(host)) zs_stop();
    else tmr_start(&admission_timer,50,poll_shutdown,NULL);
}
/* The pinned srtp module accepts an SDP answer without a usable key and would then send
   plain RTP. `wait_secure` stops that; this ends the call instead of leaving it silent.
   One timer checks every call, because a handler may not free its own call. */
static void check_secure(void *arg) {
    struct le *le;
    uint32_t next=0;
    (void)arg;
    if (!current || !require_srtp) return;
    le=list_head(ua_calls(current));
    while (le) {
        struct call *call=le->data;
        struct stream *audio=audio_strm(call_audio(call));
        le=le->next;
        if (call_state(call)!=CALL_STATE_ESTABLISHED) continue;
        if (stream_is_secure(audio) && sdp_media_has_media(stream_sdpmedia(audio))) continue;
        /* ICE can still be connecting after the call is established. */
        if (!str_cmp(account_medianat(ua_account(current)),"ice") && call_duration(call)<10) { next=500; continue; }
        ua_hangup(current,call,488,SRTP_REQUIRED);
    }
    if (next) tmr_start(&secure_timer,next,check_secure,NULL);
}
static void event_cb(enum bevent_ev ev, struct bevent *e, void *arg) {
    struct ua *ua = bevent_get_ua(e);
    struct call *call = bevent_get_call(e);
    struct zs_event out = {0};
    char reason[256];
    (void)arg;
    if (!current || ua != current) return; /* Reject events from retired account generations. */
    out.kind=1; out.name=bevent_str(ev); out.text=bevent_get_text(e);
    out.aor=account_aor(ua_account(ua));
    if (ev == BEVENT_CALL_MENC) {
        /* "<event>,audio,<suite>". Report only a stream the engine really encrypts. */
        const char *suite=out.text ? strrchr(out.text,',') : NULL;
        if (!call || !suite || !stream_is_secure(audio_strm(call_audio(call)))) return;
        out.text=suite+1;
    }
    if (require_srtp && (ev == BEVENT_CALL_ESTABLISHED || ev == BEVENT_CALL_REMOTE_SDP))
        tmr_start(&secure_timer,1,check_secure,NULL);
    if (call) { out.id=call_id(call); out.peer=call_peeruri(call); out.outgoing=call_is_outgoing(call); }
    if (ev == BEVENT_CALL_CLOSED && require_srtp && call) {
        if (!out.outgoing && !str_isset(out.id)) {
            /* Refused before the engine gave it a Call-ID, so it never shows as a call. */
            struct zs_event note={0};
            note.kind=3; note.name="warn";
            note.text="Rejected an incoming call: this account requires SRTP, and the caller offered no usable SRTP audio.";
            if (host_event) host_event(&note,host);
        } else if (out.outgoing && out.text && !strncmp(out.text,"488",3)) {
            (void)re_snprintf(reason,sizeof(reason),"%s (this account requires SRTP; the other side may not support it)",out.text);
            out.text=reason;
        }
    }
    if (ev == BEVENT_CALL_INCOMING) {
        (void)play_file(&tone, baresip_player(), "ring.wav", -1, NULL, NULL);
    }
    if (ev == BEVENT_CALL_RINGING) {
        (void)play_file(&tone, baresip_player(), "ringback.wav", -1, NULL, NULL);
    }
    if (ev == BEVENT_CALL_ESTABLISHED || ev == BEVENT_CALL_CLOSED) tone=mem_deref(tone);
    if (ev == BEVENT_CALL_ESTABLISHED && call) (void)uag_hold_others(call);
    if (host_event) host_event(&out,host);
}
static uint64_t capture_time_us(void) {
#ifdef _WIN32
    FILETIME now;
    GetSystemTimePreciseAsFileTime(&now);
    uint64_t ticks = ((uint64_t)now.dwHighDateTime << 32) | now.dwLowDateTime;
    /* FILETIME counts 100 ns ticks since 1601. */
    return (ticks - 116444736000000000ULL) / 10;
#else
    return tmr_jiffies_rt_usec();
#endif
}

static void trace_cb(bool tx, enum sip_transp tp, const struct sa *src, const struct sa *dst, const uint8_t *pkt, size_t len, void *arg) {
    struct zs_event out={0};
    char src_ip[64], dst_ip[64];
    (void)arg;
    if (len>128*1024) return;
    out.captured_at_us = capture_time_us();
    if (src && sa_isset(src, SA_PORT) && !sa_ntop(src, src_ip, sizeof(src_ip))) {
        out.src_ip = src_ip;
        out.src_port = sa_port(src);
    }
    if (dst && sa_isset(dst, SA_PORT) && !sa_ntop(dst, dst_ip, sizeof(dst_ip))) {
        out.dst_ip = dst_ip;
        out.dst_port = sa_port(dst);
    }
    out.kind=2; out.name=sip_transp_name(tp); out.text=(const char *)pkt; out.len=len; out.outgoing=tx;
    if (host_event) host_event(&out,host);
}
static void log_cb(uint32_t level, const char *msg) {
    struct zs_event out={0}; out.kind=3; out.name=level>=LEVEL_WARN ? "warn":"info"; out.text=msg;
    if (host_event) host_event(&out,host);
}
static struct log logger = {{0},log_cb};
static void queue_cb(int id, void *data, void *arg) { (void)id; (void)arg; host_command(data,host); }
static int send_register(void) {
    const char *nat=account_sipnat(ua_account(current));
    flow_used = nat && !str_casecmp(nat,"outbound");
    return ua_register(current);
}
static void reset_flows(void *arg) {
    int err;
    (void)arg;
    if (mem_nrefs(uag_sip())>idle_sip_refs && tmr_jiffies()<flow_deadline) {
        tmr_start(&flow_timer,20,reset_flows,NULL);
        return;
    }
    flow_retiring=false;
    /* Rebuilding the transports would also drop a call's connection. */
    if (current && !list_isempty(ua_calls(current)))
        loglv(LEVEL_WARN,"zagsip: a call is active, so the retired SIP outbound flow stays open\n");
    else if ((err=uag_reset_transp(false,false)) != 0)
        loglv(LEVEL_WARN,"zagsip: cannot rebuild the SIP transports: %m\n",err);
    if (register_deferred && current) {
        register_deferred=false;
        if ((err=send_register()) != 0)
            (void)bevent_ua_emit(BEVENT_REGISTER_FAIL,current,"%m",err);
    }
}
/* Called after the flow's registration client is released: it unregisters first. */
static void retire_flow(void) {
    flow_used=false; flow_retiring=true;
    flow_deadline=tmr_jiffies()+FLOW_RETIRE_MS;
    tmr_start(&flow_timer,0,reset_flows,NULL);
}
void zs_disconnect(void) {
    struct ua *old=current; current=NULL; tone=mem_deref(tone); register_deferred=false;
    require_srtp=false; tmr_cancel(&secure_timer);
    /* ua_destroy/sipreg's destructor own unregistering. Sending another
       unregister while REGISTER is pending creates two replies to retired state. */
    if (old) {
        (void)account_set_auth_pass(ua_account(old),NULL);
        (void)account_set_stun_pass(ua_account(old),NULL);
        ua_destroy(old);
        if (flow_used) retire_flow();
    }
}
void zs_close(void) {
    tmr_cancel(&admission_timer);
#ifdef ZAGSIP_TEST_FIXTURE
    tmr_cancel(&fault_timer);
#endif
    tmr_cancel(&stop_timer);
    zs_disconnect();
    tmr_cancel(&flow_timer);
    flow_used=flow_retiring=register_deferred=false;
    queue=mem_deref(queue);
    if (ready_event) bevent_unregister(event_cb);
    if (ready_ua) { sip_set_trace_handler(uag_sip(),NULL); uag_set_exit_handler(NULL,NULL); ua_close(); }
    module_app_unload();
    if (ready_conf) conf_close();
    if (ready_baresip) baresip_close();
    mod_close();
    if (ready_async) re_thread_async_close();
    log_unregister_handler(&logger);
    if (ready_re) libre_close();
    *conf_config()=pristine;
    host_event=NULL; host_command=NULL; host_stopping=NULL; host=NULL;
    ready_event=ready_ua=ready_baresip=ready_async=ready_conf=ready_re=false;
}
int zs_init(const char *config, const char *software, const char *modules, event_h *eh, command_h *ch, stopping_h *sh, void *ctx, void **out) {
    int err; char *copy=NULL, *p;
    pristine=*conf_config(); host_event=eh; host_command=ch; host_stopping=sh; host=ctx;
    log_enable_stdout(false); log_enable_color(false); log_register_handler(&logger);
    err=libre_init(); if(err) goto fail; ready_re=true;
    err=conf_configure_buf((const uint8_t *)config,strlen(config)); if(err) goto fail; ready_conf=true;
    err=re_thread_async_init(4); if(err) goto fail; ready_async=true;
    err=baresip_init(conf_config()); if(err) goto fail; ready_baresip=true;
    /* Upstream excludes loopback from automatic interface discovery. Retain
       normal interfaces and add it before ua_init allocates SIP transports. */
    { struct sa local; err=sa_set_str(&local,"127.0.0.1",0);
      if(!err) err=net_add_address(baresip_network(),&local);
      if(err) goto fail; }
    err=ua_init(software,true,true,true); if(err) goto fail; ready_ua=true;
    uag_set_exit_handler(exited,NULL);
    err=str_dup(&copy,modules); if(err) goto fail;
    p=strtok(copy,";");
    while(p) { err=module_load(".",p); if(err) goto fail; p=strtok(NULL,";"); }
    copy=mem_deref(copy);
    idle_sip_refs=mem_nrefs(uag_sip());
    /* The module's own object, exposed as const. Without this a stream that requires SRTP
       starts sending before a key is in place. */
    { struct menc *required=(struct menc *)menc_find(baresip_mencl(),"srtp-mand");
      if (required) required->wait_secure=true; }
    err=bevent_register(event_cb,NULL); if(err) goto fail; ready_event=true;
    sip_set_trace_handler(uag_sip(),trace_cb);
    err=mqueue_alloc(&queue,queue_cb,NULL); if(err) goto fail;
    tmr_start(&admission_timer,50,poll_shutdown,NULL);
#ifdef ZAGSIP_TEST_FIXTURE
    if (fault_after_ms) tmr_start(&fault_timer,fault_after_ms,fail_loop,NULL);
#endif
    *out=queue; return 0;
fail:
    mem_deref(copy); zs_close(); return err;
}
int zs_push(void *q, void *data) {
#ifdef ZAGSIP_TEST_FIXTURE
    if (reject_queue) return EIO;
#endif
    return mqueue_push(q,0,data);
}
int zs_run(void) {
    int err=re_main(NULL);
#ifdef ZAGSIP_TEST_FIXTURE
    if (!err) err=fault_error;
#endif
    return err;
}
int zs_account(const char *uri, const char *user, const char *password, const char *display, const char *proxy, uint32_t expiry_seconds) {
    struct ua *ua=NULL; struct account *acc; int err;
    zs_disconnect();
    /* The instance ID is engine-global (uag_cfg() is conf_config()->sip); each account sets
       its own via zs_sip_outbound. */
    conf_config()->sip.uuid[0]='\0';
    err=ua_alloc(&ua,uri); if(err) return err;
    acc=ua_account(ua);
    err=account_set_auth_user(acc,user); if(err) goto fail;
    err=account_set_auth_pass(acc,*password ? password : NULL); if(err) goto fail;
    err=account_set_display_name(acc,display); if(err) goto fail;
    if (*proxy) { err=account_set_outbound(acc,proxy,0); if(err) goto fail; }
    current=ua; requested_expiry=expiry_seconds; return 0;
fail:
    account_set_auth_pass(acc,NULL); ua_destroy(ua); return err;
}
/* Media NAT for the current account; an empty module leaves it off. Credentials go
   through setters only, so they never appear in a URI, log line or SIP message. The
   pinned modules accept: stun = stun: over UDP; turn = turn: over UDP or TCP (with
   user and password); ice = optional stun:/turn: server over UDP. */
int zs_media_nat(const char *mnat, const char *server, const char *user, const char *pass) {
    struct account *acc; int err;
    if (!current) return ENOENT;
    if (!*mnat) return 0;
    acc=ua_account(current);
    err=account_set_medianat(acc,mnat); if(err) return err;
    err=account_set_stun_uri(acc,*server ? server : NULL); if(err) return err;
    err=account_set_stun_user(acc,*user ? user : NULL); if(err) return err;
    return account_set_stun_pass(acc,*pass ? pass : NULL);
}
/* RFC 5626 SIP outbound for the current account; an empty instance leaves it off. The UA
   then registers with reg-id and +sip.instance through its outbound proxy, and libre keeps
   the flow alive only after a 2xx with Require: outbound (STUN on UDP, CRLF on TCP/TLS),
   at the Flow-Timer interval or libre's default. libre has no manual interval. Without an
   instance ID baresip adds neither gruu nor +sip.instance, as before. */
int zs_sip_outbound(const char *instance) {
    if (!current) return ENOENT;
    if (!*instance) return 0;
    if (strlen(instance) >= sizeof(conf_config()->sip.uuid)) return EINVAL;
    str_ncpy(conf_config()->sip.uuid, instance, sizeof(conf_config()->sip.uuid));
    return account_set_sipnat(ua_account(current), "outbound");
}
/* SDES-SRTP policy for the current account: 0 off, 1 optional (offers a key but accepts
   plain RTP), 2 required (RTP/SAVP only, and calls without a negotiated key are ended). */
int zs_media_security(int policy) {
    int err;
    if (!current) return ENOENT;
    err=account_set_mediaenc(ua_account(current),policy==2 ? "srtp-mand" : policy==1 ? "srtp" : NULL);
    require_srtp=!err && policy==2;
    return err;
}
int zs_media_required(void) { return require_srtp; }
int zs_header(const char *name, const char *value) {
    struct pl n={name,strlen(name)}, v={value,strlen(value)};
    return current ? ua_add_custom_hdr(current,&n,&v) : ENOENT;
}
int zs_register(void) {
    int err;
    if (!current) return ENOENT;
    if (!requested_expiry) return 0;
    err=account_set_regint(ua_account(current),requested_expiry);
    if (err) return err;
    /* With a nonzero interval, baresip only uses this fallback while
       registered. Direct accounts must keep matching their own username. */
    ua_set_catchall(current,true);
    if (flow_used) {
        /* Registering again starts a new flow: retire the old one first. Its client
           unregisters without an UNREGISTERING event, as the account stays applied. */
        struct ua *ua=current;
        current=NULL; ua_stop_register(ua); current=ua;
        retire_flow();
    }
    if (flow_retiring) { register_deferred=true; return 0; }
    return send_register();
}
/* Called synchronously on the engine thread at REGISTER_OK. */
uint32_t zs_effective_expiry(void) {
    struct odict *state = NULL;
    uint64_t expiry = 0;
    if (current && !odict_alloc(&state, 8) && !ua_state_json_api(state, current)) {
        const struct odict *reg = odict_get_object(state, "registration");
        if (reg) (void)odict_get_number(reg, &expiry, "expires");
    }
    mem_deref(state);
    return (uint32_t)expiry;
}
int zs_registered(void) { return current && ua_isregistered(current); }
int zs_call(int op, const char *id, const char *value, int on) {
    struct call *call; int err=0; char *target=NULL; const char *digit;
    if(!current) return ENOENT;
    if(op==1) {
        struct pl uri={value,strlen(value)};
        err=account_uri_complete_strdup(ua_account(current),&target,&uri);
        if(!err) err=ua_connect(current,NULL,NULL,target,VIDMODE_OFF);
        mem_deref(target); return err;
    }
    call=*id ? uag_call_find(id) : NULL;
    if (!*id && op==3) {
        struct le *le;
        /* A pending outbound cancellation must never select a newer incoming call. */
        LIST_FOREACH(ua_calls(current),le) {
            struct call *candidate=le->data;
            if (call_is_outgoing(candidate)) { call=candidate; break; }
        }
    }
    if(!call) return ENOENT;
    switch(op) {
    case 2: tone=mem_deref(tone); return ua_hold_answer(current,call,VIDMODE_OFF);
    case 3: ua_hangup(current,call,0,NULL); return 0;
    case 4: return call_hold(call,on!=0);
    case 5: audio_mute(call_audio(call),on!=0); return 0;
    case 6:
        for(digit=value; *digit && !err; ++digit) { err=call_send_digit(call,*digit); if(!err) err=call_send_digit(call,0x04); }
        return err;
    default: return EINVAL;
    }
}
