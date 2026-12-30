//! zstd 解压：逐帧解压直至输入 EOF（兼容多帧拼接的 `.jsonl.zstd`）。

use std::io::Read;

/// 解压全部帧；任何损坏或非 zstd 数据都返回可读中文原因。
pub fn decode_zstd_frames(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut decoder = zstd::stream::read::Decoder::new(bytes)
        .map_err(|e| format!("zstd 解码器初始化失败：{}", e))?;
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| format!("zstd 解压失败：{}", e))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(text: &str) -> Vec<u8> {
        zstd::stream::encode_all(text.as_bytes(), 0).unwrap()
    }

    #[test]
    fn single_and_multi_frame_decode_to_same_text() {
        let plain = "第一行\n第二行\n";
        assert_eq!(decode_zstd_frames(&encode(plain)).unwrap(), plain.as_bytes());

        let mut two_frames = encode("第一行\n");
        two_frames.extend_from_slice(&encode("第二行\n"));
        assert_eq!(
            decode_zstd_frames(&two_frames).unwrap(),
            plain.as_bytes(),
            "多帧拼接应全部解出"
        );
    }

    #[test]
    fn garbage_returns_readable_error() {
        let err = decode_zstd_frames(b"not zstd at all").unwrap_err();
        assert!(err.contains("zstd"), "{}", err);
    }
}
