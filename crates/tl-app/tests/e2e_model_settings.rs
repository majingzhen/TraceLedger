use std::{fs, sync::Arc};
use tempfile::tempdir;
use tl_app::{
    credentials::UnavailableVault,
    model_settings::{CredentialEdit, ModelPolicy, ModelStore, Purpose, ServiceEdit},
    SettingsStore,
};
use tl_model::Protocol;

fn service() -> ServiceEdit {
    ServiceEdit {
        service_id: None,
        version: 0,
        name: "合成服务".into(),
        protocol: Protocol::Openai,
        base_url: "https://model.example.com/v1/".into(),
        model: "demo-1".into(),
        purposes: vec![Purpose::Redact, Purpose::Analyze],
    }
}

#[test]
fn old_config_session_keys_rotation_scope_and_no_plaintext_on_disk() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    fs::write(home.join("config.json"), r#"{"theme":"dark"}"#).unwrap();
    assert!(!SettingsStore::open_at(home).recovered());
    let store = ModelStore::new(home);
    assert_eq!(
        store.list_model_services().unwrap().policy,
        ModelPolicy::Manual
    );
    let s = store.save_model_service(service()).unwrap().services[0].clone();
    assert_eq!(
        s.destination,
        "https://model.example.com/v1/chat/completions"
    );
    store.set_model_policy(ModelPolicy::Allowed).unwrap();
    let mut cred = CredentialEdit {
        credential_id: None,
        alias: "测试A".into(),
        service_id: s.service_id.clone(),
        service_version: s.version,
        purposes: vec![Purpose::Redact],
        session_only: true,
    };
    let key = "temporary-test-credential-001";
    let first = store
        .store_credential(cred.clone(), key.into())
        .unwrap()
        .credentials[0]
        .clone();
    cred.alias = "测试B".into();
    let both = store
        .store_credential(cred.clone(), "temporary-test-credential-002".into())
        .unwrap();
    assert_eq!(both.credentials.len(), 2);
    assert!(ModelStore::new(home)
        .list_model_services()
        .unwrap()
        .credentials
        .is_empty());
    assert_ne!(
        both.credentials[0].credential_id,
        both.credentials[1].credential_id
    );
    assert!(!serde_json::to_string(&both).unwrap().contains(key));
    cred.credential_id = Some(first.credential_id.clone());
    cred.alias = "替换".into();
    let updated = store
        .store_credential(cred, "temporary-test-credential-003".into())
        .unwrap();
    assert!(updated
        .credentials
        .iter()
        .all(|c| c.credential_id != first.credential_id));
    assert!(store.delete_credential(&first.credential_id).is_err());
    assert_eq!(
        store
            .delete_credential(&updated.credentials[1].credential_id)
            .unwrap()
            .credentials
            .len(),
        1
    );
    let mut edit = service();
    edit.version = s.version;
    edit.service_id = Some(s.service_id.clone());
    edit.base_url = "https://different.example.com/v1".into();
    let changed = store.save_model_service(edit.clone()).unwrap();
    assert!(changed.credentials.is_empty());
    assert!(store.save_model_service(edit).is_err());
    let restarted = ModelStore::new(home).list_model_services().unwrap();
    assert!(restarted.credentials.is_empty());
    assert_eq!(restarted.services[0].version, 2);
    for entry in fs::read_dir(home)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
    {
        assert!(!fs::read_to_string(entry.path())
            .unwrap()
            .contains("temporary-test-credential"));
    }
}

#[test]
fn unavailable_vault_fails_closed_and_capture_cannot_be_reused() {
    let tmp = tempdir().unwrap();
    let store = ModelStore::with_vault(tmp.path(), Arc::new(UnavailableVault));
    let mut edit = service();
    edit.purposes = vec![Purpose::Capture, Purpose::Evaluate];
    assert!(store.save_model_service(edit.clone()).is_err());
    edit.purposes = vec![Purpose::Capture];
    let s = store.save_model_service(edit).unwrap().services.remove(0);
    let mut cred = CredentialEdit {
        credential_id: None,
        service_id: s.service_id.clone(),
        service_version: 1,
        alias: "甲方".into(),
        purposes: vec![Purpose::Capture],
        session_only: false,
    };
    let e = store
        .store_credential(cred.clone(), "demo-vault-test".into())
        .unwrap_err();
    assert_eq!(e.code, "VAULT_UNAVAILABLE");
    assert!(!e.message.contains("demo-vault-test"));
    assert!(store.list_model_services().unwrap().credentials.is_empty());
    cred.session_only = true;
    store.set_model_policy(ModelPolicy::Allowed).unwrap();
    let state = store
        .store_credential(cred.clone(), "demo-capture-only".into())
        .unwrap();
    let other = store
        .save_model_service(ServiceEdit {
            purposes: vec![Purpose::Redact, Purpose::Evaluate],
            ..service()
        })
        .unwrap()
        .services
        .pop()
        .unwrap();
    let both = store
        .store_credential(
            CredentialEdit {
                service_id: other.service_id.clone(),
                alias: "自用".into(),
                purposes: other.purposes.clone(),
                ..cred.clone()
            },
            "demo-private".into(),
        )
        .unwrap();
    let own = both.credentials.iter().find(|c| c.alias == "自用").unwrap();
    for purpose in [Purpose::Redact, Purpose::Evaluate] {
        assert!(both
            .authorize(
                &other.service_id,
                1,
                &other.model,
                Some(&own.credential_id),
                purpose,
                ModelPolicy::Allowed
            )
            .is_ok());
        assert!(both
            .authorize(
                &other.service_id,
                1,
                &other.model,
                Some(&state.credentials[0].credential_id),
                purpose,
                ModelPolicy::Allowed
            )
            .is_err());
        cred.purposes = vec![purpose];
        assert_eq!(
            store
                .store_credential(cred.clone(), "demo-denied".into())
                .unwrap_err()
                .code,
            "MODEL_USE_DENIED"
        );
        assert!(state
            .authorize(
                &s.service_id,
                1,
                &s.model,
                Some(&state.credentials[0].credential_id),
                purpose,
                ModelPolicy::Allowed
            )
            .is_err());
    }
}

