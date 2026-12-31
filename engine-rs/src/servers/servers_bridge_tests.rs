//! The server cases of UpstreamServiceGatesTest.kt (the first is in core/network/server_configuration.rs).

use serde_json::{json, Value};

use super::*;
use crate::testing::test_app;

fn params(value: Value) -> Params {
    Params(value.as_object().unwrap().clone())
}

#[tokio::test]
async fn server_errors_do_not_return_credentials_or_provider_details() {
    let app = test_app(None);
    let request = params(json!({ "provider": "invalid-private-provider", "password": "private-password" }));

    let error = dispatch(&app, "servers.connect", &request).await.unwrap_err();

    assert_eq!(error.message, "The server operation failed. Check the server address, connection and sign-in details.");
}

#[tokio::test]
async fn plex_and_silo_never_accept_passwords_through_the_generic_connect() {
    let app = test_app(None);
    for provider in ["plex", "silo"] {
        let request = params(json!({
            "provider": provider, "address": "https://server.test", "username": "user", "password": "private-password",
        }));

        let error = dispatch(&app, "servers.connect", &request).await.unwrap_err();

        assert!(!error.message.contains("private-password"));
    }
}

#[tokio::test]
async fn guided_sign_in_requires_a_started_flow_and_exposes_no_state() {
    let app = test_app(None);

    assert!(dispatch(&app, "servers.signIn.pin", &params(json!({ "pin": "1234" }))).await.is_err());

    assert_eq!(app.servers.server_sign_in_bridge.snapshot(&app), Value::Null);
}
