//! Each request uses a new process, as it does over SSH.

mod common;

use std::{io::Cursor, process::Stdio};

use base64::{Engine, engine::general_purpose::STANDARD};
use common::TestApp;
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, process::Command};
use turmite::{crypto::HotIdentity, db::Page};
use uuid::Uuid;

async fn send(t: &TestApp, input: &[u8], secret: &[u8], expected: u16) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_turmite"))
        .arg("admin")
        .env_clear()
        .env("TURMITE_DATABASE_URL", &t.db_url)
        .env("TURMITE_SECRET", hex::encode(secret))
        .env("TOKIO_WORKER_THREADS", "2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).await.unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert!(output.stderr.is_empty());
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.success(), expected == 200);
    assert_eq!(reply["statusCode"].as_u64().unwrap_or(200), u64::from(expected));
    reply
}

async fn call(t: &TestApp, request: &Value, expected: u16) -> Value {
    send(t, &serde_json::to_vec(request).unwrap(), &t.app.config.secret, expected).await
}

#[tokio::test]
async fn concurrent_requests_copy_the_wallets_and_deliver_one_key() {
    let t = common::start(Default::default()).await;
    let (source, source_key) = t.project().await;
    let store = &t.app.store;
    let secret = turmite::hot::generate_secret("evm").unwrap();
    let address = turmite::hot::derive_address("evm", &secret, true).unwrap();
    let hot = turmite::hot::store(&t.app, "evm", "fees", &address, &secret, None).await.unwrap();
    turmite::hot::assign(&t.app, source, "evm", hot).await.unwrap();

    let mut create = json!({"op":"project.create", "name":"Shop", "wallets_from":source, "request_id":Uuid::new_v4()});
    let (first, other) = tokio::join!(call(&t, &create, 200), call(&t, &create, 200));
    assert_ne!(first["replayed"], other["replayed"]);
    assert_eq!(first["project_id"], other["project_id"]);
    let id = first["project_id"].as_i64().unwrap();
    assert_ne!(id, source);
    assert_eq!(store.enabled_asset_network_ids(id).await.unwrap(), store.enabled_asset_network_ids(source).await.unwrap());
    assert_eq!(turmite::hot::address_for_project(&t.app, id, "evm").await.unwrap(), Some((hot, address)));
    let ipn = store.project(id).await.unwrap().ipn_secret;
    assert!(*t.app.sealer.open_str("ipn_secret", &ipn).unwrap() != "test-ipn-secret");
    assert!(store.list_api_keys(id).await.unwrap().is_empty());
    create["name"] = json!("Other");
    call(&t, &create, 409).await;
    let list = call(&t, &json!({"op":"project.list"}), 200).await;
    assert_eq!(list["projects"].as_array().unwrap().len(), 2);
    assert_eq!(list["projects"][1]["name"], "Shop");
    assert!(!list.to_string().contains(&source_key));
    assert!(list["projects"][1].get("ipn_secret").is_none());
    let audit = store.list_audit(None, Page::new(1, 0)).await.unwrap();
    assert_eq!(audit[0].action, "project.list");
    assert_eq!(audit[0].data, json!({"via":"admin"}));

    let identity = HotIdentity::generate();
    let mut key = json!({"op":"api_key.create", "request_id":Uuid::new_v4(), "project_id":id, "recipient":identity.recipient()});
    let (a, b) = tokio::join!(call(&t, &key, 200), call(&t, &key, 200));
    let (issued, replay) = if a["replayed"] == false { (a, b) } else { (b, a) };
    let key_id = issued["api_key_id"].as_i64().unwrap();
    assert_eq!(issued["replayed"], false);
    assert!(replay == json!({"project_id":id, "api_key_id":key_id, "replayed":true}));
    let encoded = issued["api_key_age_base64"].as_str().unwrap();
    let ciphertext = STANDARD.decode(encoded).unwrap();
    assert!(HotIdentity::generate().decrypt(&ciphertext).is_err());
    let bytes = identity.decrypt(&ciphertext).unwrap();
    let token = std::str::from_utf8(&bytes).unwrap();
    assert!(!issued.to_string().contains(token));
    assert_eq!(store.verify_api_key(token).await.unwrap(), (id, key_id));
    key["recipient"] = json!(HotIdentity::generate().recipient());
    call(&t, &key, 409).await;
    assert_eq!(store.list_api_keys(id).await.unwrap().len(), 1);
    let log = store.list_audit(Some(id), Page::new(20, 0)).await.unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].action, "api_key.create");
    assert_eq!(log[1].data["wallets_from"], source);
    for row in log {
        let data = row.data.to_string();
        assert!(!data.contains(token) && !data.contains(encoded) && !data.contains(&identity.recipient()));
    }
}

