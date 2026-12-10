use anyhow::{Context, Result, bail};
use launcher_core::{LoaderKind, LoaderRef, parse_server_address};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_SERVER_ADDRESS: &str = "play.example.com:25565";

const STORE_VERSION: u32 = 1;
const DEFAULT_INSTANCE_ID: &str = "default";
const MAX_INSTANCE_NAME_CHARS: usize = 40;
const MAX_INSTANCES: usize = 32;

fn default_auto_join() -> bool {
    true
}

fn default_instance(default_server: &str) -> InstanceRecord {
    InstanceRecord {
        id: DEFAULT_INSTANCE_ID.to_string(),
        name: "好友服务器".to_string(),
        server: default_server.to_string(),
        auto_join: true,
        minecraft_version: Some("1.21.1".to_string()),
        loader: Some(LoaderRef {
            kind: LoaderKind::NeoForge,
            version: "21.1.268".to_string(),
        }),
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstanceRecord {
    id: String,
    name: String,
    server: String,
    #[serde(default = "default_auto_join")]
    auto_join: bool,
    #[serde(default)]
    minecraft_version: Option<String>,
    #[serde(default)]
    loader: Option<LoaderRef>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstanceStore {
    version: u32,
    active_id: String,
    instances: Vec<InstanceRecord>,
}

#[derive(Clone, Debug)]
pub struct ActiveInstance {
    pub id: String,
    pub name: String,
    pub server: String,
    pub auto_join: bool,
    pub game_root: PathBuf,
    pub minecraft_version: Option<String>,
    pub loader: Option<LoaderRef>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceView {
    pub id: String,
    pub name: String,
    pub server: String,
    pub auto_join: bool,
    pub game_root: String,
    pub minecraft_version: Option<String>,
    pub loader: Option<LoaderRef>,
    pub active: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceList {
    pub active_id: String,
    pub install_root: String,
    pub instances: Vec<InstanceView>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstanceRequest {
    pub name: String,
    pub server: String,
    #[serde(default = "default_auto_join")]
    pub auto_join: bool,
    #[serde(default)]
    pub minecraft_version: Option<String>,
    #[serde(default)]
    pub loader: Option<LoaderRef>,
}

pub struct InstanceManager {
    store_path: PathBuf,
    instances_root: PathBuf,
    install_root: PathBuf,
    store: InstanceStore,
}

impl InstanceManager {
    pub fn load(install_root: PathBuf, default_server: &str) -> Result<Self> {
        let install_root = std::path::absolute(&install_root)
            .with_context(|| format!("resolve install root {}", install_root.display()))?;
        let base = install_root
            .parent()
            .context("install root has no parent directory")?;
        let store_path = base.join("instances.json");
        let instances_root = base.join("instances");
        fs::create_dir_all(&instances_root)
            .with_context(|| format!("create instances directory {}", instances_root.display()))?;

        let store = match read_store(&store_path) {
            Ok(Some(store)) => store,
            Ok(None) => InstanceStore {
                version: STORE_VERSION,
                active_id: DEFAULT_INSTANCE_ID.to_string(),
                instances: vec![default_instance(default_server)],
            },
            Err(error) => {
                let backup = corrupt_backup_path(&store_path);
                let _ = fs::rename(&store_path, &backup);
                log::warn!(
                    "instance store {} is unreadable: {error:#}; backed up to {} and starting fresh",
                    store_path.display(),
                    backup.display()
                );
                InstanceStore {
                    version: STORE_VERSION,
                    active_id: DEFAULT_INSTANCE_ID.to_string(),
                    instances: vec![default_instance(default_server)],
                }
            }
        };

        let mut manager = Self {
            store_path,
            instances_root,
            install_root,
            store,
        };
        manager.normalize(default_server)?;
        manager.ensure_roots()?;
        manager.persist()?;
        Ok(manager)
    }

    pub fn list(&self) -> InstanceList {
        InstanceList {
            active_id: self.store.active_id.clone(),
            install_root: self.install_root.to_string_lossy().into_owned(),
            instances: self
                .store
                .instances
                .iter()
                .map(|instance| self.view(instance))
                .collect(),
        }
    }

    pub fn active(&self) -> Result<ActiveInstance> {
        let record = self.active_record()?;
        Ok(ActiveInstance {
            id: record.id.clone(),
            name: record.name.clone(),
            server: record.server.clone(),
            auto_join: record.auto_join,
            game_root: self.game_root_for(&record.id),
            minecraft_version: record.minecraft_version.clone(),
            loader: record.loader.clone(),
        })
    }

    pub fn active_view(&self) -> Result<InstanceView> {
        let record = self.active_record()?;
        Ok(self.view(record))
    }

    pub fn switch(&mut self, id: &str) -> Result<InstanceView> {
        let id = id.trim();
        if !self
            .store
            .instances
            .iter()
            .any(|instance| instance.id == id)
        {
            bail!("实例不存在：{id}");
        }
        self.store.active_id = id.to_string();
        let root = self.game_root_for(id);
        fs::create_dir_all(&root)
            .with_context(|| format!("create instance directory {}", root.display()))?;
        self.persist()?;
        self.active_view()
    }

    pub fn create(&mut self, request: &CreateInstanceRequest) -> Result<InstanceView> {
        if self.store.instances.len() >= MAX_INSTANCES {
            bail!("最多只能创建 {MAX_INSTANCES} 个实例");
        }
        let name = validate_name(&request.name)?;
        let server = validate_server(&request.server)?;
        let minecraft_version = Some(validate_minecraft_version(
            request.minecraft_version.as_deref().unwrap_or("1.21.1"),
        )?);
        let loader = validate_loader(request.loader.clone())?;
        let id = self.next_instance_id();
        let root = self.game_root_for(&id);
        fs::create_dir_all(&root)
            .with_context(|| format!("create instance directory {}", root.display()))?;

        let record = InstanceRecord {
            id: id.clone(),
            name,
            server,
            auto_join: request.auto_join,
            minecraft_version,
            loader,
        };
        let previous_active = self.store.active_id.clone();
        self.store.instances.push(record);
        self.store.active_id = id;
        if let Err(error) = self.persist() {
            self.store.instances.pop();
            self.store.active_id = previous_active;
            let _ = fs::remove_dir_all(&root);
            return Err(error);
        }
        self.active_view()
    }

    pub fn update_runtime_for(
        &mut self,
        id: &str,
        minecraft_version: Option<&str>,
        loader: Option<LoaderRef>,
    ) -> Result<InstanceView> {
        let minecraft_version = minecraft_version
            .map(validate_minecraft_version)
            .transpose()?;
        let loader = validate_loader(loader)?;
        let record = self
            .store
            .instances
            .iter_mut()
            .find(|instance| instance.id == id)
            .with_context(|| format!("实例不存在：{id}"))?;
        if let Some(minecraft_version) = minecraft_version {
            record.minecraft_version = Some(minecraft_version);
        }
        if let Some(loader) = loader {
            record.loader = Some(loader);
        }
        let updated = record.clone();
        self.persist()?;
        Ok(self.view(&updated))
    }

    pub fn update_server(&mut self, server: &str) -> Result<InstanceView> {
        let server = validate_server(server)?;
        let active_id = self.store.active_id.clone();
        let record = self
            .store
            .instances
            .iter_mut()
            .find(|instance| instance.id == active_id)
            .context("active instance is missing")?;
        record.server = server;
        self.persist()?;
        self.active_view()
    }

    pub fn update_auto_join_for(&mut self, id: &str, auto_join: bool) -> Result<()> {
        let record = self
            .store
            .instances
            .iter_mut()
            .find(|instance| instance.id == id)
            .context("instance is missing")?;
        if record.auto_join != auto_join {
            record.auto_join = auto_join;
            self.persist()?;
        }
        Ok(())
    }

    pub fn remove(&mut self, id: &str, fallback_active: &str) -> Result<()> {
        let id = id.trim();
        if id == DEFAULT_INSTANCE_ID {
            bail!("默认实例不能删除");
        }
        let index = self
            .store
            .instances
            .iter()
            .position(|instance| instance.id == id)
            .with_context(|| format!("实例不存在：{id}"))?;
        let root = self.game_root_for(id);
        let removed = self.store.instances.remove(index);
        let previous_active = self.store.active_id.clone();
        if previous_active == id {
            self.store.active_id = self
                .store
                .instances
                .iter()
                .find(|instance| instance.id == fallback_active)
                .or_else(|| self.store.instances.first())
                .map(|instance| instance.id.clone())
                .context("实例列表中已没有可用的实例")?;
        }

        if let Err(error) = self.persist() {
            self.store.instances.insert(index, removed);
            self.store.active_id = previous_active;
            return Err(error);
        }

        if let Err(error) = fs::remove_dir_all(&root)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!(
                "could not remove rolled-back instance directory {}: {error}",
                root.display()
            );
        }
        Ok(())
    }

    fn normalize(&mut self, default_server: &str) -> Result<()> {
        if self.store.version != STORE_VERSION {
            bail!(
                "unsupported instance store version {}; expected {STORE_VERSION}",
                self.store.version
            );
        }
        if self.store.instances.is_empty() {
            bail!("instance store contains no instances");
        }

        let mut seen = HashSet::with_capacity(self.store.instances.len());
        for instance in &mut self.store.instances {
            validate_id(&instance.id)?;
            if !seen.insert(instance.id.clone()) {
                bail!("duplicate instance id: {}", instance.id);
            }
            instance.name =
                validate_name(&instance.name).unwrap_or_else(|_| format!("服务器 {}", instance.id));
            instance.server =
                validate_server(&instance.server).unwrap_or_else(|_| default_server.to_string());
            instance.minecraft_version = Some(
                instance
                    .minecraft_version
                    .as_deref()
                    .and_then(|value| validate_minecraft_version(value).ok())
                    .unwrap_or_else(|| "1.21.1".to_string()),
            );
            instance.loader = instance
                .loader
                .clone()
                .and_then(|loader| validate_loader(Some(loader)).ok().flatten());
            if instance.id == DEFAULT_INSTANCE_ID
                && instance.server == default_server
                && instance.loader.is_none()
            {
                instance.loader = Some(LoaderRef {
                    kind: LoaderKind::NeoForge,
                    version: "21.1.268".to_string(),
                });
            }
        }

        if !self
            .store
            .instances
            .iter()
            .any(|instance| instance.id == self.store.active_id)
        {
            self.store.active_id = self.store.instances[0].id.clone();
        }
        Ok(())
    }

    fn ensure_roots(&self) -> Result<()> {
        fs::create_dir_all(&self.install_root)
            .with_context(|| format!("create install root {}", self.install_root.display()))?;
        fs::create_dir_all(&self.instances_root).with_context(|| {
            format!(
                "create instances directory {}",
                self.instances_root.display()
            )
        })?;
        for instance in &self.store.instances {
            let root = self.game_root_for(&instance.id);
            fs::create_dir_all(&root)
                .with_context(|| format!("create instance directory {}", root.display()))?;
        }
        Ok(())
    }

    fn active_record(&self) -> Result<&InstanceRecord> {
        self.store
            .instances
            .iter()
            .find(|instance| instance.id == self.store.active_id)
            .context("active instance is missing")
    }

    fn view(&self, instance: &InstanceRecord) -> InstanceView {
        InstanceView {
            id: instance.id.clone(),
            name: instance.name.clone(),
            server: instance.server.clone(),
            auto_join: instance.auto_join,
            game_root: self
                .game_root_for(&instance.id)
                .to_string_lossy()
                .into_owned(),
            minecraft_version: instance.minecraft_version.clone(),
            loader: instance.loader.clone(),
            active: instance.id == self.store.active_id,
        }
    }

    fn game_root_for(&self, id: &str) -> PathBuf {
        if id == DEFAULT_INSTANCE_ID {
            self.install_root.clone()
        } else {
            self.instances_root.join(id)
        }
    }

    fn next_instance_id(&self) -> String {
        let started = unix_nanos();
        let mut attempt = 0_u128;
        loop {
            let id = format!("instance-{:x}", started.saturating_add(attempt));
            if !self
                .store
                .instances
                .iter()
                .any(|instance| instance.id == id)
            {
                return id;
            }
            attempt = attempt.saturating_add(1);
        }
    }

    fn persist(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.store).context("serialize instance store")?;
        let temporary = self.store_path.with_extension(format!(
            "json.tmp-{}-{}",
            std::process::id(),
            unix_nanos()
        ));
        let result = (|| -> Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .with_context(|| format!("create {}", temporary.display()))?;
            file.write_all(&bytes)
                .with_context(|| format!("write {}", temporary.display()))?;
            file.write_all(b"\n")
                .with_context(|| format!("write {}", temporary.display()))?;
            file.sync_all()
                .with_context(|| format!("sync {}", temporary.display()))?;
            fs::rename(&temporary, &self.store_path).with_context(|| {
                format!(
                    "move {} to {}",
                    temporary.display(),
                    self.store_path.display()
                )
            })?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

fn read_store(path: &Path) -> Result<Option<InstanceStore>> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let store =
        serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?;
    Ok(Some(store))
}

fn validate_id(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        bail!("invalid instance id: {value}");
    }
    Ok(())
}

fn validate_name(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        bail!("实例名称不能为空");
    }
    if value.chars().count() > MAX_INSTANCE_NAME_CHARS {
        bail!("实例名称不能超过 {MAX_INSTANCE_NAME_CHARS} 个字符");
    }
    if value.chars().any(char::is_control) {
        bail!("实例名称包含不可用字符");
    }
    Ok(value.to_string())
}

fn validate_server(value: &str) -> Result<String> {
    let value = value.trim();
    parse_server_address(value).with_context(|| format!("服务器地址无效：{value}"))?;
    if value.len() > 255 {
        bail!("服务器地址过长");
    }
    Ok(value.to_string())
}

fn validate_minecraft_version(value: &str) -> Result<String> {
    validate_version_component(value, "Minecraft 版本")?;
    Ok(value.trim().to_string())
}

fn validate_loader(loader: Option<LoaderRef>) -> Result<Option<LoaderRef>> {
    let Some(mut loader) = loader else {
        return Ok(None);
    };
    if loader.kind == LoaderKind::Vanilla {
        return Ok(None);
    }
    let version = loader.version.trim().to_string();
    validate_version_component(&version, "加载器版本")?;
    loader.version = version;
    Ok(Some(loader))
}

fn validate_version_component(value: &str, label: &str) -> Result<()> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+'))
    {
        bail!("{label}格式无效：{value}");
    }
    Ok(())
}

fn corrupt_backup_path(path: &Path) -> PathBuf {
    path.with_extension(format!("json.corrupt-{}", unix_nanos()))
}

fn unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{CreateInstanceRequest, DEFAULT_SERVER_ADDRESS, InstanceManager};
    use launcher_core::{LoaderKind, LoaderRef};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TemporaryDirectory(PathBuf);

    impl TemporaryDirectory {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "mossbridge-instances-{label}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn install_root(&self) -> PathBuf {
            self.0.join("minecraft")
        }
    }

    impl Drop for TemporaryDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn request(name: &str, server: &str) -> CreateInstanceRequest {
        CreateInstanceRequest {
            name: name.to_string(),
            server: server.to_string(),
            auto_join: true,
            minecraft_version: None,
            loader: None,
        }
    }

    #[test]
    fn creates_switches_and_persists_instances() {
        let temporary = TemporaryDirectory::new("persist");
        let install_root = temporary.install_root();
        let mut manager =
            InstanceManager::load(install_root.clone(), DEFAULT_SERVER_ADDRESS).unwrap();

        let initial = manager.list();
        assert_eq!(initial.instances.len(), 1);
        assert_eq!(initial.active_id, "default");
        assert_eq!(
            initial.instances[0].game_root,
            install_root.to_string_lossy()
        );

        let created = manager
            .create(&request("第二服务器", "play.example.com:25566"))
            .unwrap();
        assert!(created.active);
        assert_eq!(created.name, "第二服务器");
        let created_root = PathBuf::from(&created.game_root);
        assert!(created_root.is_dir());
        assert!(!created_root.starts_with(&install_root));
        assert_eq!(
            created_root
                .parent()
                .and_then(|parent| parent.file_name())
                .and_then(|name| name.to_str()),
            Some("instances")
        );

        manager.switch("default").unwrap();
        assert_eq!(manager.active().unwrap().id, "default");

        let mut reloaded = InstanceManager::load(install_root, DEFAULT_SERVER_ADDRESS).unwrap();
        assert_eq!(reloaded.list().instances.len(), 2);
        assert_eq!(reloaded.active().unwrap().id, "default");
        reloaded.update_server("new.example.com:25567").unwrap();
        assert_eq!(reloaded.active().unwrap().server, "new.example.com:25567");
    }

    #[test]
    fn rejects_invalid_servers_and_names() {
        let temporary = TemporaryDirectory::new("validation");
        let mut manager =
            InstanceManager::load(temporary.install_root(), DEFAULT_SERVER_ADDRESS).unwrap();

        assert!(manager.create(&request("", "play.example.com")).is_err());
        assert!(manager.create(&request("服务器", "")).is_err());
        assert!(manager.create(&request("服务器", "bad host")).is_err());
    }

    #[test]
    fn persists_runtime_metadata() {
        let temporary = TemporaryDirectory::new("runtime");
        let install_root = temporary.install_root();
        let mut manager =
            InstanceManager::load(install_root.clone(), DEFAULT_SERVER_ADDRESS).unwrap();
        let created = manager
            .create(&CreateInstanceRequest {
                name: "NeoForge 服务器".to_string(),
                server: "play.example.com:25566".to_string(),
                auto_join: false,
                minecraft_version: Some("1.21.1".to_string()),
                loader: Some(LoaderRef {
                    kind: LoaderKind::NeoForge,
                    version: "21.1.268".to_string(),
                }),
            })
            .unwrap();
        assert_eq!(created.minecraft_version.as_deref(), Some("1.21.1"));
        assert!(!created.auto_join);
        assert_eq!(
            created
                .loader
                .as_ref()
                .map(|loader| loader.version.as_str()),
            Some("21.1.268")
        );

        manager
            .update_runtime_for(
                &created.id,
                Some("1.21.1"),
                Some(LoaderRef {
                    kind: LoaderKind::NeoForge,
                    version: "21.1.300".to_string(),
                }),
            )
            .unwrap();
        manager.update_auto_join_for(&created.id, true).unwrap();

        let reloaded = InstanceManager::load(install_root, DEFAULT_SERVER_ADDRESS).unwrap();
        let active = reloaded.active().unwrap();
        assert_eq!(active.minecraft_version.as_deref(), Some("1.21.1"));
        assert!(active.auto_join);
        assert_eq!(
            active.loader.as_ref().map(|loader| loader.version.as_str()),
            Some("21.1.300")
        );
    }

    #[test]
    fn updates_auto_join_for_the_requested_instance() {
        let temporary = TemporaryDirectory::new("auto-join-target");
        let install_root = temporary.install_root();
        let mut manager =
            InstanceManager::load(install_root.clone(), DEFAULT_SERVER_ADDRESS).unwrap();
        let first = manager
            .create(&request("第一个服务器", "play.example.com:25566"))
            .unwrap();
        let second = manager
            .create(&request("第二个服务器", "play.example.com:25567"))
            .unwrap();

        manager.switch(&first.id).unwrap();
        manager.update_auto_join_for(&second.id, false).unwrap();

        let reloaded = InstanceManager::load(install_root, DEFAULT_SERVER_ADDRESS).unwrap();
        let instances = reloaded.list().instances;
        assert!(
            instances
                .iter()
                .find(|item| item.id == first.id)
                .unwrap()
                .auto_join
        );
        assert!(
            !instances
                .iter()
                .find(|item| item.id == second.id)
                .unwrap()
                .auto_join
        );
    }
}
