//! 内置文本检测器：PII、Credential、路径身份、网络、业务词表与 Custom。

pub mod business;
pub mod credential;
pub mod custom;
pub mod network;
pub mod path_identity;
pub mod pii;

use std::sync::OnceLock;

use regex::Regex;

pub use business::BusinessDetector;
pub use credential::CredentialDetector;
pub use custom::CustomDetector;
pub use network::NetworkDetector;
pub use path_identity::PathIdentityDetector;
pub use pii::PiiDetector;

/// 内置（编译期固定）正则的懒加载缓存。
pub(crate) fn cached_regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("内置正则必须合法"))
}

/// 默认检测器集合。顺序即同起点、同优先级、同长度时的确定性裁决顺序。
pub fn default_detectors() -> Vec<Box<dyn crate::detector::Detector>> {
    vec![
        Box::new(CredentialDetector),
        Box::new(PathIdentityDetector),
        Box::new(PiiDetector),
        Box::new(NetworkDetector),
        Box::new(BusinessDetector),
        Box::new(CustomDetector),
    ]
}
