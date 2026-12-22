use serde_json::json;
use zagsip_core::{account, model::EngineSettings};

#[test]
fn saving_an_account_retains_the_secret_without_creating_engine_files() {
    let directory = tempfile::tempdir().unwrap();
    let settings = EngineSettings::default();
    let input = serde_json::from_value(json!({ "server": "sip.example.test:5060", "username": "1200", "authUsername": "trunk-auth", "password": "test-p@ss!$#", "transport": "tcp" })).unwrap();
    account::save(directory.path(), &settings, input).unwrap();
    assert!(!directory.path().join("account/accounts").exists());
    assert!(!directory.path().join("account/config").exists());
    let profile = serde_json::to_string(&account::load(directory.path())).unwrap();
    assert!(!profile.contains("test-p@ss"));
    assert!(profile.contains("\"hasPassword\":true"));
    let unchanged = serde_json::from_value(json!({ "server": "sip.example.test", "username": "1200", "transport": "udp", "password": "" })).unwrap();
    account::save(directory.path(), &settings, unchanged).unwrap();
    assert!(account::load(directory.path()).has_password);
    let disk = std::fs::read_to_string(directory.path().join("accounts.json")).unwrap();
    assert!(!disk.contains("test-p@ss"));
}

/// Save `fields` over a valid account with a password, returning the validation result.
fn save_with(directory: &std::path::Path, fields: serde_json::Value) -> Result<(), String> {
    let mut input =
        json!({"server":"example.test", "username":"1200", "password":"secret", "transport":"udp"});
    input
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    account::save(
        directory,
        &EngineSettings::default(),
        serde_json::from_value(input).unwrap(),
    )
    .map(|_| ())
}

#[test]
fn invalid_fields_cannot_inject_another_account_or_config_entry() {
    let directory = tempfile::tempdir().unwrap();
    for invalid in [
        json!({"password":"line\nmodule_app malicious"}),
        json!({"password":"line\rbreak"}),
        json!({"server":"example.test>;regint=1"}),
        json!({"server":"example.test;auth_pass=oops"}),
        json!({"domain":"example.test\r\nmodule_app malicious"}),
        json!({"username":"1200>;outbound=sip:evil.test"}),
        json!({"outboundProxy":"sip:proxy.example.test>;regint=1"}),
        json!({"outboundProxy":"sip:proxy.example.test\r\nRoute: <sip:evil.test>"}),
    ] {
        assert!(
            save_with(directory.path(), invalid.clone()).is_err(),
            "{invalid}"
        );
    }
    assert!(!directory.path().join("account/accounts").exists());
}

#[test]
fn passwords_may_contain_any_printable_characters() {
    let directory = tempfile::tempdir().unwrap();
    for password in [
        "abc;auth_pass=oops",
        "space value",
        "q\"uote<angle>",
        "é€ 100%",
    ] {
        save_with(directory.path(), json!({ "password": password })).unwrap();
    }
    assert!(save_with(directory.path(), json!({"password":"x".repeat(257)})).is_err());
}

#[test]
fn server_and_domain_accept_hosts_with_optional_ports() {
    let directory = tempfile::tempdir().unwrap();
    for host in [
        "example.test",
        "pbx-1.example.test:5080",
        "example.test.:5060",
        "192.0.2.10:5060",
        "[2001:db8::1]",
        "[2001:db8::1]:5070",
    ] {
        save_with(directory.path(), json!({ "server": host })).unwrap();
        save_with(directory.path(), json!({ "domain": host })).unwrap();
    }
    save_with(directory.path(), json!({ "domain": "" })).unwrap();
    for host in [
        "",
        "sip:example.test",
        "1200@example.test",
        "example.test/path",
        "example.test:",
        "example.test:0",
        "example.test:65536",
        "example.test:50a",
        "2001:db8::1",
        "[2001:db8::1",
        "[2001:db8::1]5060",
        "[2001:db8::1]:",
        "[example.test]",
        "-example.test",
        "exa_mple.test",
        "example..test",
        "exa mple.test",
    ] {
        assert!(
            save_with(directory.path(), json!({ "server": host })).is_err(),
            "server {host}"
        );
        if !host.is_empty() {
            assert!(
                save_with(directory.path(), json!({ "domain": host })).is_err(),
                "domain {host}"
            );
        }
    }
}

#[test]
fn outbound_proxies_are_sip_uris_with_ports_and_parameters() {
    let directory = tempfile::tempdir().unwrap();
    for proxy in [
        "sip:proxy.example.test",
        "sip:proxy.example.test:5061;transport=tcp",
        "SIP:proxy.example.test;transport=TLS;lr",
        "sip:192.0.2.10:5060;transport=udp",
        "sip:[2001:db8::1]:5060;transport=tcp;lr",
        "sip:proxy.example.test;maddr=192.0.2.11",
    ] {
        save_with(directory.path(), json!({ "outboundProxy": proxy }))
            .unwrap_or_else(|e| panic!("{proxy}: {e}"));
    }
    for proxy in [
        "proxy.example.test",
        "sip:",
        "sips:proxy.example.test",
        "sip:user@proxy.example.test",
        "sip:proxy.example.test?Route=x",
        "sip:proxy.example.test;transport=sctp",
        "sip:proxy.example.test;transport",
        "sip:proxy.example.test;;lr",
        "sip:proxy.example.test,sip:other.example.test",
        "sip:proxy.example.test:99999",
        "sip:2001:db8::1",
        "sip:proxy example.test",
    ] {
        assert!(
            save_with(directory.path(), json!({ "outboundProxy": proxy })).is_err(),
            "{proxy}"
        );
    }
}

#[test]
fn a_separate_domain_with_an_outbound_proxy_would_ignore_the_server() {
    let directory = tempfile::tempdir().unwrap();
    let error = save_with(directory.path(), json!({"server":"sbc.example.test","domain":"example.test","outboundProxy":"sip:proxy.example.test"})).unwrap_err();
    assert!(error.contains("proxy"), "{error}");
    save_with(directory.path(), json!({"server":"example.test","domain":"example.test","outboundProxy":"sip:proxy.example.test"})).unwrap();
}

