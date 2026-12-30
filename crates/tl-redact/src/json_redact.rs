//! JSON 递归脱敏：仅处理字符串叶子，对象键名不改；路径键只走路径规则。

use serde_json::Value;

use crate::detector::DetectCtx;
use crate::engine::{redact_path_like, redact_text, Hit, RedactedText};
use crate::session_map::SessionMap;

/// 路径键集合（大小写不敏感匹配键名）。
pub const PATH_KEYS: [&str; 10] = [
    "path",
    "file_path",
    "filepath",
    "cwd",
    "root",
    "dir",
    "directory",
    "workspace",
    "target_file",
    "notebook_path",
];

/// 键名是否属于路径键（忽略 ASCII 大小写）。
pub fn is_path_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    PATH_KEYS.contains(&lower.as_str())
}

/// 递归脱敏 `Value`：对象 / 数组递归；对象键名不改；字符串叶子按所在键处理
/// （路径键只走 path_identity + business + custom；其余走完整 `redact_text`）；
/// 数字 / 布尔 / null 原样保留。
pub fn redact_json_value(value: &mut Value, ctx: &DetectCtx, map: &mut SessionMap) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    redact_value_inner(value, None, ctx, map, &mut hits);
    hits
}

fn append_hits(acc: &mut Vec<Hit>, incoming: Vec<Hit>) {
    for hit in incoming {
        if let Some(existing) = acc
            .iter_mut()
            .find(|h| h.rule_id == hit.rule_id && h.placeholder == hit.placeholder)
        {
            existing.count += hit.count;
        } else {
            acc.push(hit);
        }
    }
}

fn redact_value_inner(
    value: &mut Value,
    key: Option<&str>,
    ctx: &DetectCtx,
    map: &mut SessionMap,
    hits: &mut Vec<Hit>,
) {
    match value {
        Value::String(s) => {
            let is_path = key.map(is_path_key).unwrap_or(false);
            let redacted = if is_path {
                redact_path_like(s, ctx, map)
            } else {
                redact_text(s, ctx, map)
            };
            if redacted.text != *s {
                *s = redacted.text;
            }
            append_hits(hits, redacted.hits);
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                redact_value_inner(item, None, ctx, map, hits);
            }
        }
        Value::Object(obj) => {
            for (k, v) in obj.iter_mut() {
                let key_name = k.clone();
                redact_value_inner(v, Some(key_name.as_str()), ctx, map, hits);
            }
        }
        _ => {}
    }
}

/// `redact_path_like` 的别名（供 JSON 路径键使用，同时返回命中记录）。
pub fn redact_json_path_string(
    text: &str,
    ctx: &DetectCtx,
    map: &mut SessionMap,
) -> RedactedText {
    redact_path_like(text, ctx, map)
}

/// 对原始 JSON 文本脱敏：可解析则递归脱敏后输出紧凑 JSON（保留对象键顺序）；
/// 解析失败按普通文本 `redact_text` 处理。
pub fn redact_json_text(raw: &str, ctx: &DetectCtx, map: &mut SessionMap) -> String {
    redact_json_text_with_hits(raw, ctx, map).text
}

