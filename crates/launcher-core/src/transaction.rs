use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const TRANSACTION_DIR: &str = ".mossbridge-tx";
const JOURNAL_FILE: &str = "journal.json";

#[derive(Clone, Debug, Deserialize, Serialize)]
struct JournalEntry {
    relative: String,
    backup: Option<String>,
    existed: bool,
}

#[derive(Debug, Deserialize, Serialize)]
struct Journal {
    entries: Vec<JournalEntry>,
}

pub struct FileTransaction {
    root: PathBuf,
    workspace: PathBuf,
    entries: Vec<JournalEntry>,
    committed: bool,
}

impl FileTransaction {
    pub fn new(root: &Path, label: &str) -> Result<Self> {
        let root = dunce::canonicalize(root)
            .with_context(|| format!("解析事务根目录 {} 失败", root.display()))?;
        let workspace = root.join(TRANSACTION_DIR).join(format!(
            "{label}-{}-{}",
            std::process::id(),
            unix_nanos()
        ));
        fs::create_dir_all(workspace.join("backups"))
            .with_context(|| format!("创建事务目录 {} 失败", workspace.display()))?;

        let transaction = Self {
            root,
            workspace,
            entries: Vec::new(),
            committed: false,
        };
        transaction.persist()?;
        Ok(transaction)
    }

    pub fn prepare_path(&mut self, destination: &Path) -> Result<()> {
        self.prepare_path_inner(destination, false)
    }

    pub fn prepare_path_preserve(&mut self, destination: &Path) -> Result<()> {
        self.prepare_path_inner(destination, true)
    }

    fn prepare_path_inner(&mut self, destination: &Path, preserve: bool) -> Result<()> {
        if self.committed {
            bail!("事务已经提交，不能再准备路径");
        }
        let relative = self.relative_path(destination)?;
        if self
            .entries
            .iter()
            .any(|entry| entry.relative.eq_ignore_ascii_case(&relative))
        {
            bail!("事务路径重复：{relative}");
        }
        if relative.starts_with(&format!("{TRANSACTION_DIR}/")) {
            bail!("不能把事务目录本身纳入事务：{relative}");
        }

        let metadata = match fs::symlink_metadata(destination) {
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("检查事务目标 {} 失败", destination.display()));
            }
        };
        if metadata
            .as_ref()
            .is_some_and(|value| value.file_type().is_symlink())
        {
            bail!("事务目标不能是符号链接：{}", destination.display());
        }
        if preserve && metadata.as_ref().is_some_and(std::fs::Metadata::is_dir) {
            bail!("保留式事务目标必须是文件：{}", destination.display());
        }

        let backup = metadata
            .as_ref()
            .map(|_| format!("backups/{}", self.entries.len()));
        if let Some(backup) = &backup {
            let backup_path = self.workspace.join(backup);
            if let Some(parent) = backup_path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("创建事务备份目录 {} 失败", parent.display()))?;
            }
            if preserve {
                fs::copy(destination, &backup_path).with_context(|| {
                    format!(
                        "复制备份 {} 到 {} 失败",
                        destination.display(),
                        backup_path.display()
                    )
                })?;
            } else {
                fs::rename(destination, &backup_path).with_context(|| {
                    format!(
                        "备份 {} 到 {} 失败",
                        destination.display(),
                        backup_path.display()
                    )
                })?;
            }
        }

        self.entries.push(JournalEntry {
            relative,
            backup,
            existed: metadata.is_some(),
        });
        self.persist()
    }

    pub fn commit(mut self) -> Result<()> {
        self.committed = true;
        fs::remove_dir_all(&self.workspace)
            .with_context(|| format!("清理安装事务目录 {} 失败", self.workspace.display()))?;
        Ok(())
    }

    pub fn recover(root: &Path) -> Result<usize> {
        let root = dunce::canonicalize(root)
            .with_context(|| format!("解析恢复根目录 {} 失败", root.display()))?;
        let transactions = root.join(TRANSACTION_DIR);
        let entries = match fs::read_dir(&transactions) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("读取事务目录 {} 失败", transactions.display()));
            }
        };

        let mut recovered = 0_usize;
        for entry in entries {
            let entry = entry.context("读取中断事务条目失败")?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let workspace = entry.path();
            let journal_path = workspace.join(JOURNAL_FILE);
            let journal = match fs::read(&journal_path) {
                Ok(bytes) => match serde_json::from_slice::<Journal>(&bytes) {
                    Ok(journal) => journal,
                    Err(error) => {
                        eprintln!("无法解析中断事务 {}：{error}", journal_path.display());
                        continue;
                    }
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    eprintln!("无法读取中断事务 {}：{error}", journal_path.display());
                    continue;
                }
            };
            if rollback_entries(&root, &workspace, &journal.entries).is_ok() {
                let _ = fs::remove_dir_all(&workspace);
                recovered += 1;
            }
        }
        Ok(recovered)
    }

    fn relative_path(&self, destination: &Path) -> Result<String> {
        let relative = destination.strip_prefix(&self.root).with_context(|| {
            format!(
                "事务目标 {} 不在根目录 {} 内",
                destination.display(),
                self.root.display()
            )
        })?;
        let mut segments = Vec::new();
        for component in relative.components() {
            let Component::Normal(segment) = component else {
                bail!("事务目标不是安全的相对路径：{}", destination.display());
            };
            let segment = segment
                .to_str()
                .with_context(|| format!("事务路径不是有效 Unicode：{}", destination.display()))?;
            if segment.is_empty() || segment.contains('/') || segment.contains('\\') {
                bail!("事务路径包含非法片段：{}", destination.display());
            }
            segments.push(segment.to_string());
        }
        if segments.is_empty() {
            bail!("事务目标不能是根目录");
        }
        Ok(segments.join("/"))
    }

    fn persist(&self) -> Result<()> {
        let journal = serde_json::to_vec_pretty(&Journal {
            entries: self.entries.clone(),
        })
        .context("序列化安装事务失败")?;
        let path = self.workspace.join(JOURNAL_FILE);
        let temporary = self.workspace.join(format!(
            "{JOURNAL_FILE}.tmp-{}-{}",
            std::process::id(),
            unix_nanos()
        ));
        let result = (|| -> Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .with_context(|| format!("创建事务日志 {} 失败", temporary.display()))?;
            file.write_all(&journal)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            if path.exists() {
                fs::remove_file(&path)
                    .with_context(|| format!("替换事务日志 {} 失败", path.display()))?;
            }
            fs::rename(&temporary, &path)
                .with_context(|| format!("提交事务日志 {} 失败", path.display()))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn rollback(&mut self) -> Result<()> {
        if self.committed {
            return Ok(());
        }
        rollback_entries(&self.root, &self.workspace, &self.entries)?;
        self.committed = true;
        let _ = fs::remove_dir_all(&self.workspace);
        Ok(())
    }
}

impl Drop for FileTransaction {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.rollback();
        }
    }
}