#[test]
fn display_names_and_headers_round_trip_without_allowing_protocol_injection() {
    let directory = tempfile::tempdir().unwrap();
    let input = serde_json::from_value(json!({"server":"example.test", "username":"1200", "password":"secret", "transport":"udp", "displayName":"Test User", "headers":[{"name":"X-Trace", "value":"a value 100% = yes"}]})).unwrap();
    account::save(directory.path(), &EngineSettings::default(), input).unwrap();
    let profile = account::load(directory.path());
    assert_eq!(profile.display_name, "Test User");
    assert_eq!(profile.headers[0].value, "a value 100% = yes");
    for name in [
        "From",
        "f",
        "VIA",
        "v",
        "To",
        "t",
        "Call-ID",
        "i",
        "Contact",
        "m",
        "Content-Type",
        "c",
        "Content-Length",
        "l",
        "CSeq",
        "User-Agent",
        "Authorization",
        "Proxy-Authorization",
        "Expires",
        "Max-Forwards",
        "Route",
        "Record-Route",
        "Bad Name",
        "Bad:Name",
        "ümlaut",
    ] {
        assert!(
            account::validate_header(&account::Header {
                name: name.into(),
                value: "test".into()
            })
            .is_err(),
            "{name}"
        );
    }
    for value in ["value\r\nInjected: yes", "a\tb", "a\0b"] {
        assert!(account::validate_header(&account::Header {
            name: "X-Test".into(),
            value: value.into()
        })
        .is_err());
    }
    for display in ["a\"b", "a\\b", "a<b", "a>b", "a\nb", &"x".repeat(65)] {
        let input = serde_json::from_value(json!({"server":"example.test", "username":"1200", "password":"secret", "transport":"udp", "displayName":display})).unwrap();
        assert!(account::save(directory.path(), &EngineSettings::default(), input).is_err());
    }
}

#[test]
fn older_profiles_default_to_no_display_name_or_custom_headers() {
    let profile: account::AccountProfile =
        serde_json::from_value(json!({"server":"example.test", "username":"1200"})).unwrap();
    assert!(profile.display_name.is_empty());
    assert!(profile.headers.is_empty());
    assert_eq!(profile.transport, "udp");
}

fn profile(value: serde_json::Value) -> account::AccountProfile {
    serde_json::from_value(value).unwrap()
}

#[test]
fn without_a_domain_the_server_is_the_identity_and_the_destination() {
    let addressing = account::addressing(&profile(
        json!({"server":"pbx.example.test:5080","username":"1200","transport":"tcp"}),
    ));
    assert_eq!(
        addressing.aor,
        "sip:1200@pbx.example.test:5080;transport=tcp"
    );
    assert_eq!(addressing.auth_username, "1200");
    assert_eq!(addressing.route, "");
}

#[test]
fn a_distinct_domain_is_the_identity_and_the_server_becomes_the_route() {
    let addressing = account::addressing(&profile(
        json!({"server":"[2001:db8::1]:5070","domain":"example.test","username":"1200","authUsername":"trunk-auth","transport":"tcp"}),
    ));
    assert_eq!(addressing.aor, "sip:1200@example.test;transport=tcp");
    assert_eq!(addressing.auth_username, "trunk-auth");
    assert_eq!(addressing.route, "sip:[2001:db8::1]:5070;transport=tcp");
    assert_eq!(
        account::address(&profile(
            json!({"server":"sbc.example.test","domain":"example.test","username":"1200"})
        )),
        "sip:1200@example.test"
    );

    let same = account::addressing(&profile(
        json!({"server":"Example.test","domain":"example.test","username":"1200"}),
    ));
    assert_eq!(same.aor, "sip:1200@example.test;transport=udp");
    assert_eq!(same.route, "");
}

#[test]
fn an_outbound_proxy_is_the_route_with_its_own_parameters() {
    let addressing = account::addressing(&profile(
        json!({"server":"example.test","username":"1200","transport":"tcp","outboundProxy":"sip:proxy.example.test:5061;transport=tls;lr"}),
    ));
    assert_eq!(addressing.aor, "sip:1200@example.test;transport=tcp");
    // The engine marks every Route as loose routing itself.
    assert_eq!(
        addressing.route,
        "sip:proxy.example.test:5061;transport=tls"
    );
}

#[cfg(feature = "test-fixture")]
fn legacy_profile(directory: &std::path::Path, password: Option<&str>) {
    std::fs::write(
        directory.join("account-profile.json"),
        json!({"displayName":"Lab desk","registrar":"pbx.example.test:5080","username":"1200","authUsername":"auth-1200","outboundProxy":"sip:proxy.example.test","transport":"tcp","headers":[{"name":"X-Lab","value":"one"}],"hasPassword":true}).to_string(),
    )
    .unwrap();
    if let Some(password) = password {
        account::testing::seed_legacy_password(directory, password);
    }
}

#[cfg(feature = "test-fixture")]
#[test]
fn the_single_legacy_profile_and_its_password_migrate_once_as_the_active_account() {
    let directory = tempfile::tempdir().unwrap();
    legacy_profile(directory.path(), Some("legacy-secret"));

    let accounts = account::list(directory.path()).unwrap();
    assert_eq!(accounts.accounts.len(), 1);
    let migrated = &accounts.accounts[0];
    assert_eq!(accounts.selected.as_deref(), Some(migrated.id.as_str()));
    assert_eq!(migrated.profile.server, "pbx.example.test:5080");
    assert_eq!(migrated.profile.display_name, "Lab desk");
    assert_eq!(migrated.profile.auth_username, "auth-1200");
    assert_eq!(migrated.profile.outbound_proxy, "sip:proxy.example.test");
    assert_eq!(migrated.profile.transport, "tcp");
    assert_eq!(migrated.profile.headers[0].value, "one");
    assert_eq!(migrated.profile.name, "1200@pbx.example.test:5080");
    assert!(migrated.profile.register_account);
    assert_eq!(migrated.profile.registration_expiry_seconds, 300);
    assert!(migrated.profile.has_password);
    assert!(!directory.path().join("account-profile.json").exists());
    assert!(
        !std::fs::read_to_string(directory.path().join("accounts.json"))
            .unwrap()
            .contains("legacy-secret")
    );

    // A second read (the next launch) neither re-migrates nor changes the ID.
    let again = account::list(directory.path()).unwrap();
    assert_eq!(again.accounts.len(), 1);
    assert_eq!(again.accounts[0].id, migrated.id);
    assert_eq!(
        account::load(directory.path()).server,
        "pbx.example.test:5080"
    );
    assert!(account::load(directory.path()).domain.is_empty());
}

