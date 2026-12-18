//! 隔离于测试版数据目录的外部 AI 个性设定提案读写。
//!
//! 严格仅访问 `nsh_core::element::data_dir()`（测试版独立数据根），绝不读写正式版目录。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const PROPOSAL_FILE: &str = "persona-proposal.json";

const MAX_PROPOSAL_FILE_BYTES: u64 = 64 * 1024;
const MAX_PROPOSAL_HOTWORDS: usize = 50;
const MAX_PROPOSAL_RULES: usize = 50;
const MAX_PROPOSAL_CONTEXT_CHARS: usize = 2_000;
const MAX_PROPOSAL_SUMMARY_CHARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedReplaceRule {
    pub find: String,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonaProposal {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub add_hotwords: Vec<String>,
    #[serde(default)]
    pub context_template: Option<String>,
    #[serde(default)]
    pub add_replace_rules: Vec<ProposedReplaceRule>,
}

pub fn data_dir() -> Option<PathBuf> {
    nsh_core::element::data_dir()
}

pub fn sanitize_proposal(mut proposal: PersonaProposal) -> PersonaProposal {
    proposal.summary = proposal
        .summary
        .trim()
        .chars()
        .take(MAX_PROPOSAL_SUMMARY_CHARS)
        .collect();
    proposal.add_hotwords.truncate(MAX_PROPOSAL_HOTWORDS);
    proposal.add_hotwords.retain(|word| {
        let trimmed = word.trim();
        !trimmed.is_empty() && trimmed.chars().count() <= crate::application::MAX_HOTWORD_CHARS
    });
    for word in &mut proposal.add_hotwords {
        *word = word.trim().to_owned();
    }
    proposal.add_replace_rules.truncate(MAX_PROPOSAL_RULES);
    proposal.add_replace_rules.retain(|rule| {
        let find = rule.find.trim();
        !find.is_empty() && find.chars().count() <= 128 && rule.replacement.chars().count() <= 128
    });
    for rule in &mut proposal.add_replace_rules {
        rule.find = rule.find.trim().to_owned();
    }
    if let Some(template) = proposal.context_template.as_mut() {
        let trimmed: String = template
            .trim()
            .chars()
            .take(MAX_PROPOSAL_CONTEXT_CHARS)
            .collect();
        if trimmed.is_empty() {
            proposal.context_template = None;
        } else {
            *template = trimmed;
        }
    }
    proposal
}

pub fn read_proposal(dir: &Path) -> Option<PersonaProposal> {
    let path = dir.join(PROPOSAL_FILE);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_PROPOSAL_FILE_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let proposal = serde_json::from_str::<PersonaProposal>(&text).ok()?;
    Some(sanitize_proposal(proposal))
}

pub fn dismiss_proposal(dir: &Path) -> Result<(), String> {
    let path = dir.join(PROPOSAL_FILE);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("清理提案失败：{e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposal_sanitizes_limits_and_reads_from_isolated_dir() {
        let dir = std::env::temp_dir().join(format!("sayit-nsh-mcp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = serde_json::json!({
            "id": "p-1",
            "createdAt": 1700000000u64,
            "source": "claude",
            "summary": "  根据近期听写提炼高频词  ",
            "addHotwords": [" Antigravity ", "", "x".repeat(70), "Qwen"],
            "contextTemplate": "  日常开发使用 Rust 和 React  ",
            "addReplaceRules": [
                {"find": " 克劳德 ", "replacement": "Claude"},
                {"find": "   ", "replacement": "bad"}
            ]
        });
        std::fs::write(dir.join(PROPOSAL_FILE), raw.to_string()).unwrap();

        let p = read_proposal(&dir).expect("proposal");
        assert_eq!(p.summary, "根据近期听写提炼高频词");
        assert_eq!(p.add_hotwords, vec!["Antigravity", "Qwen"]);
        assert_eq!(
            p.context_template.as_deref(),
            Some("日常开发使用 Rust 和 React")
        );
        assert_eq!(p.add_replace_rules.len(), 1);
        assert_eq!(p.add_replace_rules[0].find, "克劳德");
        assert_eq!(p.add_replace_rules[0].replacement, "Claude");

        dismiss_proposal(&dir).unwrap();
        assert!(read_proposal(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
