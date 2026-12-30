//! 内部工具：sha256、原子写、占位符形态判定。

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use regex::Regex;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// 计算字节内容的 sha256（64 位小写十六进制）。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest.iter() {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

/// 流式计算文件 sha256，同时返回文件字节数。
pub fn sha256_file(path: &Path) -> io::Result<(String, u64)> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest.iter() {
        out.push_str(&format!("{:02x}", b));
    }
    Ok((out, total))
}

/// 原子写：同目录临时文件 → fsync → rename 覆盖。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        fs::create_dir_all(dir)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "路径缺少文件名"))?;
    let tmp = match parent {
        Some(dir) => dir.join(format!(".{}.tmp", file_name)),
        None => Path::new(&format!(".{}.tmp", file_name)).to_path_buf(),
    };
    let write_result = (|| -> io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// 判断字符串是否已经是占位符形态（用于幂等保护）。
pub fn is_placeholder(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^\[(PHONE|EMAIL|ID|BANK|SECRET|IP|USER_HOME|CLIENT|EMP|BIZ|CUSTOM)(_[0-9]+)?\]$")
            .expect("占位符正则合法")
    });
    re.is_match(s) || s == "[REDACTED_SECRET_FILE]"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn placeholder_shape() {
        assert!(is_placeholder("[PHONE_1]"));
        assert!(is_placeholder("[USER_HOME]"));
        assert!(is_placeholder("[REDACTED_SECRET_FILE]"));
        assert!(!is_placeholder("[hello]"));
        assert!(!is_placeholder("PHONE_1"));
        assert!(!is_placeholder("[PHONE_x]"));
    }
}