#[cfg(feature = "test-fixture")]
#[test]
fn a_version_1_collection_keeps_its_registrar_as_the_server_and_identity() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("accounts.json"),
        json!({"version":1,"active":"lab","accounts":[{"id":"lab","name":"Lab","registrar":"pbx.example.test:5080","username":"1200","transport":"tcp"}]}).to_string(),
    )
    .unwrap();
    account::testing::seed_password(directory.path(), "lab", "lab-secret");

    let profile = account::load(directory.path());
    assert_eq!(profile.server, "pbx.example.test:5080");
    assert!(profile.domain.is_empty());
    assert_eq!(account::address(&profile), "sip:1200@pbx.example.test:5080");
    // Reading alone leaves the file for an older ZagSIP until the next save.
    let disk = std::fs::read_to_string(directory.path().join("accounts.json")).unwrap();
    assert!(disk.contains("\"version\":1"));

    account::select(directory.path(), "lab").unwrap();
    let disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.path().join("accounts.json")).unwrap())
            .unwrap();
    assert_eq!(disk["version"], 2);
    assert_eq!(disk["accounts"][0]["server"], "pbx.example.test:5080");
    assert!(disk["accounts"][0].get("registrar").is_none());
}

#[test]
fn a_collection_from_a_newer_zagsip_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("accounts.json"),
        json!({"version":3,"active":null,"accounts":[]}).to_string(),
    )
    .unwrap();
    assert!(account::list(directory.path()).is_err());
}

#[cfg(feature = "test-fixture")]
#[test]
fn a_failed_migration_keeps_the_legacy_profile_and_password_for_the_next_attempt() {
    let directory = tempfile::tempdir().unwrap();
    legacy_profile(directory.path(), Some("legacy-secret"));

    account::testing::fail_credential_writes(directory.path(), true);
    assert!(account::list(directory.path()).is_err());
    account::testing::fail_credential_writes(directory.path(), false);
    assert!(directory.path().join("account-profile.json").exists());

    // The collection cannot be written while a directory blocks its temporary file.
    let blocker = directory.path().join("accounts.json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    assert!(account::list(directory.path()).is_err());
    assert!(account::saved(directory.path()).is_err());
    assert!(directory.path().join("account-profile.json").exists());
    std::fs::remove_dir(&blocker).unwrap();

    let accounts = account::list(directory.path()).unwrap();
    assert_eq!(accounts.accounts.len(), 1);
    assert!(accounts.accounts[0].profile.has_password);
    assert!(!directory.path().join("account-profile.json").exists());
}

#[cfg(feature = "test-fixture")]
fn input(value: serde_json::Value) -> account::AccountInput {
    serde_json::from_value(value).unwrap()
}

#[cfg(feature = "test-fixture")]
fn password(directory: &std::path::Path, id: &str) -> String {
    let accounts = account::list(directory).unwrap();
    let account = accounts.accounts.iter().find(|a| a.id == id).unwrap();
    account::testing::password(directory, account).unwrap()
}

#[cfg(feature = "test-fixture")]
#[test]
fn two_accounts_keep_independent_passwords_through_rename_and_restart() {
    let directory = tempfile::tempdir().unwrap();
    let lab = account::save_account(directory.path(), input(json!({"name":"Lab","server":"lab.example.test","username":"100","password":"lab-secret"}))).unwrap();
    let customer = account::create(directory.path(), input(json!({"name":"Customer","server":"pbx.example.test","username":"200","password":"customer-secret"}))).unwrap();
    assert_ne!(lab, customer);

    // Creating a second account leaves the first one active.
    let accounts = account::list(directory.path()).unwrap();
    assert_eq!(accounts.selected.as_deref(), Some(lab.as_str()));
    assert_eq!(accounts.accounts.len(), 2);

    // Renaming with a blank password keeps only this account's secret.
    account::save_account(directory.path(), input(json!({"id":customer,"name":"Customer B","server":"pbx.example.test","username":"200","password":""}))).unwrap();
    account::save_account(directory.path(), input(json!({"id":lab,"name":"Lab","server":"lab.example.test","username":"100","password":"lab-rotated"}))).unwrap();
    assert_eq!(password(directory.path(), &lab), "lab-rotated");
    assert_eq!(password(directory.path(), &customer), "customer-secret");

    // Labels are unique regardless of case and surrounding spaces.
    let clash = account::save_account(
        directory.path(),
        input(json!({"id":customer,"name":" lab ","server":"pbx.example.test","username":"200"})),
    );
    assert!(clash.unwrap_err().contains("already exists"));
    assert!(account::create(
        directory.path(),
        input(json!({"name":"CUSTOMER B","server":"x.test","username":"1","password":"p"}))
    )
    .is_err());

    // IDs and names survive a restart; nothing secret reaches the collection file.
    let restarted = account::list(directory.path()).unwrap();
    let names: Vec<(&str, &str)> = restarted
        .accounts
        .iter()
        .map(|a| (a.id.as_str(), a.profile.name.as_str()))
        .collect();
    assert_eq!(
        names,
        [(lab.as_str(), "Lab"), (customer.as_str(), "Customer B")]
    );
    let disk = std::fs::read_to_string(directory.path().join("accounts.json")).unwrap();
    for secret in ["lab-secret", "lab-rotated", "customer-secret"] {
        assert!(!disk.contains(secret));
    }
}

#[cfg(feature = "test-fixture")]
#[test]
fn an_account_without_a_password_reports_its_own_name() {
    let directory = tempfile::tempdir().unwrap();
    let lab = account::save_account(directory.path(), input(json!({"name":"Lab","server":"lab.example.test","username":"100","password":"lab-secret"}))).unwrap();
    account::testing::forget(directory.path(), &lab);
    let error = account::save_account(
        directory.path(),
        input(json!({"id":lab,"server":"lab.example.test","username":"100"})),
    )
    .unwrap_err();
    assert!(error.contains("\u{201c}Lab\u{201d}"), "{error}");
    assert!(
        !account::list(directory.path()).unwrap().accounts[0]
            .profile
            .has_password
    );
}

#[cfg(feature = "test-fixture")]
#[test]
fn duplicating_copies_settings_and_copies_the_password_only_when_asked() {
    let directory = tempfile::tempdir().unwrap();
    let lab = account::save_account(directory.path(), input(json!({"name":"Lab","displayName":"Desk","server":"lab.example.test","username":"100","transport":"tls","headers":[{"name":"X-Lab","value":"1"}],"password":"lab-secret"}))).unwrap();

    let with = account::duplicate(directory.path(), &lab, true).unwrap();
    let without = account::duplicate(directory.path(), &lab, false).unwrap();
    let accounts = account::list(directory.path()).unwrap();
    assert_eq!(accounts.selected.as_deref(), Some(lab.as_str()));
    let find = |id: &str| accounts.accounts.iter().find(|a| a.id == id).unwrap();
    assert_eq!(find(&with).profile.name, "Lab copy");
    assert_eq!(find(&without).profile.name, "Lab copy 2");
    for id in [&with, &without] {
        let copy = &find(id).profile;
        assert_eq!(
            (
                copy.display_name.as_str(),
                copy.server.as_str(),
                copy.transport.as_str()
            ),
            ("Desk", "lab.example.test", "tls")
        );
        assert_eq!(copy.headers[0].name, "X-Lab");
    }
    assert_eq!(password(directory.path(), &with), "lab-secret");
    assert!(!find(&without).profile.has_password);

    // A password cannot be copied from an account that has none.
    assert!(account::duplicate(directory.path(), &without, true)
        .unwrap_err()
        .contains("\u{201c}Lab copy 2\u{201d}"));
    assert_eq!(account::list(directory.path()).unwrap().accounts.len(), 3);
}

#[cfg(feature = "test-fixture")]
#[test]
fn deleting_removes_the_account_and_its_password_without_activating_another() {
    let directory = tempfile::tempdir().unwrap();
    let lab = account::save_account(directory.path(), input(json!({"name":"Lab","server":"lab.example.test","username":"100","password":"lab-secret"}))).unwrap();
    let customer = account::create(directory.path(), input(json!({"name":"Customer","server":"pbx.example.test","username":"200","password":"customer-secret"}))).unwrap();

    // A credential store failure keeps the account and says what to do.
    account::testing::fail_credential_writes(directory.path(), true);
    let error = account::delete(directory.path(), &lab).unwrap_err();
    account::testing::fail_credential_writes(directory.path(), false);
    assert!(
        error.contains("\u{201c}Lab\u{201d}") && error.contains("try again"),
        "{error}"
    );
    assert_eq!(account::list(directory.path()).unwrap().accounts.len(), 2);

    account::delete(directory.path(), &lab).unwrap();
    let accounts = account::list(directory.path()).unwrap();
    assert_eq!(accounts.selected, None);
    assert_eq!(accounts.accounts.len(), 1);
    assert_eq!(accounts.accounts[0].id, customer);
    assert_eq!(password(directory.path(), &customer), "customer-secret");
    assert!(account::saved(directory.path()).unwrap().is_none());
    assert!(account::delete(directory.path(), &lab).is_err());

    // A new account with the deleted ID's name does not inherit its password.
    let again = account::create(
        directory.path(),
        input(
            json!({"name":"Lab","server":"lab.example.test","username":"100","password":"fresh"}),
        ),
    )
    .unwrap();
    assert_ne!(again, lab);
    assert_eq!(password(directory.path(), &again), "fresh");
}

#[cfg(feature = "test-fixture")]
#[test]
fn a_failed_save_restores_the_previous_password_and_creates_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let lab = account::save_account(directory.path(), input(json!({"name":"Lab","server":"lab.example.test","username":"100","password":"lab-secret"}))).unwrap();
    let blocker = directory.path().join("accounts.json.tmp");
    std::fs::create_dir(&blocker).unwrap();

    assert!(account::save_account(directory.path(), input(json!({"id":lab,"name":"Renamed","server":"other.example.test","username":"100","password":"rotated"}))).is_err());
    assert!(account::create(directory.path(), input(json!({"name":"New","server":"new.example.test","username":"300","password":"new-secret"}))).is_err());
    assert!(account::duplicate(directory.path(), &lab, true).is_err());
    std::fs::remove_dir(&blocker).unwrap();

    let accounts = account::list(directory.path()).unwrap();
    assert_eq!(accounts.accounts.len(), 1);
    assert_eq!(accounts.accounts[0].profile.name, "Lab");
    assert_eq!(accounts.accounts[0].profile.server, "lab.example.test");
    assert_eq!(password(directory.path(), &lab), "lab-secret");
}

