//! SessionMap：单次导出任务内的 `(placeholder_type, raw) -> 占位符` 稳定映射。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use crate::span::PlaceholderType;
use crate::util::sha256_hex;

/// 单次导出任务内共享；跨任务不共享，新建后计数从 1 重新开始。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionMap {
    // 工作任务会把此表保存在本机。按类别和摘要分配序号，表中不复制敏感原文。
    assigned: HashMap<PlaceholderType, HashMap<String, usize>>,
}

impl SessionMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// 取（或分配）`raw` 对应的占位符。
    ///
    /// - 同一 `(type, raw)` 永远得到同一占位符；
    /// - 不同 placeholder_type 独立计数；
    /// - `USER_HOME` 恒为 `[USER_HOME]`，不编号；
    /// - `NONE`（纯剥离规则）返回空串。
    pub fn placeholder(&mut self, placeholder_type: PlaceholderType, raw: &str) -> String {
        match placeholder_type {
            PlaceholderType::None => return String::new(),
            PlaceholderType::UserHome => return "[USER_HOME]".to_string(),
            _ => {}
        }
        let aliases = self.assigned.entry(placeholder_type).or_default();
        let next = aliases.len() + 1;
        let number = aliases.entry(sha256_hex(raw.as_bytes())).or_insert(next);
        format!("[{}_{number}]", placeholder_type.token())
    }

    /// 已分配的条目数（测试与调试用）。
    pub fn len(&self) -> usize {
        self.assigned.values().map(HashMap::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.assigned.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_raw_reuses_placeholder_and_counters_are_independent() {
        let mut map = SessionMap::new();
        assert_eq!(map.placeholder(PlaceholderType::Phone, "13812345678"), "[PHONE_1]");
        assert_eq!(map.placeholder(PlaceholderType::Phone, "13812345678"), "[PHONE_1]");
        assert_eq!(map.placeholder(PlaceholderType::Phone, "13900001111"), "[PHONE_2]");
        assert_eq!(map.placeholder(PlaceholderType::Email, "alice@example.com"), "[EMAIL_1]");
        assert_eq!(map.placeholder(PlaceholderType::Phone, "13812345678"), "[PHONE_1]");
        assert_eq!(map.placeholder(PlaceholderType::UserHome, "alex"), "[USER_HOME]");
        assert_eq!(map.placeholder(PlaceholderType::UserHome, "bob"), "[USER_HOME]");
        assert_eq!(map.placeholder(PlaceholderType::None, "https://x"), "");
    }

    #[test]
    fn new_map_resets_counters() {
        let mut first = SessionMap::new();
        first.placeholder(PlaceholderType::Phone, "13812345678");
        let mut second = SessionMap::new();
        assert_eq!(second.placeholder(PlaceholderType::Phone, "13900001111"), "[PHONE_1]");
    }

    #[test]
    fn biz_types_share_counter_for_project_and_internal_only_by_type() {
        let mut map = SessionMap::new();
        // PROJECT 与 INTERNAL 都映射到 BIZ，共用序号；CLIENT 独立。
        assert_eq!(map.placeholder(PlaceholderType::Biz, "Project Aurora"), "[BIZ_1]");
        assert_eq!(map.placeholder(PlaceholderType::Biz, "灵图内部"), "[BIZ_2]");
        assert_eq!(map.placeholder(PlaceholderType::Client, "星海银行"), "[CLIENT_1]");
        assert_eq!(map.placeholder(PlaceholderType::Emp, "EMP-12345"), "[EMP_1]");
        assert_eq!(map.placeholder(PlaceholderType::Biz, "青禾计划"), "[BIZ_3]");
    }
}
