//! Admin API over standard input and output. Only the server process has the database
//! credentials and the installation secret. No HTTP or merchant MCP route calls this API.

use std::io::Read;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{
    Config, Error, Result, branding,
    crypto::{Sealer, sha256_hex},
    db::{BrandingUpdate, PgStore},
    projects,
    theme::Theme,
};

const MAX_REQUEST: u64 = 3 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", deny_unknown_fields)]
enum Request {
    #[serde(rename = "project.list")]
    List {},
    #[serde(rename = "project.create")]
    Create { request_id: Uuid, name: String, wallets_from: i64 },
    #[serde(rename = "project.set")]
    Set {
        request_id: Uuid,
        project_id: i64,
        support_email: Option<String>,
        return_url: Option<String>,
        logo_base64: Option<String>,
        theme: Option<Theme>,
    },
    #[serde(rename = "api_key.create")]
    Key { request_id: Uuid, project_id: i64, recipient: String },
    #[serde(rename = "project.ipn_secret")]
    IpnSecret { request_id: Uuid, project_id: i64, recipient: String },
}

fn parse_recipient(value: &str) -> Result<age::x25519::Recipient> {
    value.parse().map_err(|_| Error::BadRequest("Use an age public key that starts with age1.".into()))
}

fn encrypt(recipient: &age::x25519::Recipient, secret: &[u8]) -> Result<String> {
    let ciphertext = age::encrypt(recipient, secret).map_err(|_| Error::Internal("Cannot encrypt the secret.".into()))?;
    Ok(STANDARD.encode(ciphertext))
}

fn read_request(input: impl Read) -> Result<Request> {
    let mut bytes = Vec::new();
    input
        .take(MAX_REQUEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::BadRequest("Cannot read standard input. Send one JSON request.".into()))?;
    if bytes.len() as u64 > MAX_REQUEST {
        return Err(Error::BadRequest("Use a request of 3 MB or less.".into()));
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::BadRequest("Check the JSON operation, fields and request ID.".into()))
}

pub async fn request(input: impl Read) -> Result<Value> {
    let request = read_request(input)?;
    let config = Config::from_env().map_err(|_| Error::Internal("Check the server configuration.".into()))?;
    let store = PgStore::connect(&config.database_url).await?;
    let sealer = Sealer::new(&config.secret);
    if store.setting::<String>("mode").await?.as_deref() != Some(config.mode.as_str()) {
        return Err(Error::BadRequest("Run the API on the server with the correct network mode.".into()));
    }
    // Reject an incorrect installation secret before copying wallets or issuing a key.
    if let Some(sealed) = store.first_ipn_secret().await? {
        sealer.open_str("ipn_secret", &sealed).map_err(|_| Error::Forbidden("Check the installation secret.".into()))?;
    }

    let request_id = match &request {
        Request::List {} => {
            let projects = projects::list(&store).await?;
            store.insert_audit(None, None, "system", "project.list", "project", None, &json!({"via":"admin"}), None).await?;
            return Ok(json!({"projects": projects}));
        }
        Request::Create { request_id, .. }
        | Request::Set { request_id, .. }
        | Request::Key { request_id, .. }
        | Request::IpnSecret { request_id, .. } => request_id.to_string(),
    };
    let hash = sha256_hex(&serde_json::to_vec(&request).map_err(|_| Error::Internal("Cannot encode request.".into()))?);
    let mut tx = store.pool.begin().await?;
    if let Some(mut receipt) = PgStore::admin_receipt(&mut tx, &request_id, &hash).await? {
        tx.commit().await?;
        receipt["replayed"] = json!(true);
        return Ok(receipt);
    }

    let mut audit = json!({"via": "admin", "request_id": request_id, "request_hash": hash});
    let mut encrypted = None;
    let (action, project_id, key_id) = match request {
        Request::List {} => unreachable!(),
        Request::Create { name, wallets_from, .. } => {
            let name = projects::check_name(&name)?;
            let secret = projects::new_ipn_secret(&sealer);
            let id = PgStore::insert_project_from(&mut tx, name, &secret, wallets_from).await?;
            audit["wallets_from"] = json!(wallets_from);
            ("project.create", id, None)
        }
        Request::Set { project_id, support_email, return_url, logo_base64, theme, .. } => {
            if support_email.is_none() && return_url.is_none() && logo_base64.is_none() && theme.is_none() {
                return Err(Error::BadRequest("Give at least one checkout setting.".into()));
            }
            if let Some(theme) = theme {
                theme.check()?;
            }
            let logo = logo_base64
                .map(|s| {
                    let bytes = STANDARD.decode(s).map_err(|_| Error::BadRequest("Encode the logo as Base64.".into()))?;
                    branding::process_logo(&bytes)
                })
                .transpose()?;
            audit["fields"] = json!({
                "support_email": support_email.is_some(), "return_url": return_url.is_some(),
                "logo": logo.is_some(), "theme": theme.is_some()
            });
            if return_url.as_ref().is_some_and(|url| url.trim().is_empty()) {
                return Err(Error::BadRequest("Give a return URL or omit the field.".into()));
            }
            let return_hosts = PgStore::lock_return_hosts(&mut tx, project_id).await?;
            let changes = BrandingUpdate { support_email, return_url, return_hosts, ..Default::default() };
            projects::check_checkout(config.mode, &changes)?;
            PgStore::update_checkout(&mut tx, project_id, changes, theme, logo).await?;
            ("project.settings", project_id, None)
        }
        Request::Key { project_id, recipient, .. } => {
            let recipient = parse_recipient(&recipient)?;
            let (key, key_id) = PgStore::insert_api_key(&mut tx, project_id, "Merchant API", None).await?;
            let key = Zeroizing::new(key);
            encrypted = Some(("api_key_age_base64", encrypt(&recipient, key.as_bytes())?));
            ("api_key.create", project_id, Some(key_id))
        }
        Request::IpnSecret { project_id, recipient, .. } => {
            let recipient = parse_recipient(&recipient)?;
            // A rotation must wait until the read is in the audit log.
            let sealed: Vec<u8> = sqlx::query_scalar("SELECT ipn_secret FROM projects WHERE project_id = $1 FOR SHARE")
                .bind(project_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Error::NotFound)?;
            let secret = sealer.open_str("ipn_secret", &sealed)?;
            encrypted = Some(("ipn_secret_age_base64", encrypt(&recipient, secret.as_bytes())?));
            ("project.ipn_secret_view", project_id, None)
        }
    };

    let mut result = json!({"project_id": project_id});
    if let Some(id) = key_id {
        result["api_key_id"] = json!(id);
    }
    // Only the IDs go in the receipt. Each encrypted secret leaves the process once.
    audit["result"] = result.clone();
    PgStore::audit_admin_change(&mut tx, project_id, action, key_id, &audit).await?;
    tx.commit().await?;
    result["replayed"] = json!(false);
    if let Some((field, ciphertext)) = encrypted {
        result[field] = json!(ciphertext);
    }
    Ok(result)
}