#[cfg(feature = "test-fixture")]
#[test]
fn an_unreadable_password_is_reported_per_account_and_replaced_by_a_new_one() {
    let directory = tempfile::tempdir().unwrap();
    let lab = account::save_account(directory.path(), input(json!({"name":"Lab","server":"lab.example.test","username":"100","password":"lab-secret"}))).unwrap();
    account::testing::fail_credential_reads(directory.path(), true);
    let listed = account::list(directory.path()).unwrap();
    assert!(listed.accounts[0]
        .credential_error
        .as_deref()
        .unwrap()
        .contains("\u{201c}Lab\u{201d}"));
    assert!(account::saved(directory.path()).is_err());
    let blank = account::save_account(
        directory.path(),
        input(json!({"id":lab,"server":"lab.example.test","username":"100"})),
    );
    assert!(blank.unwrap_err().contains("\u{201c}Lab\u{201d}"));
    account::save_account(
        directory.path(),
        input(
            json!({"id":lab,"server":"lab.example.test","username":"100","password":"re-entered"}),
        ),
    )
    .unwrap();
    account::testing::fail_credential_reads(directory.path(), false);
    assert_eq!(password(directory.path(), &lab), "re-entered");
}

#[cfg(feature = "test-fixture")]
#[test]
fn selecting_an_account_persists_across_restart_and_rejects_unknown_ids() {
    let directory = tempfile::tempdir().unwrap();
    let lab = account::save_account(directory.path(), input(json!({"name":"Lab","server":"lab.example.test","username":"100","password":"lab-secret"}))).unwrap();
    let customer = account::create(directory.path(), input(json!({"name":"Customer","server":"pbx.example.test","username":"200","password":"customer-secret"}))).unwrap();
    account::select(directory.path(), &customer).unwrap();
    assert_eq!(
        account::selected_id(directory.path()).unwrap().as_deref(),
        Some(customer.as_str())
    );
    assert_eq!(account::load(directory.path()).username, "200");
    // Collections written by earlier versions keep the selection under "active".
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.path().join("accounts.json")).unwrap())
            .unwrap();
    assert_eq!(raw["active"], customer.as_str());
    assert!(account::select(directory.path(), "missing").is_err());
    assert_eq!(
        account::selected_id(directory.path()).unwrap().as_deref(),
        Some(customer.as_str())
    );
    assert_eq!(password(directory.path(), &lab), "lab-secret");
}