/// 同 `redact_json_text`，同时返回命中记录。
pub fn redact_json_text_with_hits(raw: &str, ctx: &DetectCtx, map: &mut SessionMap) -> RedactedText {
    match serde_json::from_str::<Value>(raw) {
        Ok(mut value) => {
            let hits = redact_json_value(&mut value, ctx, map);
            let text = serde_json::to_string(&value).unwrap_or_else(|_| value.to_string());
            RedactedText { text, hits }
        }
        Err(_) => redact_text(raw, ctx, map),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::Lexicon;
    use crate::ruleset::RuleSet;
    use serde_json::json;
    use tl_ir::Profile;

    fn builtin() -> (RuleSet, Lexicon) {
        (RuleSet::builtin().unwrap(), Lexicon::builtin().unwrap())
    }

    #[test]
    fn nested_structures_and_path_keys() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let mut value = json!({
            "password": "sk-aaaaaaaaaaaaaaaaaaaa",
            "nested": {
                "list": [1, true, null, "联系 13812345678"],
                "file_path": "C:\\Users\\Alex\\proj\\星海银行\\a.java",
                "cwd": "/Users/alex/星海银行",
                "note": "路径 /Users/alex/x 的手机 13812345678",
                "workspace": "手机 13812345678 不应按 PII 脱敏"
            }
        });
        let hits = redact_json_value(&mut value, &ctx, &mut map);
        assert_eq!(value["password"], "[SECRET_1]");
        assert_eq!(value["nested"]["list"][3], "联系 [PHONE_1]");
        // 数字 / 布尔 / null 原样
        assert_eq!(value["nested"]["list"][0], json!(1));
        assert_eq!(value["nested"]["list"][1], json!(true));
        assert_eq!(value["nested"]["list"][2], Value::Null);
        // 路径键只走路径规则
        assert_eq!(
            value["nested"]["file_path"],
            "C:\\Users\\[USER_HOME]\\proj\\[CLIENT_1]\\a.java"
        );
        assert_eq!(value["nested"]["cwd"], "/Users/[USER_HOME]/[CLIENT_1]");
        assert_eq!(
            value["nested"]["note"],
            "路径 /Users/[USER_HOME]/x 的手机 [PHONE_1]"
        );
        // 路径键中的手机号样字符串不命中
        assert_eq!(value["nested"]["workspace"], "手机 13812345678 不应按 PII 脱敏");
        // 键名保持不变
        let obj = value.as_object().unwrap();
        assert!(obj.contains_key("password"));
        assert!(value["nested"].as_object().unwrap().contains_key("file_path"));
        // hits 里包含 secret / phone / path / business
        let cats: Vec<&str> = hits.iter().map(|h| h.category.as_str()).collect();
        assert!(cats.contains(&"credential"));
        assert!(cats.contains(&"pii"));
        assert!(cats.contains(&"path_identity"));
        assert!(cats.contains(&"business"));
    }

    #[test]
    fn numeric_phone_leaf_is_kept_as_known_limitation() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let mut value = json!({"phone": 13812345678i64, "text": "13812345678"});
        let _ = redact_json_value(&mut value, &ctx, &mut map);
        assert_eq!(value["phone"], json!(13812345678i64));
        assert_eq!(value["text"], "[PHONE_1]");
    }

    #[test]
    fn shared_map_across_array_and_calls() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let mut value = json!(["13812345678", "13900001111", "13812345678"]);
        let _ = redact_json_value(&mut value, &ctx, &mut map);
        assert_eq!(value, json!(["[PHONE_1]", "[PHONE_2]", "[PHONE_1]"]));
        // 同一 map 跨调用复用旧序号
        let mut other = json!({"cwd": "/Users/alex/x", "t": "13900001111"});
        let _ = redact_json_value(&mut other, &ctx, &mut map);
        assert_eq!(other["t"], "[PHONE_2]");
        assert_eq!(other["cwd"], "/Users/[USER_HOME]/x");
    }

    #[test]
    fn redact_json_text_compact_valid_and_preserves_key_order() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let raw = r#"{ "z": "13812345678", "a": { "filePath": "/Users/alex/x", "y": 1 } }"#;
        let out = redact_json_text(raw, &ctx, &mut SessionMap::new());
        let parsed: Value = serde_json::from_str(&out).expect("输出应可被重新解析");
        assert_eq!(parsed["z"], "[PHONE_1]");
        assert_eq!(parsed["a"]["filePath"], "/Users/[USER_HOME]/x");
        assert_eq!(parsed["a"]["y"], json!(1));
        // 紧凑 + 键顺序保留（z 在 a 前）
        assert!(out.starts_with(r#"{"z":"[PHONE_1]","a":{"#));
        assert!(!out.contains('\n'));
    }

    #[test]
    fn invalid_json_falls_back_to_text_rules() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let raw = r#"{"broken": 12345 手机 13812345678 星海银行"#;
        let out = redact_json_text(raw, &ctx, &mut SessionMap::new());
        assert_eq!(out, r#"{"broken": 12345 手机 [PHONE_1] [CLIENT_1]"#);
    }

    #[test]
    fn internal_profile_keeps_business_words_in_json() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Internal);
        let mut value = json!({"path": "/Users/alex/星海银行/文件", "text": "13812345678 星海银行"});
        let _ = redact_json_value(&mut value, &ctx, &mut SessionMap::new());
        assert_eq!(value["path"], "/Users/[USER_HOME]/星海银行/文件");
        assert_eq!(value["text"], "[PHONE_1] 星海银行");
    }
}
