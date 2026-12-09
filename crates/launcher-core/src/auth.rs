use anyhow::{Context, Result, bail};
use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MICROSOFT_CLIENT_ID_ENV: &str = "MOSSBRIDGE_MS_CLIENT_ID";

const DEVICE_CODE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const DEVICE_CODE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const SCOPE: &str = "XboxLive.signin offline_access";
const XBOX_USER_AUTH_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MINECRAFT_LOGIN_URL: &str =
    "https://api.minecraftservices.com/authentication/login_with_xbox";
const MINECRAFT_ENTITLEMENTS_URL: &str = "https://api.minecraftservices.com/entitlements/mcstore";
const MINECRAFT_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const KEYRING_SERVICE: &str = "com.mossbridge.launcher";
const KEYRING_ACCOUNT: &str = "microsoft-account";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MinecraftProfile {
    pub id: String,
    pub name: String,
}

#[derive(Clone)]
pub struct AuthSession {
    pub(crate) access_token: String,
    pub(crate) username: String,
    pub(crate) uuid: String,
    pub(crate) xuid: String,
    pub(crate) client_id: String,
    pub(crate) expires_at_unix: u64,
}

impl AuthSession {
    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn uuid(&self) -> &str {
        &self.uuid
    }

    pub fn expires_at_unix(&self) -> u64 {
        self.expires_at_unix
    }
}

impl fmt::Debug for AuthSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthSession")
            .field("username", &self.username)
            .field("uuid", &self.uuid)
            .field("client_id", &self.client_id)
            .field("expires_at_unix", &self.expires_at_unix)
            .field("access_token", &"<redacted>")
            .finish()
    }
}

pub struct AuthenticatedAccount {
    session: AuthSession,
    refresh_token: String,
}

impl AuthenticatedAccount {
    pub fn session(&self) -> &AuthSession {
        &self.session
    }

    pub fn profile(&self) -> MinecraftProfile {
        MinecraftProfile {
            id: self.session.uuid.clone(),
            name: self.session.username.clone(),
        }
    }

    pub fn save(&self) -> Result<()> {
        save_stored_account(&StoredAccount {
            refresh_token: self.refresh_token.clone(),
            profile: self.profile(),
        })
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCodePrompt {
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: Option<String>,
    pub expires_in: u64,
    pub interval: u64,
    pub message: String,
}

#[derive(Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    #[serde(default)]
    verification_uri_complete: Option<String>,
    expires_in: u64,
    interval: u64,
    message: String,
}

impl DeviceCodeResponse {
    fn prompt(&self) -> DeviceCodePrompt {
        DeviceCodePrompt {
            user_code: self.user_code.clone(),
            verification_uri: self.verification_uri.clone(),
            verification_uri_complete: self.verification_uri_complete.clone(),
            expires_in: self.expires_in,
            interval: self.interval,
            message: self.message.clone(),
        }
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct OAuthErrorResponse {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct XboxAuthorization {
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "DisplayClaims")]
    display_claims: XboxDisplayClaims,
}

#[derive(Deserialize)]
struct XboxDisplayClaims {
    xui: Vec<XboxUserClaim>,
}

#[derive(Deserialize)]
struct XboxUserClaim {
    uhs: String,
    #[serde(default)]
    xid: Option<String>,
}

#[derive(Deserialize)]
struct MinecraftLoginResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct MinecraftEntitlements {
    items: Vec<MinecraftEntitlement>,
}

#[derive(Deserialize)]
struct MinecraftEntitlement {
    name: String,
}

#[derive(Serialize, Deserialize)]
struct StoredAccount {
    refresh_token: String,
    profile: MinecraftProfile,
}

enum DeviceTokenPoll {
    Pending,
    SlowDown,
    Complete(TokenResponse),
}

pub fn microsoft_client_id(explicit: Option<&str>) -> Result<String> {
    let client_id = explicit
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var(MICROSOFT_CLIENT_ID_ENV)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .context(format!(
            "缺少微软应用 client ID；请设置 {MICROSOFT_CLIENT_ID_ENV} 或传入 --client-id"
        ))?;
    validate_client_id(&client_id)?;
    Ok(client_id)
}

pub fn authenticate_with_device_code<F>(
    client: &Client,
    client_id: &str,
    mut on_prompt: F,
) -> Result<AuthenticatedAccount>
where
    F: FnMut(&DeviceCodePrompt),
{
    validate_client_id(client_id)?;
    let device = request_device_code(client, client_id)?;
    let prompt = device.prompt();
    on_prompt(&prompt);

    let started = SystemTime::now();
    let mut interval = prompt.interval.max(1);
    let token = loop {
        if elapsed_seconds(started)? >= prompt.expires_in {
            bail!("微软设备码已过期，请重新登录");
        }
        thread::sleep(Duration::from_secs(interval));
        match poll_device_token(client, client_id, &device.device_code)? {
            DeviceTokenPoll::Pending => {}
            DeviceTokenPoll::SlowDown => interval = interval.saturating_add(5),
            DeviceTokenPoll::Complete(value) => {
                break value;
            }
        }
    };

    let refresh_token = token
        .refresh_token
        .clone()
        .context("微软登录未返回 refresh token，请检查 Azure 应用是否配置 offline_access")?;
    let session = exchange_minecraft_session(client, client_id, &token.access_token)?;
    Ok(AuthenticatedAccount {
        session,
        refresh_token,
    })
}

pub fn refresh_saved_account(client: &Client, client_id: &str) -> Result<AuthenticatedAccount> {
    validate_client_id(client_id)?;
    let stored = load_stored_account()?.context("没有已保存的微软账号，请先登录")?;
    let token = refresh_microsoft_token(client, client_id, &stored.refresh_token)?;
    let refresh_token = token
        .refresh_token
        .unwrap_or_else(|| stored.refresh_token.clone());
    let session = exchange_minecraft_session(client, client_id, &token.access_token)?;
    let account = AuthenticatedAccount {
        session,
        refresh_token,
    };
    account.save()?;
    Ok(account)
}

pub fn saved_profile() -> Result<Option<MinecraftProfile>> {
    Ok(load_stored_account()?.map(|account| account.profile))
}

pub fn sign_out() -> Result<()> {
    #[cfg(windows)]
    {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .context("打开 Windows 凭据管理器失败")?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error).context("删除已保存的微软账号失败"),
        }
    }
    #[cfg(not(windows))]
    {
        bail!("当前平台尚未实现安全凭据存储")
    }
}

