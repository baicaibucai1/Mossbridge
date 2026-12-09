use anyhow::{Context, Result, bail};

pub const CURSEFORGE_API_KEY_ENV: &str = "MOSSBRIDGE_CURSEFORGE_API_KEY";
const KEYRING_SERVICE: &str = "com.mossbridge.launcher";
const KEYRING_ACCOUNT: &str = "curseforge-api-key";

pub fn configured_curseforge_api_key() -> Result<Option<String>> {
    if let Ok(value) = std::env::var(CURSEFORGE_API_KEY_ENV) {
        let value = value.trim();
        if !value.is_empty() {
            return validate_curseforge_api_key(value).map(Some);
        }
    }

    #[cfg(windows)]
    {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .context("打开 Windows 凭据管理器失败")?;
        match entry.get_secret() {
            Ok(secret) => {
                let value =
                    String::from_utf8(secret).context("已保存的 CurseForge API key 无效")?;
                validate_curseforge_api_key(value.trim()).map(Some)
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error).context("读取 CurseForge API key 失败"),
        }
    }
    #[cfg(not(windows))]
    {
        Ok(None)
    }
}

pub fn save_curseforge_api_key(value: &str) -> Result<()> {
    let value = validate_curseforge_api_key(value)?;
    #[cfg(windows)]
    {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .context("打开 Windows 凭据管理器失败")?;
        entry
            .set_secret(value.as_bytes())
            .context("保存 CurseForge API key 到 Windows 凭据管理器失败")
    }
    #[cfg(not(windows))]
    {
        let _ = value;
        bail!("当前平台尚未实现 CurseForge API key 安全存储")
    }
}

pub fn clear_curseforge_api_key() -> Result<()> {
    #[cfg(windows)]
    {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .context("打开 Windows 凭据管理器失败")?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error).context("删除 CurseForge API key 失败"),
        }
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

fn validate_curseforge_api_key(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        bail!("CurseForge API key 不能为空");
    }
    if value.len() > 256 || value.chars().any(char::is_control) {
        bail!("CurseForge API key 格式无效");
    }
    Ok(value.to_string())
}