#[test]
fn registration_expiry_validates_and_persists_per_account() {
    let dir = tempfile::tempdir().unwrap();
    for expiry in [0, 86401] {
        assert!(save_with(dir.path(), json!({"registrationExpirySeconds":expiry})).is_err());
    }
    for expiry in [1, 86400] {
        save_with(
            dir.path(),
            json!({"registrationExpirySeconds":expiry,"registerAccount":false}),
        )
        .unwrap();
        let profile = account::load(dir.path());
        assert_eq!(profile.registration_expiry_seconds, expiry);
        assert!(!profile.register_account);
    }
}

#[test]
fn sip_outbound_is_off_for_existing_profiles_and_persists_per_account() {
    let old = profile(json!({"server":"example.test","username":"1200"}));
    assert!(!old.sip_outbound);
    assert_eq!(account::addressing(&old).route, "");

    let dir = tempfile::tempdir().unwrap();
    save_with(dir.path(), json!({"sipOutbound":true})).unwrap();
    assert!(account::load(dir.path()).sip_outbound);
    // A second account keeps its own setting.
    let other = serde_json::from_value(
        json!({"server":"other.test","username":"1300","password":"secret"}),
    )
    .unwrap();
    let id = account::create(dir.path(), other).unwrap();
    let accounts = account::list(dir.path()).unwrap();
    let saved = |id: &str| {
        accounts
            .accounts
            .iter()
            .find(|a| a.id == id)
            .unwrap()
            .profile
            .sip_outbound
    };
    assert!(!saved(&id));
    assert!(saved(accounts.selected.as_deref().unwrap()));
}

#[test]
fn sip_outbound_requires_registration_because_the_flow_is_the_registration() {
    let dir = tempfile::tempdir().unwrap();
    let error = save_with(
        dir.path(),
        json!({"sipOutbound":true,"registerAccount":false}),
    )
    .unwrap_err();
    assert!(error.contains("SIP outbound needs registration"), "{error}");
    save_with(dir.path(), json!({"sipOutbound":false,"registerAccount":false})).unwrap();
}

#[test]
fn sip_outbound_routes_through_the_proxy_or_else_the_server() {
    let direct = account::addressing(&profile(
        json!({"server":"pbx.example.test:5080","username":"1200","transport":"tcp","sipOutbound":true}),
    ));
    assert_eq!(direct.aor, "sip:1200@pbx.example.test:5080;transport=tcp");
    assert_eq!(direct.route, "sip:pbx.example.test:5080;transport=tcp");
    let proxied = account::addressing(&profile(
        json!({"server":"example.test","username":"1200","sipOutbound":true,"outboundProxy":"sip:edge.example.test;transport=tls"}),
    ));
    assert_eq!(proxied.route, "sip:edge.example.test;transport=tls");
}

/// The instance as baresip writes it in `<urn:uuid:...>`: a hyphenated lowercase UUID.
#[cfg(feature = "test-fixture")]
fn assert_uuid(instance: &str) {
    assert_eq!(instance.len(), 36, "{instance}");
    assert!(instance
        .chars()
        .all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c)));
    assert_eq!(instance.matches('-').count(), 4, "{instance}");
}

#[cfg(feature = "test-fixture")]
#[test]
fn each_account_saves_its_own_random_sip_instance() {
    let directory = tempfile::tempdir().unwrap();
    let create = |user: &str| {
        account::create(
            directory.path(),
            input(json!({"server":"example.test","username":user,"password":"secret"})),
        )
        .unwrap()
    };
    let one = create("1200");
    let two = create("1300");
    let copy = account::duplicate(directory.path(), &one, false).unwrap();
    let instances = |dir: &std::path::Path| -> Vec<(String, String)> {
        account::list(dir)
            .unwrap()
            .accounts
            .into_iter()
            .map(|a| (a.id, a.sip_instance))
            .collect()
    };
    let saved = instances(directory.path());
    assert_eq!(saved.len(), 3);
    for (id, instance) in &saved {
        assert_uuid(instance);
        assert_eq!(&account::sip_instance(directory.path(), id).unwrap(), instance);
    }
    // Distinct per account, also for a copy, and kept by an edit (and a restart: each read
    // is one).
    let unique: std::collections::HashSet<_> = saved.iter().map(|(_, i)| i).collect();
    assert_eq!(unique.len(), 3);
    account::save_account(
        directory.path(),
        input(json!({"id":two,"name":"Renamed","server":"other.test","username":"1300","sipOutbound":true})),
    )
    .unwrap();
    assert_eq!(instances(directory.path()), saved);
    assert!(saved.iter().any(|(id, _)| id == &copy));
}

#[cfg(feature = "test-fixture")]
#[test]
fn migrated_installs_share_the_account_id_but_never_the_sip_instance() {
    let installs: Vec<_> = (0..2)
        .map(|_| {
            let directory = tempfile::tempdir().unwrap();
            legacy_profile(directory.path(), Some("legacy-secret"));
            let accounts = account::list(directory.path()).unwrap();
            let migrated = accounts.accounts[0].clone();
            assert_uuid(&migrated.sip_instance);
            // Stable on the next launch, and the credential stays under the same key.
            let again = account::list(directory.path()).unwrap();
            assert_eq!(again.accounts[0].sip_instance, migrated.sip_instance);
            assert_eq!(password(directory.path(), &migrated.id), "legacy-secret");
            (directory, migrated)
        })
        .collect();
    assert_eq!(installs[0].1.id, installs[1].1.id);
    assert_ne!(installs[0].1.sip_instance, installs[1].1.sip_instance);
}