#[test]
fn rejects_insecure_remote_and_embedded_authentication() {
    let tmp = tempdir().unwrap();
    let store = ModelStore::new(tmp.path());
    for url in [
        "http://model.example.com",
        "https://user:pw@example.com/v1",
        "https://model.example.com/?key=test",
        "https://example.com/#a",
        "file:///etc",
    ] {
        let mut edit = service();
        edit.base_url = url.into();
        assert!(store.save_model_service(edit).is_err());
    }
}

#[derive(Default)]
struct TestVault {
    active: std::sync::Mutex<std::collections::HashSet<String>>,
    offline: std::sync::atomic::AtomicBool,
}
impl tl_app::credentials::Vault for TestVault {
    fn put(&self, key: &str, _: &str) -> Result<(), tl_app::ApiError> {
        self.active.lock().unwrap().insert(key.into());
        Ok(())
    }
    fn get(&self, _: &str) -> Result<tl_app::credentials::Secret, tl_app::ApiError> {
        unreachable!()
    }
    fn remove(&self, key: &str) -> Result<(), tl_app::ApiError> {
        if self.offline.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(tl_app::ApiError::new("VAULT_UNAVAILABLE", "测试离线"));
        }
        self.active.lock().unwrap().remove(key);
        Ok(())
    }
}

#[test]
fn failed_removal_is_retried_after_restart_without_reactivating_old_keys() {
    use std::sync::atomic::Ordering::SeqCst;
    let tmp = tempdir().unwrap();
    let vault = Arc::new(TestVault::default());
    let store = ModelStore::with_vault(tmp.path(), vault.clone());
    let s = store
        .save_model_service(service())
        .unwrap()
        .services
        .remove(0);
    let mut edit = CredentialEdit {
        credential_id: None,
        service_id: s.service_id.clone(),
        service_version: 1,
        alias: "测试".into(),
        purposes: vec![Purpose::Redact],
        session_only: false,
    };
    let first = store
        .store_credential(edit.clone(), "test-first".into())
        .unwrap()
        .credentials
        .remove(0);
    vault.offline.store(true, SeqCst);
    edit.credential_id = Some(first.credential_id);
    let second = store
        .store_credential(edit.clone(), "test-second".into())
        .unwrap()
        .credentials
        .remove(0);
    assert!(store
        .delete_credential(&second.credential_id)
        .unwrap()
        .credentials
        .is_empty());
    edit.credential_id = None;
    store.store_credential(edit, "test-third".into()).unwrap();
    let state = store
        .save_model_service(ServiceEdit {
            service_id: Some(s.service_id),
            version: 1,
            ..service()
        })
        .unwrap();
    assert!(state.credentials.is_empty());
    assert_eq!(state.pending_removals, 3);
    vault.offline.store(false, SeqCst);
    let reopened = ModelStore::with_vault(tmp.path(), vault.clone())
        .list_model_services()
        .unwrap();
    assert_eq!(reopened.pending_removals, 0);
    assert!(vault.active.lock().unwrap().is_empty());
}

#[cfg(windows)]
#[test]
#[ignore = "显式运行，使用独立随机名称验证 Windows 凭据库"]
fn temporary_windows_vault_round_trip() {
    use tl_app::credentials::{SystemVault, Vault};
    let id = uuid::Uuid::new_v4().to_string();
    let key = format!("synthetic-{}", uuid::Uuid::new_v4());
    SystemVault.put(&id, &key).unwrap();
    let read = SystemVault.get(&id);
    SystemVault.remove(&id).unwrap();
    assert!(read.is_ok_and(|value| value.as_str() == key));
    assert!(SystemVault.get(&id).is_err());
}