#[tokio::test]
async fn an_ipn_read_delivers_only_the_requested_secret_once_and_records_the_read() {
    let t = common::start(Default::default()).await;
    let (other, _) = t.project().await;
    let store = &t.app.store;
    let identity = HotIdentity::generate();
    let secret = turmite::crypto::random_hex(24);
    let sealed = t.app.sealer.seal_str("ipn_secret", &secret);
    let id = store.create_project("Second", &sealed).await.unwrap();
    let mut request = json!({"op":"project.ipn_secret", "request_id":Uuid::new_v4(), "project_id":id, "recipient":"invalid"});
    call(&t, &request, 400).await;
    request["recipient"] = json!(identity.recipient());
    let (a, b) = tokio::join!(call(&t, &request, 200), call(&t, &request, 200));
    let (first, replay) = if a["replayed"] == false { (a, b) } else { (b, a) };
    assert!(replay == json!({"project_id":id,"replayed":true}));
    assert_eq!(first["project_id"], id);
    assert!(!first.to_string().contains(&secret));
    assert!(first.get("api_key_age_base64").is_none());
    let encoded = first["ipn_secret_age_base64"].as_str().unwrap();
    let ciphertext = STANDARD.decode(encoded).unwrap();
    assert!(HotIdentity::generate().decrypt(&ciphertext).is_err());
    assert!(identity.decrypt(&ciphertext).unwrap().as_slice() == secret.as_bytes());
    assert!(store.project(id).await.unwrap().ipn_secret == sealed);
    assert!(store.list_api_keys(id).await.unwrap().is_empty());
    request["project_id"] = json!(other);
    call(&t, &request, 409).await;
    let log = store.list_audit(Some(id), Page::new(20, 0)).await.unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].action, "project.ipn_secret_view");
    let data = log[0].data.to_string();
    assert!(!data.contains(&secret) && !data.contains(encoded) && !data.contains(&identity.recipient()));
}

#[tokio::test]
async fn checkout_changes_preserve_other_fields_and_check_return_hosts() {
    let t = common::start(Default::default()).await;
    let (id, _) = t.project().await;
    let store = &t.app.store;
    store
        .save_branding(
            id,
            &turmite::db::BrandingUpdate { message: Some("Order".into()), return_hosts: vec!["shop.example".into()], ..Default::default() },
        )
        .await
        .unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(32, 32).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let set = json!({"op":"project.set", "project_id":id, "request_id":Uuid::new_v4(),
        "support_email":"support@shop.example", "return_url":"https://shop.example/thanks",
        "logo_base64": STANDARD.encode(png.into_inner()), "theme":{"radius":9}});
    for (field, value) in [
        ("support_email", json!("invalid")),
        ("return_url", json!("https://other.example/")),
        ("logo_base64", json!(STANDARD.encode(b"<svg/>"))),
        ("theme", json!({"radius":99})),
    ] {
        let mut invalid = set.clone();
        invalid[field] = value;
        call(&t, &invalid, 400).await;
    }
    assert!(store.branding(id).await.unwrap().logo_hash.is_none());
    assert!(store.list_audit(Some(id), Page::new(20, 0)).await.unwrap().is_empty());
    call(&t, &set, 200).await;
    let b = store.branding(id).await.unwrap();
    assert_eq!(b.support_email.as_deref(), Some("support@shop.example"));
    assert_eq!(b.return_url.as_deref(), Some("https://shop.example/thanks"));
    assert_eq!(b.theme.radius, 9);
    assert!(b.logo_hash.is_some());
    call(&t, &json!({"op":"project.set","project_id":id,"request_id":Uuid::new_v4(),"theme":{"radius":3}}), 200).await;
    assert_eq!(call(&t, &set, 200).await["replayed"], true);
    let after = store.branding(id).await.unwrap();
    assert_eq!(after.theme.radius, 3);
    assert_eq!(after.message.as_deref(), Some("Order"));
    assert_eq!((after.support_email, after.return_url, after.logo_hash), (b.support_email, b.return_url, b.logo_hash));
    let log = store.list_audit(Some(id), Page::new(20, 0)).await.unwrap();
    assert_eq!(log.len(), 2);
    assert!(!log[1].data.to_string().contains("shop.example"));
    assert_eq!(log[1].data["fields"]["logo"], true);
}

#[tokio::test]
async fn bad_input_and_a_failed_audit_leave_no_key_or_project() {
    let t = common::start(Default::default()).await;
    let (id, _) = t.project().await;
    let store = &t.app.store;
    let create = json!({"op":"project.create","name":"Shop","wallets_from":id,"request_id":Uuid::new_v4()});
    send(&t, &serde_json::to_vec(&create).unwrap(), &[99; 32], 403).await;
    let invalid = call(&t, &json!({"op":"project.list","unexpected":"private input"}), 400).await;
    assert!(!invalid.to_string().contains("private input"));
    send(&t, &vec![b' '; 3 * 1024 * 1024 + 1], &t.app.config.secret, 400).await;
    call(&t, &json!({"op":"project.create","name":"Shop","wallets_from":id}), 400).await;
    call(&t, &json!({"op":"project.create","name":"Shop","wallets_from":999,"request_id":Uuid::new_v4()}), 404).await;
    let mut key = json!({"op":"api_key.create","project_id":id,"recipient":"invalid","request_id":Uuid::new_v4()});
    call(&t, &key, 400).await;
    key["recipient"] = json!(HotIdentity::generate().recipient());
    key["project_id"] = json!(999);
    call(&t, &key, 404).await;
    key["project_id"] = json!(id);
    sqlx::query("ALTER TABLE audit_log ADD CONSTRAINT reject_admin CHECK (data->>'via' IS DISTINCT FROM 'admin')")
        .execute(&store.pool)
        .await
        .unwrap();
    call(&t, &create, 500).await;
    let error = call(&t, &key, 500).await;
    assert!(error.get("api_key_age_base64").is_none());
    assert!(!error.to_string().contains("reject_admin"));
    key["op"] = json!("project.ipn_secret");
    let error = call(&t, &key, 500).await;
    assert!(error.get("ipn_secret_age_base64").is_none());
    assert!(!error.to_string().contains("test-ipn-secret"));
    assert_eq!(store.list_projects().await.unwrap().len(), 1);
    assert_eq!(store.list_api_keys(id).await.unwrap().len(), 1);
}