fn request_device_code(client: &Client, client_id: &str) -> Result<DeviceCodeResponse> {
    let response = post_form(
        client,
        DEVICE_CODE_URL,
        &[("client_id", client_id), ("scope", SCOPE)],
    )?;
    parse_success(response).context("申请微软设备码失败")
}

fn poll_device_token(
    client: &Client,
    client_id: &str,
    device_code: &str,
) -> Result<DeviceTokenPoll> {
    let response = post_form(
        client,
        TOKEN_URL,
        &[
            ("client_id", client_id),
            ("grant_type", DEVICE_CODE_GRANT),
            ("device_code", device_code),
        ],
    )?;
    let status = response.status();
    let body = response.text().context("读取微软登录响应失败")?;
    if status.is_success() {
        return serde_json::from_str(&body)
            .context("解析微软登录令牌失败")
            .map(DeviceTokenPoll::Complete);
    }

    let error: OAuthErrorResponse = serde_json::from_str(&body).context("解析微软登录错误失败")?;
    match error.error.as_str() {
        "authorization_pending" => Ok(DeviceTokenPoll::Pending),
        "slow_down" => Ok(DeviceTokenPoll::SlowDown),
        "expired_token" => bail!("微软设备码已过期，请重新登录"),
        "access_denied" => bail!("微软账号拒绝授权"),
        _ => bail!(
            "微软登录失败：{}",
            error
                .error_description
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(&error.error)
        ),
    }
}

fn refresh_microsoft_token(
    client: &Client,
    client_id: &str,
    refresh_token: &str,
) -> Result<TokenResponse> {
    let response = post_form(
        client,
        TOKEN_URL,
        &[
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("scope", SCOPE),
        ],
    )?;
    if !response.status().is_success() {
        let status = response.status();
        let error = parse_oauth_error(response).unwrap_or_else(|_| "未知错误".to_string());
        bail!("刷新微软令牌失败（HTTP {status}）：{error}");
    }
    parse_success(response).context("解析刷新后的微软令牌失败")
}

