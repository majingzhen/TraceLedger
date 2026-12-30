//! 凭据正文只经此接口读写。只有当前应用的随机版本引用可定位到对应的凭据项。
use crate::ApiError;
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;

fn unavailable() -> ApiError {
    ApiError::new(
        "VAULT_UNAVAILABLE",
        "无法使用系统凭据库，请检查系统设置或改用仅本次使用",
    )
}

pub trait Vault: Send + Sync {
    fn put(&self, key: &str, secret: &str) -> Result<(), ApiError>;
    fn get(&self, key: &str) -> Result<Secret, ApiError>;
    fn remove(&self, key: &str) -> Result<(), ApiError>;
}

pub struct UnavailableVault;
impl Vault for UnavailableVault {
    fn put(&self, _: &str, _: &str) -> Result<(), ApiError> {
        Err(unavailable())
    }
    fn get(&self, _: &str) -> Result<Secret, ApiError> {
        Err(unavailable())
    }
    fn remove(&self, _: &str) -> Result<(), ApiError> {
        Err(unavailable())
    }
}

#[cfg(not(windows))]
pub use UnavailableVault as SystemVault;

#[cfg(windows)]
pub struct SystemVault;

#[cfg(windows)]
mod windows {
    use super::*;
    use windows_sys::Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*};
    use zeroize::Zeroize;

    fn target(key: &str) -> Vec<u16> {
        format!("TraceLedger/model/{key}")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    impl Vault for SystemVault {
        fn put(&self, key: &str, secret: &str) -> Result<(), ApiError> {
            let mut name = target(key);
            let mut blob = Zeroizing::new(secret.as_bytes().to_vec());
            let cred = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: name.as_mut_ptr(),
                CredentialBlob: blob.as_mut_ptr(),
                CredentialBlobSize: blob.len().try_into().map_err(|_| unavailable())?,
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            // SAFETY: 缓冲区在同步调用期间有效，名称以 NUL 结尾，长度是实际字节数。
            if unsafe { CredWriteW(&cred, 0) } == 0 {
                return Err(unavailable());
            }
            Ok(())
        }
        fn get(&self, key: &str) -> Result<Secret, ApiError> {
            let mut ptr = std::ptr::null_mut();
            // SAFETY: CredReadW 成功后返回的单个分配由 CredFree 回收，只按返回大小读取。
            unsafe {
                if CredReadW(target(key).as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
                    return Err(unavailable());
                }
                let item = &*ptr;
                let value = if item.CredentialBlob.is_null() || item.CredentialBlobSize == 0 {
                    Err(unavailable())
                } else {
                    let bytes = std::slice::from_raw_parts_mut(
                        item.CredentialBlob,
                        item.CredentialBlobSize as usize,
                    );
                    let parsed = std::str::from_utf8(bytes)
                        .map(|s| Secret::new(s.to_string()))
                        .map_err(|_| unavailable());
                    bytes.zeroize();
                    parsed
                };
                CredFree(ptr.cast());
                value
            }
        }
        fn remove(&self, key: &str) -> Result<(), ApiError> {
            // SAFETY: 名称缓冲区在调用期间有效，且以 NUL 结尾。
            if unsafe { CredDeleteW(target(key).as_ptr(), CRED_TYPE_GENERIC, 0) } == 0
                && std::io::Error::last_os_error().raw_os_error() != Some(ERROR_NOT_FOUND as i32)
            {
                return Err(unavailable());
            }
            Ok(())
        }
    }
}
