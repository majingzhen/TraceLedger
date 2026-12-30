//! 服务、用途与凭据引用。配置读取与更新均不连接模型端点。
use crate::credentials::{Secret, SystemVault, Vault};
use crate::tasks::{check_local_path, lock_for_edit, save_unlocked};
use crate::{ApiError, Task};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tl_model::{destination, loopback, Protocol};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Redact,
    Analyze,
    Compose,
    Capture,
    Evaluate,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelPolicy {
    Manual,
    Local,
    #[default]
    Allowed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceEdit {
    pub service_id: Option<String>,
    pub version: u64,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    pub model: String,
    pub purposes: Vec<Purpose>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelService {
    pub service_id: String,
    pub version: u64,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    pub destination: String,
    pub model: String,
    pub purposes: Vec<Purpose>,
    #[serde(skip_deserializing)]
    pub local_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialEdit {
    pub credential_id: Option<String>,
    pub service_id: String,
    pub service_version: u64,
    pub alias: String,
    pub purposes: Vec<Purpose>,
    pub session_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CredentialRef {
    pub credential_id: String,
    pub service_id: String,
    pub service_version: u64,
    pub alias: String,
    pub purposes: Vec<Purpose>,
    pub session_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSettings {
    pub policy: ModelPolicy,
    pub services: Vec<ModelService>,
    pub credentials: Vec<CredentialRef>,
    #[serde(default)]
    pub revision: u64,
    #[serde(skip_deserializing)]
    pub pending_removals: usize,
    #[serde(default, skip_serializing)]
    retired: Vec<String>,
}

impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            policy: ModelPolicy::Manual,
            services: vec![],
            credentials: vec![],
            revision: 0,
            pending_removals: 0,
            retired: vec![],
        }
    }
}

pub(crate) fn denied() -> ApiError {
    ApiError::new(
        "MODEL_USE_DENIED",
        "当前任务策略、服务或凭据用途不允许这项操作，请检查设置或继续手工处理",
    )
}
pub(crate) fn stale() -> ApiError {
    ApiError::new(
        "PREVIEW_STALE",
        "内容、策略、凭据或模型设置已更改，请重新选择范围并预览",
    )
}
fn storage() -> ApiError {
    ApiError::new("MODEL_SETTINGS_IO", "模型设置读写失败，请检查本机目录")
}
fn invalid() -> ApiError {
    ApiError::new(
        "MODEL_SETTINGS_INVALID",
        "请核对服务名称、地址、模型和用途。远程服务需使用 HTTPS，地址中不能包含凭据或查询参数",
    )
}
fn valid_label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn valid_purposes(p: &[Purpose]) -> bool {
    !p.is_empty()
        && (!p.contains(&Purpose::Capture) || p.len() == 1)
        && p.iter().collect::<HashSet<_>>().len() == p.len()
}

impl ModelSettings {
    pub(crate) fn service(&self, id: &str, version: u64) -> Result<&ModelService, ApiError> {
        self.services
            .iter()
            .find(|s| s.service_id == id && s.version == version)
            .ok_or_else(stale)
    }
    pub fn authorize(
        &self,
        id: &str,
        version: u64,
        model: &str,
        key: Option<&str>,
        purpose: Purpose,
        task_policy: ModelPolicy,
    ) -> Result<&ModelService, ApiError> {
        let s = self.service(id, version)?;
        if s.model != model {
            return Err(stale());
        }
        let url = destination(&s.base_url, s.protocol).ok_or_else(invalid)?;
        if url.as_str() != s.destination {
            return Err(stale());
        }
        let effective = self.policy.min(task_policy);
        if !valid_purposes(&s.purposes)
            || !s.purposes.contains(&purpose)
            || effective == ModelPolicy::Manual
            || (effective == ModelPolicy::Local && !s.local_verified)
        {
            return Err(denied());
        }
        if let Some(key) = key {
            let c = self
                .credentials
                .iter()
                .find(|c| c.credential_id == key)
                .ok_or_else(stale)?;
            if c.service_id != id
                || c.service_version != version
                || !valid_purposes(&c.purposes)
                || !c.purposes.contains(&purpose)
            {
                return Err(denied());
            }
        } else if !loopback(&url) && s.protocol != Protocol::Ollama {
            return Err(denied());
        }
        Ok(s)
    }
}

// 绑定配置与接收方。手工改动配置中的地址或用途也不能让旧引用命中新服务。
fn vault_key(s: &ModelService, c: &CredentialRef) -> String {
    crate::material_review::digest(
        &serde_json::to_vec(&(&s.destination, &s.model, s.protocol, &s.purposes, c)).unwrap(),
    )
}

#[derive(Default)]
struct Runtime {
    session: HashMap<String, (CredentialRef, Secret)>,
    verified: HashMap<String, (u64, String, String, Instant)>,
}

#[derive(Clone)]
pub struct ModelStore {
    home: PathBuf,
    vault: Arc<dyn Vault>,
    runtime: Arc<Mutex<Runtime>>,
}

impl ModelStore {
    pub fn new(home: &Path) -> Self {
        Self::with_vault(home, Arc::new(SystemVault))
    }
    pub fn with_vault(home: &Path, vault: Arc<dyn Vault>) -> Self {
        Self {
            home: home.into(),
            vault,
            runtime: Arc::default(),
        }
    }
    fn lock(&self) -> Result<File, ApiError> {
        let path = self.home.join(".model-services.lock");
        check_local_path(&path)?;
        fs::create_dir_all(&self.home).map_err(|_| storage())?;
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| storage())?;
        file.lock().map_err(|_| storage())?;
        Ok(file)
    }
    fn read(&self, runtime: &Runtime) -> Result<ModelSettings, ApiError> {
        let path = self.home.join("model-services.json");
        check_local_path(&path)?;
        let mut data: ModelSettings = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| storage())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ModelSettings::default(),
            Err(_) => return Err(storage()),
        };
        if !data.retired.is_empty() {
            self.cleanup(&mut data);
        }
        data.credentials.retain(|c| !c.session_only);
        for s in &mut data.services {
            s.local_verified =
                runtime
                    .verified
                    .get(&s.service_id)
                    .is_some_and(|(v, url, model, t)| {
                        *v == s.version
                            && url == &s.destination
                            && model == &s.model
                            && t.elapsed() < Duration::from_secs(300)
                    });
        }
        for (key, (c, _)) in &runtime.session {
            if data
                .service(&c.service_id, c.service_version)
                .is_ok_and(|s| vault_key(s, c) == *key)
            {
                data.credentials.push(c.clone());
            }
        }
        data.credentials.sort_by(|a, b| a.alias.cmp(&b.alias));
        Ok(data)
    }
    fn persist(&self, data: &mut ModelSettings) -> Result<(), ApiError> {
        data.revision = data.revision.checked_add(1).ok_or_else(storage)?;
        self.write_config(data)?;
        self.cleanup(data);
        Ok(())
    }
    // 先随新配置原子地撤销引用，系统库恢复后幂等地清理。只有摘要写入重试队列。
    fn cleanup(&self, data: &mut ModelSettings) {
        let count = data.retired.len();
        data.retired.retain(|key| {
            key.len() != 64
                || !key.bytes().all(|b| b.is_ascii_hexdigit())
                || self.vault.remove(key).is_err()
        });
        data.pending_removals = data.retired.len();
        if data.pending_removals != count {
            // 写回失败时磁盘仍有原队列，下次读取会重试。
            let _ = self.write_config(data);
        }
    }
    fn write_config(&self, data: &ModelSettings) -> Result<(), ApiError> {
        let mut disk = data.clone();
        disk.credentials.retain(|c| !c.session_only);
        for s in &mut disk.services {
            s.local_verified = false;
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.home).map_err(|_| storage())?;
        let mut value = serde_json::to_value(&disk).map_err(|_| storage())?;
        value["retired"] = serde_json::json!(disk.retired);
        serde_json::to_writer_pretty(&mut temp, &value).map_err(|_| storage())?;
        temp.as_file().sync_all().map_err(|_| storage())?;
        temp.persist(self.home.join("model-services.json"))
            .map_err(|_| storage())?;
        Ok(())
    }
    pub fn list_model_services(&self) -> Result<ModelSettings, ApiError> {
        let _guard = self.lock()?;
        let runtime = self.runtime.lock().map_err(|_| storage())?;
        self.read(&runtime)
    }
    /// 在同一配置版本上复核策略和引用，并在提交作业前按需读取凭据。
    pub(crate) fn with_settings<T>(
        &self,
        f: impl FnOnce(
            &ModelSettings,
            &dyn Fn(&ModelService, &str) -> Result<Secret, ApiError>,
        ) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let _guard = self.lock()?;
        let runtime = self.runtime.lock().map_err(|_| storage())?;
        let settings = self.read(&runtime)?;
        let resolve = |service: &ModelService, id: &str| {
            let c = settings
                .credentials
                .iter()
                .find(|c| {
                    c.credential_id == id
                        && c.service_id == service.service_id
                        && c.service_version == service.version
                })
                .ok_or_else(stale)?;
            let key = vault_key(service, c);
            if c.session_only {
                runtime
                    .session
                    .get(&key)
                    .map(|(_, key)| key.clone())
                    .ok_or_else(stale)
            } else {
                self.vault.get(&key)
            }
        };
        f(&settings, &resolve)
    }
    pub fn set_model_policy(&self, policy: ModelPolicy) -> Result<ModelSettings, ApiError> {
        let _guard = self.lock()?;
        let runtime = self.runtime.lock().map_err(|_| storage())?;
        let mut data = self.read(&runtime)?;
        data.policy = policy;
        self.persist(&mut data)?;
        Ok(data)
    }
    pub(crate) fn record_verification(
        &self,
        service: &ModelService,
        verified: bool,
    ) -> Result<ModelSettings, ApiError> {
        let _guard = self.lock()?;
        let mut runtime = self.runtime.lock().map_err(|_| storage())?;
        let settings = self.read(&runtime)?;
        let current = settings.service(&service.service_id, service.version)?;
        if current.destination != service.destination || current.model != service.model {
            return Err(stale());
        }
        runtime.verified.remove(&service.service_id);
        if verified {
            runtime.verified.insert(
                service.service_id.clone(),
                (
                    service.version,
                    service.destination.clone(),
                    service.model.clone(),
                    Instant::now(),
                ),
            );
        }
        self.read(&runtime)
    }
    pub fn save_model_service(&self, edit: ServiceEdit) -> Result<ModelSettings, ApiError> {
        let dest = destination(&edit.base_url, edit.protocol).ok_or_else(invalid)?;
        if !valid_label(&edit.name) || !valid_label(&edit.model) || !valid_purposes(&edit.purposes)
        {
            return Err(invalid());
        }
        let _guard = self.lock()?;
        let mut runtime = self.runtime.lock().map_err(|_| storage())?;
        let mut data = self.read(&runtime)?;
        let old = match edit.service_id {
            Some(ref id) => Some(data.service(id, edit.version)?.clone()),
            None if edit.version == 0 => None,
            None => return Err(stale()),
        };
        let id = edit
            .service_id
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let replaced: Vec<_> = data
            .credentials
            .iter()
            .filter(|c| c.service_id == id)
            .cloned()
            .collect();
        data.services.retain(|s| s.service_id != id);
        data.credentials.retain(|c| c.service_id != id);
        data.services.push(ModelService {
            service_id: id.clone(),
            version: edit.version.checked_add(1).ok_or_else(invalid)?,
            name: edit.name,
            protocol: edit.protocol,
            base_url: edit.base_url,
            destination: dest.to_string(),
            model: edit.model,
            purposes: edit.purposes,
            local_verified: false,
        });
        self.revoke(&mut data, &mut runtime, old.as_ref(), &replaced)?;
        runtime.verified.remove(&id);
        Ok(data)
    }
    fn revoke(
        &self,
        data: &mut ModelSettings,
        runtime: &mut Runtime,
        old: Option<&ModelService>,
        credentials: &[CredentialRef],
    ) -> Result<(), ApiError> {
        let Some(service) = old else {
            return self.persist(data);
        };
        data.retired.extend(
            credentials
                .iter()
                .filter(|c| !c.session_only)
                .map(|c| vault_key(service, c)),
        );
        self.persist(data)?;
        for c in credentials.iter().filter(|c| c.session_only) {
            runtime.session.remove(&vault_key(service, c));
        }
        Ok(())
    }
    pub fn store_credential(
        &self,
        edit: CredentialEdit,
        key: String,
    ) -> Result<ModelSettings, ApiError> {
        let key = Secret::new(key);
        if !valid_label(&edit.alias)
            || key.is_empty()
            || key.len() > 2560
            || !key.bytes().all(|b| b.is_ascii_graphic())
            || edit.alias.contains(key.as_str())
        {
            return Err(ApiError::new("CREDENTIAL_INVALID", "请检查别名和凭据格式"));
        }
        let _guard = self.lock()?;
        let mut runtime = self.runtime.lock().map_err(|_| storage())?;
        let mut data = self.read(&runtime)?;
        let s = data
            .service(&edit.service_id, edit.service_version)?
            .clone();
        if !valid_purposes(&edit.purposes) || edit.purposes.iter().any(|p| !s.purposes.contains(p))
        {
            return Err(denied());
        }
        let old = if let Some(id) = edit.credential_id {
            let pos = data
                .credentials
                .iter()
                .position(|c| c.credential_id == id && c.service_id == s.service_id)
                .ok_or_else(stale)?;
            Some(data.credentials.remove(pos))
        } else {
            None
        };
        let c = CredentialRef {
            credential_id: Uuid::new_v4().to_string(),
            service_id: edit.service_id,
            service_version: s.version,
            alias: edit.alias,
            purposes: edit.purposes,
            session_only: edit.session_only,
        };
        let target = vault_key(&s, &c);
        if !c.session_only {
            self.vault.put(&target, &key)?;
        }
        data.credentials.push(c.clone());
        if let Err(e) = self.revoke(&mut data, &mut runtime, Some(&s), old.as_slice()) {
            if !c.session_only {
                let _ = self.vault.remove(&target);
            }
            return Err(e);
        }
        if c.session_only {
            runtime.session.insert(target, (c, key));
        }
        Ok(data)
    }
    pub fn delete_credential(&self, id: &str) -> Result<ModelSettings, ApiError> {
        let _guard = self.lock()?;
        let mut runtime = self.runtime.lock().map_err(|_| storage())?;
        let mut data = self.read(&runtime)?;
        let pos = data
            .credentials
            .iter()
            .position(|c| c.credential_id == id)
            .ok_or_else(stale)?;
        let c = data.credentials.remove(pos);
        let service = data.service(&c.service_id, c.service_version)?.clone();
        self.revoke(&mut data, &mut runtime, Some(&service), &[c])?;
        Ok(data)
    }
}

pub fn set_task_policy(
    home: &Path,
    id: &str,
    revision: u64,
    policy: ModelPolicy,
    manual_fields: Vec<String>,
) -> Result<Task, ApiError> {
    if manual_fields.iter().any(|f| {
        !matches!(
            f.as_str(),
            "title" | "instruction" | "approach" | "answer_text"
        )
    }) {
        return Err(denied());
    }
    let (_guard, mut task) = lock_for_edit(home, id, revision)?;
    task.model_policy = policy;
    task.manual_fields = manual_fields;
    save_unlocked(home, &mut task)?;
    Ok(task)
}