fn exchange_minecraft_session(
    client: &Client,
    client_id: &str,
    microsoft_access_token: &str,
) -> Result<AuthSession> {
    let xbox = authenticate_xbox(client, microsoft_access_token)?;
    let (xsts_token, uhs, xuid) = authorize_xsts(client, &xbox.token, xbox.display_claims)?;
    let minecraft = login_minecraft(client, &uhs, &xsts_token)?;
    ensure_minecraft_entitlement(client, &minecraft.access_token)?;
    let profile = fetch_minecraft_profile(client, &minecraft.access_token)?;
    let expires_at_unix = unix_now()?.saturating_add(minecraft.expires_in);

    Ok(AuthSession {
        access_token: minecraft.access_token,
        username: profile.name,
        uuid: profile.id,
        xuid,
        client_id: client_id.to_string(),
        expires_at_unix,
    })
}

fn authenticate_xbox(client: &Client, microsoft_access_token: &str) -> Result<XboxAuthorization> {
    let response = client
        .post(XBOX_USER_AUTH_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .header("x-xbl-contract-version", "1")
        .json(&json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={microsoft_access_token}")
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send()
        .context("请求 Xbox Live 鉴权失败")?;
    parse_success(response).context("Xbox Live 鉴权失败")
}

fn authorize_xsts(
    client: &Client,
    xbox_token: &str,
    claims: XboxDisplayClaims,
) -> Result<(String, String, String)> {
    let fallback_uhs = claims
        .xui
        .first()
        .map(|claim| claim.uhs.clone())
        .context("Xbox Live 响应缺少用户哈希")?;
    let fallback_xuid = claims
        .xui
        .first()
        .and_then(|claim| claim.xid.clone())
        .unwrap_or_default();

    let response = client
        .post(XSTS_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .header("x-xbl-contract-version", "1")
        .json(&json!({
            "Properties": {
                "SandboxId": "RETAIL",
                "UserTokens": [xbox_token],
            },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }))
        .send()
        .context("请求 Xbox XSTS 鉴权失败")?;
    let status = response.status();
    let body = response.text().context("读取 XSTS 响应失败")?;
    if !status.is_success() {
        let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let code = value.get("XErr").and_then(Value::as_u64).unwrap_or(0);
        let message = value
            .get("Message")
            .and_then(Value::as_str)
            .unwrap_or("XSTS 鉴权失败");
        bail!("XSTS 鉴权失败（XErr {code}）：{message}");
    }

    let value: Value = serde_json::from_str(&body).context("解析 XSTS 响应失败")?;
    let token = value
        .get("Token")
        .and_then(Value::as_str)
        .context("XSTS 响应缺少令牌")?
        .to_string();
    let xui = value
        .get("DisplayClaims")
        .and_then(|value| value.get("xui"))
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .context("XSTS 响应缺少用户声明")?;
    let uhs = xui
        .get("uhs")
        .and_then(Value::as_str)
        .unwrap_or(&fallback_uhs)
        .to_string();
    let xuid = xui
        .get("xid")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(fallback_xuid);
    let xuid = if xuid.is_empty() {
        "0".to_string()
    } else {
        xuid
    };
    Ok((token, uhs, xuid))
}

fn login_minecraft(client: &Client, uhs: &str, xsts_token: &str) -> Result<MinecraftLoginResponse> {
    let response = client
        .post(MINECRAFT_LOGIN_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&json!({
            "identityToken": format!("XBL3.0 x={uhs};{xsts_token}")
        }))
        .send()
        .context("请求 Minecraft 登录失败")?;
    parse_success(response).context("Minecraft 登录失败")
}

fn ensure_minecraft_entitlement(client: &Client, access_token: &str) -> Result<()> {
    let response = client
        .get(MINECRAFT_ENTITLEMENTS_URL)
        .bearer_auth(access_token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .context("检查 Minecraft 游戏所有权失败")?;
    let entitlements: MinecraftEntitlements =
        parse_success(response).context("检查 Minecraft 游戏所有权失败")?;
    if !entitlements.items.iter().any(|entitlement| {
        matches!(
            entitlement.name.as_str(),
            "product_minecraft" | "game_minecraft"
        )
    }) {
        bail!("该微软账号未拥有 Minecraft Java 版");
    }
    Ok(())
}

fn fetch_minecraft_profile(client: &Client, access_token: &str) -> Result<MinecraftProfile> {
    let response = client
        .get(MINECRAFT_PROFILE_URL)
        .bearer_auth(access_token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .context("获取 Minecraft 档案失败")?;
    if response.status() == StatusCode::NOT_FOUND {
        bail!("该微软账号没有 Minecraft Java 档案");
    }
    let profile: MinecraftProfile = parse_success(response).context("获取 Minecraft 档案失败")?;
    if profile.id.is_empty() || profile.name.is_empty() {
        bail!("Minecraft 档案缺少 UUID 或玩家名");
    }
    Ok(profile)
}

fn post_form(client: &Client, url: &str, values: &[(&str, &str)]) -> Result<Response> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(values.iter().copied())
        .finish();
    client
        .post(url)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(reqwest::header::ACCEPT, "application/json")
        .body(body)
        .send()
        .with_context(|| format!("POST {url}"))
}

fn parse_success<T: serde::de::DeserializeOwned>(response: Response) -> Result<T> {
    let status = response.status();
    let body = response.text().context("读取 HTTP 响应失败")?;
    if !status.is_success() {
        bail!("{}", response_error_message(&body, status));
    }
    serde_json::from_str(&body).context("解析 HTTP JSON 响应失败")
}

fn parse_oauth_error(response: Response) -> Result<String> {
    let status = response.status();
    if status == StatusCode::OK {
        bail!("响应不是错误");
    }
    let body = response.text().context("读取 OAuth 错误响应失败")?;
    Ok(response_error_message(&body, status))
}

fn response_error_message(body: &str, status: StatusCode) -> String {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return format!("HTTP {status}");
    };
    for key in ["error_description", "errorMessage", "error", "message"] {
        if let Some(message) = value.get(key).and_then(Value::as_str)
            && !message.trim().is_empty()
        {
            return message.to_string();
        }
    }
    format!("HTTP {status}")
}

fn save_stored_account(account: &StoredAccount) -> Result<()> {
    let payload = serde_json::to_vec(account).context("序列化微软账号失败")?;
    #[cfg(windows)]
    {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .context("打开 Windows 凭据管理器失败")?;
        entry
            .set_secret(&payload)
            .context("保存微软账号到 Windows 凭据管理器失败")
    }
    #[cfg(not(windows))]
    {
        let _ = payload;
        bail!("当前平台尚未实现安全凭据存储")
    }
}

fn load_stored_account() -> Result<Option<StoredAccount>> {
    #[cfg(windows)]
    {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .context("打开 Windows 凭据管理器失败")?;
        let payload = match entry.get_secret() {
            Ok(payload) => payload,
            Err(keyring::Error::NoEntry) => return Ok(None),
            Err(error) => return Err(error).context("读取已保存的微软账号失败"),
        };
        let account: StoredAccount =
            serde_json::from_slice(&payload).context("解析已保存的微软账号失败")?;
        if account.refresh_token.trim().is_empty()
            || account.profile.id.is_empty()
            || account.profile.name.is_empty()
        {
            bail!("已保存的微软账号数据不完整，请重新登录");
        }
        Ok(Some(account))
    }
    #[cfg(not(windows))]
    {
        Ok(None)
    }
}

fn validate_client_id(client_id: &str) -> Result<()> {
    if client_id.is_empty()
        || client_id.len() > 128
        || !client_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        bail!("微软应用 client ID 格式无效");
    }
    Ok(())
}

fn unix_now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("系统时间早于 Unix 纪元")?
        .as_secs())
}