#[cfg(feature = "test-fixture")]
#[test]
fn an_account_saved_before_sip_outbound_gets_an_instance_once() {
    let installs: Vec<String> = (0..2)
        .map(|_| {
            let directory = tempfile::tempdir().unwrap();
            // An install that migrated before instance IDs existed.
            std::fs::write(
                directory.path().join("accounts.json"),
                json!({"version":2,"active":"legacy","accounts":[{"id":"legacy","name":"Lab","server":"pbx.example.test","username":"1200","sipOutbound":true}]}).to_string(),
            )
            .unwrap();
            account::testing::seed_password(directory.path(), "legacy", "lab-secret");
            // Reading alone leaves the file as it is.
            assert_eq!(account::list(directory.path()).unwrap().accounts[0].sip_instance, "");
            let instance = account::sip_instance(directory.path(), "legacy").unwrap();
            assert_uuid(&instance);
            assert_eq!(account::sip_instance(directory.path(), "legacy").unwrap(), instance);
            assert_eq!(account::list(directory.path()).unwrap().accounts[0].sip_instance, instance);
            assert_eq!(password(directory.path(), "legacy"), "lab-secret");
            instance
        })
        .collect();
    assert_ne!(installs[0], installs[1]);
}

#[test]
fn existing_profiles_keep_media_traversal_off() {
    let old = profile(json!({"server":"example.test","username":"1200"}));
    assert_eq!(old.media_traversal, "off");
    assert_eq!(account::media_nat(&old), account::MediaNat::default());
    assert!(!account::uses_traversal_credentials(&old));
}

#[test]
fn media_encryption_defaults_to_off_and_keeps_a_valid_choice() {
    assert_eq!(
        profile(json!({"server":"example.test","username":"1200"})).media_encryption,
        "off"
    );
    let dir = tempfile::tempdir().unwrap();
    for policy in ["", "srtp", "Required", "dtls"] {
        let error = save_with(dir.path(), json!({"mediaEncryption":policy})).unwrap_err();
        assert!(error.contains("Off, Optional, or Required"), "{error}");
    }
    for policy in ["optional", "required", "off"] {
        save_with(dir.path(), json!({"mediaEncryption":policy})).unwrap();
        assert_eq!(account::load(dir.path()).media_encryption, policy);
    }
}

#[test]
fn media_traversal_modes_validate_their_required_fields() {
    let dir = tempfile::tempdir().unwrap();
    let turn = json!({"mediaTraversal":"turn","traversalServer":"turn.example.test:3478",
        "traversalUsername":"relay","traversalPassword":"relay-pass"});
    for (invalid, message) in [
        (json!({"mediaTraversal":"upnp"}), "Off, STUN, TURN, or ICE"),
        (json!({"mediaTraversal":"stun"}), "STUN server"),
        (json!({"mediaTraversal":"turn"}), "TURN server"),
        (
            json!({"mediaTraversal":"stun","traversalServer":"stun:stun.example.test"}),
            "host[:port]",
        ),
        (
            json!({"mediaTraversal":"stun","traversalServer":"stun.example.test?transport=tcp"}),
            "host[:port]",
        ),
        (
            json!({"mediaTraversal":"turn","traversalServer":"turn.example.test",
                "traversalPassword":"relay-pass"}),
            "TURN username",
        ),
        (
            json!({"mediaTraversal":"turn","traversalServer":"turn.example.test",
                "traversalUsername":"relay"}),
            "TURN password",
        ),
        (
            json!({"mediaTraversal":"turn","traversalServer":"turn.example.test",
                "traversalUsername":"relay","traversalPassword":"line\nbreak"}),
            "TURN password",
        ),
        (
            json!({"mediaTraversal":"turn","traversalServer":"turn.example.test",
                "traversalUsername":"relay user","traversalPassword":"x"}),
            "TURN username",
        ),
        (
            json!({"mediaTraversal":"turn","traversalServer":"turn.example.test",
                "traversalTransport":"tls","traversalUsername":"relay","traversalPassword":"x"}),
            "UDP or TCP",
        ),
        (
            json!({"mediaTraversal":"ice","iceServerKind":"turn"}),
            "TURN server for ICE",
        ),
        (
            json!({"mediaTraversal":"ice","iceServerKind":"turn","traversalServer":"turn.example.test",
                "traversalPassword":"x"}),
            "TURN username",
        ),
        (
            json!({"mediaTraversal":"ice","iceServerKind":"upnp"}),
            "STUN or TURN",
        ),
    ] {
        let error = save_with(dir.path(), invalid.clone()).unwrap_err();
        assert!(error.contains(message), "{invalid}: {error}");
    }
    for valid in [
        json!({"mediaTraversal":"off","traversalServer":""}),
        json!({"mediaTraversal":"stun","traversalServer":"stun.example.test"}),
        json!({"mediaTraversal":"stun","traversalServer":"[2001:db8::1]:3478"}),
        json!({"mediaTraversal":"ice"}),
        json!({"mediaTraversal":"ice","traversalServer":"192.0.2.1:3478"}),
        turn.clone(),
    ] {
        save_with(dir.path(), valid.clone()).unwrap_or_else(|e| panic!("{valid}: {e}"));
    }
}

#[test]
fn media_traversal_maps_to_the_engine_uris_without_credentials() {
    let base = json!({"server":"example.test","username":"1200","traversalServer":"nat.example.test:3478",
        "traversalUsername":"relay"});
    let with = |fields: serde_json::Value| {
        let mut value = base.clone();
        value
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        account::media_nat(&profile(value))
    };
    let stun = with(json!({"mediaTraversal":"stun"}));
    assert_eq!(stun.module, "stun");
    assert_eq!(stun.server, "stun:nat.example.test:3478");
    // The stun module ignores credentials; none are passed.
    assert!(stun.username.is_empty() && !stun.credentials);
    let turn = with(json!({"mediaTraversal":"turn"}));
    assert_eq!(turn.module, "turn");
    assert_eq!(turn.server, "turn:nat.example.test:3478?transport=udp");
    assert_eq!(turn.username, "relay");
    assert!(turn.credentials);
    let tcp = with(json!({"mediaTraversal":"turn","traversalTransport":"tcp"}));
    assert_eq!(tcp.server, "turn:nat.example.test:3478?transport=tcp");
    let ice = with(json!({"mediaTraversal":"ice"}));
    assert_eq!(ice.module, "ice");
    assert_eq!(ice.server, "stun:nat.example.test:3478");
    assert!(ice.username.is_empty() && !ice.credentials);
    let relay = with(json!({"mediaTraversal":"ice","iceServerKind":"turn"}));
    assert_eq!(relay.server, "turn:nat.example.test:3478");
    assert!(relay.credentials);
    let host_only = with(json!({"mediaTraversal":"ice","traversalServer":""}));
    assert_eq!(host_only.module, "ice");
    assert!(host_only.server.is_empty());
    // A transport or ICE server kind left over from another mode changes nothing.
    let stale =
        with(json!({"mediaTraversal":"stun","traversalTransport":"tcp","iceServerKind":"turn"}));
    assert_eq!(stale, stun);
}