fn rollback_entries(root: &Path, workspace: &Path, entries: &[JournalEntry]) -> Result<()> {
    for entry in entries.iter().rev() {
        let destination = root.join(entry.relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        if entry.existed {
            let Some(backup) = &entry.backup else {
                continue;
            };
            let backup = workspace.join(backup);
            if !backup.exists() {
                continue;
            }
            remove_path(&destination)?;
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("恢复事务父目录 {} 失败", parent.display()))?;
            }
            fs::rename(&backup, &destination).with_context(|| {
                format!(
                    "恢复事务文件 {} 到 {} 失败",
                    backup.display(),
                    destination.display()
                )
            })?;
        } else {
            remove_path(&destination)?;
        }
    }
    Ok(())
}

fn remove_path(path: &Path) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| format!("读取事务目标 {} 失败", path.display()));
        }
    };
    if metadata.is_dir() {
        fs::remove_dir_all(path)
            .with_context(|| format!("删除事务目录 {} 失败", path.display()))?;
    } else {
        fs::remove_file(path).with_context(|| format!("删除事务文件 {} 失败", path.display()))?;
    }
    Ok(())
}

fn unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::FileTransaction;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_root(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "mossbridge-transaction-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn restores_overwritten_and_created_files_on_drop() {
        let root = temporary_root("rollback");
        let existing = root.join("mods").join("example.jar");
        fs::create_dir_all(existing.parent().unwrap()).unwrap();
        fs::write(&existing, b"old").unwrap();
        let created = root.join("config").join("new.toml");
        fs::create_dir_all(created.parent().unwrap()).unwrap();

        {
            let mut transaction = FileTransaction::new(&root, "test").unwrap();
            transaction.prepare_path(&existing).unwrap();
            fs::write(&existing, b"new").unwrap();
            transaction.prepare_path(&created).unwrap();
            fs::write(&created, b"created").unwrap();
        }

        assert_eq!(fs::read(&existing).unwrap(), b"old");
        assert!(!created.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn commits_without_restoring_old_files() {
        let root = temporary_root("commit");
        let file = root.join("config").join("value.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"old").unwrap();

        let mut transaction = FileTransaction::new(&root, "test").unwrap();
        transaction.prepare_path(&file).unwrap();
        fs::write(&file, b"new").unwrap();
        transaction.commit().unwrap();

        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert!(!root.join(".mossbridge-tx").join("missing").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn preserve_backup_keeps_file_in_place_until_rollback() {
        let root = temporary_root("preserve");
        let file = root.join("launcher_profiles.json");
        fs::write(&file, b"{\"profiles\":{\"mine\":{}}}").unwrap();

        {
            let mut transaction = FileTransaction::new(&root, "test").unwrap();
            transaction.prepare_path_preserve(&file).unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"{\"profiles\":{\"mine\":{}}}");
            fs::write(&file, b"{\"profiles\":{\"installer\":{}}}").unwrap();
        }

        assert_eq!(fs::read(&file).unwrap(), b"{\"profiles\":{\"mine\":{}}}");
        let _ = fs::remove_dir_all(root);
    }
}
