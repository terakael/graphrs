use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::process::Command;

fn client_id() -> Result<String> {
    std::env::var("AZURE_CLIENT_ID").context(
        "no client ID available — register an Azure app (public client, device-code flow) and set AZURE_CLIENT_ID in your shell rc file",
    )
}

/// Resolve tenant ID. Priority:
/// 1. Value already stored in token cache (passed in as `cached`).
/// 2. `AZURE_TENANT_ID` environment variable.
/// 3. Error — required on a fresh install with no existing cache.
fn resolve_tenant_id(cached: Option<&str>) -> Result<String> {
    if let Some(t) = cached.filter(|s| !s.is_empty()) {
        return Ok(t.to_owned());
    }
    std::env::var("AZURE_TENANT_ID").context(
        "no tenant ID available — set AZURE_TENANT_ID in your shell rc file",
    )
}

/// Simple token store — access + refresh + expiry + tenant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenCache {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix timestamp (seconds) when access_token expires.
    pub expires_at: i64,
    /// Tenant ID extracted from MSAL cache. Used for all token requests
    /// so the app (already registered in this tenant) doesn't trigger
    /// admin consent.
    pub tenant_id: String,
}

impl TokenCache {
    pub fn is_expired(&self) -> bool {
        Utc::now().timestamp() >= self.expires_at - 60
    }
}

// ---------------------------------------------------------------------------
// Token storage — macOS Keychain via `security` CLI
// ---------------------------------------------------------------------------

const KEYCHAIN_SERVICE: &str = "graphrs";

fn keychain_account() -> String {
    std::env::var("USER").unwrap_or_else(|_| "graphrs".to_owned())
}

pub fn load_token() -> Result<Option<TokenCache>> {
    let account = keychain_account();
    let output = Command::new("security")
        .args([
            "find-generic-password",
            "-s", KEYCHAIN_SERVICE,
            "-a", &account,
            "-w",
        ])
        .output()?;

    if !output.status.success() {
        return Ok(None);
    }

    // `security -w` returns the stored data as a hex string on macOS.
    let hex = String::from_utf8(output.stdout)?;
    let hex = hex.trim();
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<std::result::Result<_, _>>()
        .context("keychain returned non-hex data")?;
    let cache: TokenCache = serde_json::from_slice(&bytes)?;
    Ok(Some(cache))
}

pub fn save_token(cache: &TokenCache) -> Result<()> {
    let json = serde_json::to_string_pretty(cache)?;
    let account = keychain_account();

    // Delete any existing entry first (add-generic-password won't overwrite).
    let _ = Command::new("security")
        .args([
            "delete-generic-password",
            "-s", KEYCHAIN_SERVICE,
            "-a", &account,
        ])
        .output();

    let status = Command::new("security")
        .args([
            "add-generic-password",
            "-s", KEYCHAIN_SERVICE,
            "-a", &account,
            "-w", &json,
        ])
        .status()?;

    if !status.success() {
        bail!("security add-generic-password failed");
    }
    Ok(())
}

/// Explicitly authenticate via device code flow and cache the result.
/// Use this for `login` — always prompts, ignores any existing cache.
pub async fn login() -> Result<()> {
    let tenant_id = load_token()?
        .map(|c| c.tenant_id)
        .unwrap_or_else(|| resolve_tenant_id(None).unwrap_or_default());
    let tenant_id = resolve_tenant_id(Some(&tenant_id))?;
    let cache = device_code_flow(&tenant_id).await?;
    save_token(&cache)?;
    eprintln!("Token saved to macOS Keychain.");
    Ok(())
}

/// Return a valid (non-expired) access token.
///
/// Resolution order:
/// 1. State-dir cache, not expired → use as-is.
/// 2. State-dir cache, expired → silent refresh.
/// 3. Refresh fails (token expired after ~90 days) → device code flow.
/// 4. No state-dir cache → device code flow.
pub async fn get_access_token() -> Result<String> {
    match load_token()? {
        Some(cache) if !cache.is_expired() => return Ok(cache.access_token),
        Some(cache) => {
            match do_refresh(&cache.refresh_token, &cache.tenant_id).await {
                Ok(refreshed) => {
                    save_token(&refreshed)?;
                    return Ok(refreshed.access_token);
                }
                Err(e) => {
                    eprintln!("Token refresh failed ({e}), re-authenticating…");
                    let fresh = device_code_flow(&cache.tenant_id).await?;
                    save_token(&fresh)?;
                    return Ok(fresh.access_token);
                }
            }
        }
        None => {}
    }

    // No cache at all — device code flow.
    let tenant_id = resolve_tenant_id(None)?;
    let cache = device_code_flow(&tenant_id).await?;
    save_token(&cache)?;
    Ok(cache.access_token)
}

// ---------------------------------------------------------------------------
// Device code flow  (login + fallback when refresh token expires after ~90 days)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    interval: u64,
}

async fn device_code_flow(tenant_id: &str) -> Result<TokenCache> {
    let client = reqwest::Client::new();

    let cid = client_id()?;
    let dc: DeviceCodeResponse = client
        .post(format!(
            "https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/devicecode"
        ))
        .form(&[
            ("client_id", cid.as_str()),
            ("scope", "Calendars.ReadWrite offline_access"),
        ])
        .send()
        .await?
        .json()
        .await?;

    eprintln!("\nVisit: {}\nEnter code: {}\n", dc.verification_uri, dc.user_code);

    let interval = std::time::Duration::from_secs(dc.interval.max(5));
    loop {
        tokio::time::sleep(interval).await;

        let resp: TokenResponse = client
            .post(format!(
                "https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token"
            ))
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", cid.as_str()),
                ("device_code", dc.device_code.as_str()),
            ])
            .send()
            .await?
            .json()
            .await?;

        match resp.error.as_str() {
            "" => {
                return Ok(TokenCache {
                    access_token: resp.access_token,
                    refresh_token: resp
                        .refresh_token
                        .ok_or_else(|| anyhow!("no refresh_token in response"))?,
                    expires_at: Utc::now().timestamp() + resp.expires_in,
                    tenant_id: tenant_id.to_owned(),
                });
            }
            "authorization_pending" | "slow_down" => continue,
            other => bail!("device code error: {other}: {}", resp.error_description),
        }
    }
}

// ---------------------------------------------------------------------------
// Token refresh
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct TokenResponse {
    #[serde(default)]
    access_token: String,
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

async fn do_refresh(refresh_tok: &str, tenant_id: &str) -> Result<TokenCache> {
    let cid = client_id()?;
    let resp: TokenResponse = reqwest::Client::new()
        .post(format!(
            "https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token"
        ))
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", cid.as_str()),
            ("refresh_token", refresh_tok),
        ])
        .send()
        .await?
        .json()
        .await?;

    if !resp.error.is_empty() {
        bail!("{}: {}", resp.error, resp.error_description);
    }

    Ok(TokenCache {
        access_token: resp.access_token,
        refresh_token: resp.refresh_token.unwrap_or_else(|| refresh_tok.to_owned()),
        expires_at: Utc::now().timestamp() + resp.expires_in,
        tenant_id: tenant_id.to_owned(),
    })
}