#[cfg(feature = "test-fixture")]
#[test]
fn turn_passwords_stay_in_the_credential_store_per_account() {
    let directory = tempfile::tempdir().unwrap();
    let relay = json!({"mediaTraversal":"turn","traversalServer":"turn.example.test",
        "traversalUsername":"relay"});
    let mut first = json!({"name":"Lab","server":"lab.example.test","username":"100",
        "password":"lab-secret","traversalPassword":"turn-secret-1"});
    first
        .as_object_mut()
        .unwrap()
        .extend(relay.as_object().unwrap().clone());
    let lab = account::save_account(directory.path(), input(first)).unwrap();
    let mut second = json!({"name":"Customer","server":"pbx.example.test","username":"200",
        "password":"customer-secret","traversalPassword":"turn-secret-2"});
    second
        .as_object_mut()
        .unwrap()
        .extend(relay.as_object().unwrap().clone());
    let customer = account::create(directory.path(), input(second)).unwrap();

    let disk = std::fs::read_to_string(directory.path().join("accounts.json")).unwrap();
    let listed = account::list(directory.path()).unwrap();
    let listed_text = serde_json::to_string(&listed).unwrap();
    for text in [&disk, &listed_text] {
        assert!(!text.contains("turn-secret"), "{text}");
        assert!(!text.contains("traversalPassword"), "{text}");
    }
    assert!(disk.contains("\"hasTraversalPassword\": false"));
    assert!(listed
        .accounts
        .iter()
        .all(|a| a.profile.has_traversal_password));
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab).as_deref(),
        Some("turn-secret-1")
    );
    assert_eq!(
        account::testing::traversal_password(directory.path(), &customer).as_deref(),
        Some("turn-secret-2")
    );
    // The TURN password has its own key: the SIP password is untouched.
    assert_eq!(password(directory.path(), &lab), "lab-secret");

    // A blank TURN password keeps the saved one; a new one replaces only this account's.
    let mut update = json!({"id":lab,"name":"Lab","server":"lab.example.test","username":"100"});
    update
        .as_object_mut()
        .unwrap()
        .extend(relay.as_object().unwrap().clone());
    account::save_account(directory.path(), input(update.clone())).unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab).as_deref(),
        Some("turn-secret-1")
    );
    update["traversalPassword"] = json!("turn-rotated");
    account::save_account(directory.path(), input(update)).unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab).as_deref(),
        Some("turn-rotated")
    );
    assert_eq!(
        account::testing::traversal_password(directory.path(), &customer).as_deref(),
        Some("turn-secret-2")
    );

    // Duplicating copies the TURN password only with the SIP password.
    let bare = account::duplicate(directory.path(), &lab, false).unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &bare),
        None
    );
    let copy = account::duplicate(directory.path(), &lab, true).unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &copy).as_deref(),
        Some("turn-rotated")
    );

    // Deleting an account removes its TURN password too.
    account::delete(directory.path(), &lab).unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab),
        None
    );
    assert_eq!(
        account::testing::traversal_password(directory.path(), &customer).as_deref(),
        Some("turn-secret-2")
    );
    account::forget_password(directory.path());
    assert_eq!(
        account::testing::traversal_password(directory.path(), &customer),
        None
    );
    assert_eq!(
        account::testing::traversal_password(directory.path(), &copy),
        None
    );
}

#[cfg(feature = "test-fixture")]
#[test]
fn a_turn_password_is_required_once_and_ignored_for_modes_without_a_relay() {
    let directory = tempfile::tempdir().unwrap();
    let missing = account::create(
        directory.path(),
        input(json!({"name":"Lab","server":"lab.example.test",
        "username":"100","password":"lab-secret","mediaTraversal":"turn",
        "traversalServer":"turn.example.test","traversalUsername":"relay"})),
    )
    .unwrap_err();
    assert!(
        missing.contains("TURN password for \u{201c}Lab\u{201d}"),
        "{missing}"
    );
    // A password typed for a mode that does not relay is not stored.
    let lab = account::create(
        directory.path(),
        input(json!({"name":"Lab","server":"lab.example.test",
        "username":"100","password":"lab-secret","mediaTraversal":"stun",
        "traversalServer":"stun.example.test","traversalPassword":"unused-secret"})),
    )
    .unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab),
        None
    );
    // Switching that account to TURN with a blank password names what is missing.
    let blank = account::save_account(
        directory.path(),
        input(json!({"id":lab,"name":"Lab",
        "server":"lab.example.test","username":"100","mediaTraversal":"turn",
        "traversalServer":"turn.example.test","traversalUsername":"relay"})),
    )
    .unwrap_err();
    assert!(blank.contains("no saved password is available"), "{blank}");
    assert!(blank.contains("TURN"), "{blank}");
    // A switch away from TURN keeps the saved TURN password for a later switch back.
    account::testing::seed_traversal_password(directory.path(), &lab, "kept-secret");
    account::save_account(
        directory.path(),
        input(json!({"id":lab,"name":"Lab",
        "server":"lab.example.test","username":"100","mediaTraversal":"off"})),
    )
    .unwrap();
    account::save_account(
        directory.path(),
        input(json!({"id":lab,"name":"Lab",
        "server":"lab.example.test","username":"100","mediaTraversal":"ice","iceServerKind":"turn",
        "traversalServer":"turn.example.test","traversalUsername":"relay"})),
    )
    .unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab).as_deref(),
        Some("kept-secret")
    );
}

