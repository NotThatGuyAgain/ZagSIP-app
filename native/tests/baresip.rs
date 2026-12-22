#![cfg(feature = "test-fixture")]
use std::sync::Arc;
use zagsip_core::{
    account,
    baresip::{self, fixture::Fixture},
    model::EngineSettings,
};
#[tokio::test]
async fn account_headers_reach_the_intent_adapter_unchanged_before_registration() {
    let directory = tempfile::tempdir().unwrap();
    let input = serde_json::from_value(serde_json::json!({"server":"example.test", "username":"test", "password":"fixture-private-password", "displayName":"Test User", "headers":[{"name":"X-Test","value":"100% & é"},{"name":"X-Empty","value":""}]})).unwrap();
    account::save(directory.path(), &EngineSettings::default(), input).unwrap();
    let fixture = Arc::new(Fixture::default());
    let session = baresip::start_with(
        fixture.clone(),
        &EngineSettings::default(),
        directory.path(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    session
        .apply_account(&account::selected(directory.path()).unwrap().unwrap())
        .await
        .unwrap();
    assert!(!session.registration_info().await.unwrap().registered);
    session.register().await.unwrap();
    assert!(session.registration_info().await.unwrap().registered);
    let observations = fixture.observations();
    assert_eq!(observations[1]["intent"], "applyAccount");
    assert_eq!(
        observations[1]["profile"]["headers"][0]["value"],
        "100% & é"
    );
    assert_eq!(observations[1]["profile"]["headers"][1]["value"], "");
    assert_eq!(observations[3]["intent"], "register");
    assert!(!serde_json::to_string(&observations)
        .unwrap()
        .contains("fixture-private-password"));
    session.shutdown().await;
}