fn elapsed_seconds(started: SystemTime) -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(started)
        .context("系统时间发生倒退")?
        .as_secs())
}

#[cfg(test)]
mod tests {
    use super::{AuthSession, MinecraftProfile, validate_client_id};

    #[test]
    fn validates_azure_client_id_shape() {
        assert!(validate_client_id("00000000-0000-0000-0000-000000000000").is_ok());
        assert!(validate_client_id("").is_err());
        assert!(validate_client_id("https://example.invalid").is_err());
        assert!(validate_client_id("value with spaces").is_err());
    }

    #[test]
    fn profile_serialization_contains_only_public_identity() {
        let profile = MinecraftProfile {
            id: "00000000000000000000000000000000".to_string(),
            name: "Player".to_string(),
        };
        let value = serde_json::to_value(profile).unwrap();
        assert_eq!(value["name"], "Player");
        assert!(value.get("access_token").is_none());
        assert!(value.get("refresh_token").is_none());
    }

    #[test]
    fn auth_session_debug_redacts_access_token() {
        let session = AuthSession {
            access_token: "sensitive-token".to_string(),
            username: "Player".to_string(),
            uuid: "00000000000000000000000000000000".to_string(),
            xuid: "1".to_string(),
            client_id: "00000000-0000-0000-0000-000000000000".to_string(),
            expires_at_unix: 1,
        };
        let debug = format!("{session:?}");
        assert!(!debug.contains("sensitive-token"));
        assert!(debug.contains("<redacted>"));
    }
}