#[cfg(feature = "test-fixture")]
#[test]
fn a_direct_account_can_duplicate_only_its_turn_password() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let source = account::create(
        path,
        input(json!({
            "server":"lab.example.test", "username":"100", "registerAccount":false,
            "mediaTraversal":"turn", "traversalServer":"turn.example.test",
            "traversalUsername":"relay", "traversalPassword":"relay-only"
        })),
    )
    .unwrap();
    let copy = account::duplicate(path, &source, true).unwrap();
    account::delete(path, &source).unwrap();
    assert_eq!(
        account::testing::traversal_password(path, &copy).as_deref(),
        Some("relay-only")
    );
    let accounts = account::list(path).unwrap();
    assert!(!accounts.accounts[0].profile.has_password);

    // A malformed account ID cannot select another account's TURN credential as SIP.
    let file = path.join("accounts.json");
    let mut stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    stored["accounts"][0]["id"] = json!(format!("{copy}|media-traversal"));
    std::fs::write(file, stored.to_string()).unwrap();
    assert!(account::list(path)
        .unwrap_err()
        .contains("Invalid account ID"));
}

#[cfg(feature = "test-fixture")]
#[test]
fn an_unreadable_unused_turn_password_does_not_block_duplicate() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let lab = account::create(
        path,
        input(json!({"name":"Lab","server":"lab.example.test","username":"100",
        "password":"lab-secret","mediaTraversal":"stun","traversalServer":"stun.example.test"})),
    )
    .unwrap();
    account::testing::seed_traversal_password(path, &lab, "kept-secret");
    account::testing::fail_traversal_credential(path, &lab, true, true);

    // STUN does not use the TURN password: the copy gets the SIP password only.
    let copy = account::duplicate(path, &lab, true).unwrap();
    assert_eq!(password(path, &copy), "lab-secret");
    assert_eq!(account::testing::traversal_password(path, &copy), None);

    // An account that relays through TURN still refuses to lose its TURN password.
    account::testing::fail_traversal_credential(path, &lab, true, false);
    account::save_account(
        path,
        input(json!({"id":lab,"name":"Lab","server":"lab.example.test","username":"100",
        "mediaTraversal":"ice","iceServerKind":"turn",
        "traversalServer":"turn.example.test","traversalUsername":"relay"})),
    )
    .unwrap();
    account::testing::fail_traversal_credential(path, &lab, true, true);
    let error = account::duplicate(path, &lab, true).unwrap_err();
    assert!(
        error.contains("TURN password for \u{201c}Lab\u{201d}"),
        "{error}"
    );
    assert!(!error.contains("kept-secret"));
    account::testing::fail_traversal_credential(path, &lab, true, false);
}

#[cfg(feature = "test-fixture")]
#[test]
fn turn_credential_store_failures_are_actionable_and_change_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let fields = json!({"name":"Lab","server":"lab.example.test","username":"100","mediaTraversal":"turn",
        "traversalServer":"turn.example.test","traversalUsername":"relay"});
    let mut first = fields.clone();
    first["password"] = json!("lab-secret");
    first["traversalPassword"] = json!("turn-secret");
    let lab = account::save_account(directory.path(), input(first)).unwrap();

    // An unreadable TURN password is reported for its account.
    account::testing::fail_traversal_credential(directory.path(), &lab, true, true);
    let listed = account::list(directory.path()).unwrap();
    let error = listed.accounts[0].credential_error.clone().unwrap();
    assert!(
        error.contains("TURN password for \u{201c}Lab\u{201d}"),
        "{error}"
    );
    assert!(!error.contains("turn-secret"));
    let mut blank = fields.clone();
    blank["id"] = json!(lab);
    let refused = account::save_account(directory.path(), input(blank)).unwrap_err();
    assert!(
        refused.contains("TURN password for \u{201c}Lab\u{201d}"),
        "{refused}"
    );
    // An account that does not relay through TURN does not depend on it.
    let mut off = fields.clone();
    off["id"] = json!(lab);
    off["mediaTraversal"] = json!("stun");
    account::save_account(directory.path(), input(off)).unwrap();
    assert!(account::list(directory.path()).unwrap().accounts[0]
        .credential_error
        .is_none());
    account::testing::fail_traversal_credential(directory.path(), &lab, true, false);

    // A failed write keeps both passwords and the saved settings.
    account::testing::fail_traversal_credential(directory.path(), &lab, false, true);
    let mut rotate = fields.clone();
    rotate["id"] = json!(lab);
    rotate["password"] = json!("rotated-sip-secret");
    rotate["traversalServer"] = json!("other.example.test");
    rotate["traversalPassword"] = json!("rotated-secret");
    let error = account::save_account(directory.path(), input(rotate)).unwrap_err();
    assert!(
        error.contains("TURN password") && error.contains("try again"),
        "{error}"
    );
    assert!(!error.contains("rotated-secret"));
    let error = account::delete(directory.path(), &lab).unwrap_err();
    assert!(error.contains("The account was kept"), "{error}");
    account::testing::fail_traversal_credential(directory.path(), &lab, false, false);
    let profile = account::load(directory.path());
    assert_eq!(profile.media_traversal, "stun");
    assert_eq!(profile.traversal_server, "turn.example.test");
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab).as_deref(),
        Some("turn-secret")
    );
    assert_eq!(password(directory.path(), &lab), "lab-secret");

    // A failed collection write restores the previous TURN password.
    let blocker = directory.path().join("accounts.json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let mut rotate = fields.clone();
    rotate["id"] = json!(lab);
    rotate["traversalPassword"] = json!("rotated-secret");
    assert!(account::save_account(directory.path(), input(rotate)).is_err());
    std::fs::remove_dir(&blocker).unwrap();
    assert_eq!(
        account::testing::traversal_password(directory.path(), &lab).as_deref(),
        Some("turn-secret")
    );

    // Replacing an unreadable password is allowed, but a failed profile write
    // must tell the user that recovery could not restore the old credential.
    account::testing::fail_traversal_credential(directory.path(), &lab, true, true);
    std::fs::create_dir(&blocker).unwrap();
    let mut replace = fields;
    replace["id"] = json!(lab);
    replace["traversalPassword"] = json!("replacement-secret");
    let error = account::save_account(directory.path(), input(replace)).unwrap_err();
    assert!(error.contains("restore the previous TURN password"));
    assert!(!error.contains("replacement-secret"));
    account::testing::fail_traversal_credential(directory.path(), &lab, true, false);
}
