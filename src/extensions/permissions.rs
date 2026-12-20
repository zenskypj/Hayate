//! Permission disclosure for verified extension installation. Optional grants
//! are displayed separately and are never silently added to the required set.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub required: BTreeSet<String>,
    pub optional: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstallRequest {
    pub name: String,
    pub version: String,
    pub permissions: Permissions,
    pub updating: bool,
    pub increased: bool,
    pub confirmation_required: bool,
}

impl Permissions {
    pub fn from_manifest(manifest: &Value) -> Self {
        let mut result = Self::default();
        for key in ["permissions", "host_permissions"] {
            add(&mut result.required, &manifest[key]);
        }
        for key in ["optional_permissions", "optional_host_permissions"] {
            add(&mut result.optional, &manifest[key]);
        }
        if let Some(scripts) = manifest["content_scripts"].as_array() {
            for script in scripts {
                add(&mut result.required, &script["matches"]);
            }
        }
        result
            .optional
            .retain(|permission| !result.required.contains(permission));
        result
    }

    /// Conservative comparison: a new spelling of a host pattern requires
    /// consent even when it happens to be narrower than a previous pattern.
    pub fn increases(&self, previous: &Self) -> bool {
        !self.required.is_subset(&previous.required)
    }

    pub fn powerful(&self) -> bool {
        self.required.iter().any(|permission| {
            matches!(
                permission.as_str(),
                "<all_urls>"
                    | "*://*/*"
                    | "http://*/*"
                    | "https://*/*"
                    | "webRequest"
                    | "webRequestBlocking"
                    | "declarativeNetRequest"
                    | "declarativeNetRequestWithHostAccess"
                    | "debugger"
                    | "nativeMessaging"
            )
        })
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = self
            .required
            .iter()
            .map(|value| describe(value))
            .collect::<Vec<_>>();
        if lines.is_empty() {
            lines.push(
                crate::ui!(
                    "追加の権限は要求しません。",
                    "No additional permissions requested."
                )
                .into(),
            );
        }
        for value in &self.optional {
            lines.push(crate::ui_format!(
                "任意の権限（今回は許可しません）: {}",
                "Optional permissions (not granted now): {}",
                describe(value)
            ));
        }
        lines
    }
}

fn add(target: &mut BTreeSet<String>, values: &Value) {
    if let Some(values) = values.as_array() {
        target.extend(values.iter().filter_map(Value::as_str).map(str::to_owned));
    }
}

fn describe(value: &str) -> String {
    match value {
        "<all_urls>" | "*://*/*" => crate::ui!(
            "すべてのサイトのデータの読み取りと変更",
            "Read and change data on all sites"
        )
        .into(),
        "storage" => crate::ui!(
            "拡張機能のローカルストレージの利用",
            "Use local extension storage"
        )
        .into(),
        "declarativeNetRequest" | "declarativeNetRequestWithHostAccess" => crate::ui!(
            "ネットワーク要求のブロックと変更（対応するルールのみ）",
            "Block and modify network requests (supported rules only)"
        )
        .into(),
        "webRequest" | "webRequestBlocking" => crate::ui!(
            "ネットワーク要求の検査とブロック（対応するイベントのみ）",
            "Inspect and block network requests (supported events only)"
        )
        .into(),
        _ if value.contains("://") => {
            crate::ui_format!(
                "サイトのデータへのアクセス: {}",
                "Access site data: {}",
                display_label(value)
            )
        }
        _ => crate::ui_format!(
            "要求された API: {}（未対応の操作は利用できません）",
            "Requested API: {} (unsupported operations are unavailable)",
            display_label(value)
        ),
    }
}

// A store manifest is untrusted text. Render controls visibly so CLI escape
// sequences or forged line breaks cannot hide the actual permission list.
fn display_label(value: &str) -> String {
    value
        .chars()
        .flat_map(|ch| {
            if ch.is_control() {
                ch.escape_default().collect::<Vec<_>>()
            } else {
                vec![ch]
            }
        })
        .collect()
}

impl InstallRequest {
    pub fn disclosure(&self) -> String {
        let mut text = format!(
            "{} {}\n\n{}",
            display_label(&self.name),
            display_label(&self.version),
            self.permissions.lines().join("\n")
        );
        if self.increased {
            text.push_str(crate::ui!("\n\n以前のバージョンより権限が増えています。更新後は無効になり、拡張機能の管理から有効にできます。", "\n\nThis update requests more permissions. The extension will be disabled until you enable it in Manage extensions."));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn disclosures_distinguish_broad_narrow_and_optional_permissions() {
        let broad = Permissions::from_manifest(&json!({
            "permissions": ["storage", "<all_urls>", "webRequest"],
            "optional_permissions": ["downloads", "storage"]
        }));
        assert!(broad.powerful());
        assert_eq!(broad.optional, BTreeSet::from(["downloads".into()]));
        let narrow = Permissions::from_manifest(&json!({
            "host_permissions": ["https://example.test/*"],
            "content_scripts": [{"matches": ["https://example.test/*"]}]
        }));
        assert!(!narrow.powerful());
        assert_eq!(narrow.required.len(), 1);
        assert!(broad.increases(&narrow));
        assert!(!broad.increases(&broad));
        let empty = Permissions::from_manifest(&json!({}));
        assert!(!empty.powerful());
        assert!(!empty.increases(&broad));
        assert_eq!(empty.lines(), ["追加の権限は要求しません。"]);
        let request = InstallRequest {
            name: "Untrusted\u{1b}[2J\nName".into(),
            version: "1".into(),
            permissions: Permissions::from_manifest(
                &json!({"permissions": ["declarativeNetRequest"]}),
            ),
            updating: false,
            increased: false,
            confirmation_required: true,
        };
        assert!(request.permissions.powerful());
        let disclosure = request.disclosure();
        assert!(!disclosure.contains('\u{1b}'));
        assert!(disclosure.starts_with("Untrusted\\u{1b}[2J\\nName 1"));
    }
}
