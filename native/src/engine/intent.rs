use super::{
    Task,
    prompt::{self, Intent},
};
use crate::application::Preferences;

#[path = "../../../src-tauri/src/application/online_intent.rs"]
mod online_intent;
use online_intent::*;

#[path = "../../../src-tauri/src/application/dictation/spoken_translation.rs"]
mod spoken_translation;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Scope {
    pub edit: bool,
    pub translate: bool,
    pub define: bool,
    pub ask: bool,
    pub ignored: Vec<String>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            edit: true,
            translate: true,
            define: true,
            ask: false,
            ignored: Vec::new(),
        }
    }
}
impl Scope {
    pub fn ignore(&mut self, name: &str) -> Result<(), &'static str> {
        let value = name.trim().to_lowercase();
        if value.is_empty() || self.ignores(&value) {
            return Ok(());
        }
        if self.ignored.len() >= 100 {
            return Err("最多可忽略 100 个软件");
        }
        self.ignored.push(value);
        Ok(())
    }
    pub fn active(&self) -> bool {
        self.edit || self.translate || self.ask || self.define
    }

    pub fn ignores(&self, app: &str) -> bool {
        use crate::scene_settings::identity;
        let (key, label) = identity(app);
        self.ignored
            .iter()
            .any(|item| identity(item).0 == key || item.eq_ignore_ascii_case(&label))
    }
}

// 只在识别工作线程使用。选区、输入框和模型答复不写入偏好。
#[derive(Default)]
pub(crate) struct Focus {
    pub screen: String,
    pub selection: String,
    pub editable: bool,
    pub selection_truncated: bool,
    pub selection_changed: bool,
}

impl Focus {
    pub(super) fn bypass_min(&self, scope: &Scope, text: &str) -> bool {
        !self.selection.is_empty()
            || (!self.editable && scope.ask)
            || (scope.translate && spoken_translation::looks_like_spoken_translate_instruction(text))
    }
}

pub(crate) const SELECTION_CHARS: usize = 2000;

#[derive(Debug, PartialEq)]
pub(crate) enum Output {
    Text(String),
    Snippet(String),
    Assistant(AssistantOutput),
    IdleStopped(String),
}

#[derive(Debug, PartialEq)]
pub(crate) enum OnlineResolution {
    Dictate(String),
    Dispatch {
        action: Intent,
        selection: String,
        spoken: String,
        editable: bool,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) enum LocalResolution {
    Dictate(String),
    Ready {
        action: Intent,
        text: String,
        editable: bool,
    },
    Delegate {
        action: Intent,
        selection: String,
        spoken: String,
        editable: bool,
    },
    SelectionTooLong,
}

#[derive(Debug, PartialEq)]
pub enum AssistantOutput {
    Definition(String),
    Ask(String),
    EditStream {
        selection: String,
        command: String,
    },
    EditResult {
        selection: String,
        command: String,
        text: String,
    },
    Review {
        tab: usize,
        text: String,
        command: String,
    },
}
impl Output {
    pub(crate) fn text(self) -> Result<String, String> {
        match self {
            Self::Text(s) | Self::Snippet(s) => Ok(s),
            Self::Assistant(_) => Err("此操作需要在助手中确认".into()),
            Self::IdleStopped(_) => Err("两分钟没有识别到内容，已自动结束".into()),
        }
    }
}

pub(super) struct Routing<'a> {
    plan: OnlineIntentPlan,
    selection: &'a str,
    editable: bool,
    selection_truncated: bool,
    selection_changed: bool,
    pub(super) language: &'static str,
}
impl<'a> Routing<'a> {
    pub fn new(p: &Preferences, focus: Option<&'a Focus>, automatic: bool) -> Self {
        let scope = &p.intent_scope;
        let online = p.dictation_service().is_some();
        let mut selection = "";
        let editable = focus.is_none_or(|f| f.editable);
        let selection_truncated = focus.is_some_and(|f| f.selection_truncated);
        let selection_changed = focus.is_some_and(|f| f.selection_changed);
        let mut plan = OnlineIntentPlan::PlainDictation;
        if automatic && p.auto_intent && (focus.is_some() || !online) {
            if let Some(f) = focus {
                selection = f.selection.trim();
            }
            plan = plan_online_intent(
                editable,
                selection,
                OnlineIntentAllowlist {
                    edit: scope.edit,
                    translate: scope.translate,
                    define: scope.define,
                    ask: scope.ask,
                },
            );
        }
        Self {
            plan,
            selection,
            editable,
            selection_truncated,
            selection_changed,
            language: match p.assistant.languages.target.as_str() {
                "ja" => "日文",
                "ko" => "韩文",
                "fr" => "法文",
                "de" => "德文",
                "es" => "西班牙文",
                _ => "英文",
            },
        }
    }

    pub fn selection_truncated(&self) -> bool {
        self.selection_truncated
    }
    pub fn selection_changed(&self) -> bool {
        self.selection_changed
    }

    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }
    pub fn direct_action(&self, spoken: &str) -> Option<OnlineResolution> {
        if let OnlineIntentPlan::Direct(action) = self.plan {
            Some(OnlineResolution::Dispatch {
                action,
                selection: self.selection.to_owned(),
                spoken: spoken.to_owned(),
                editable: self.editable,
            })
        } else {
            None
        }
    }
    pub fn direct(&self, spoken: &str) -> Option<Output> {
        if let OnlineIntentPlan::Direct(action) = self.plan {
            Some(self.review(action, spoken))
        } else {
            None
        }
    }
    pub fn classify(&self) -> bool {
        matches!(self.plan, OnlineIntentPlan::Classify { .. })
    }
    pub fn online_prompt(&self, polish: String, scene: &str) -> (String, String) {
        if let OnlineIntentPlan::Classify {
            candidates,
            editable,
            fallback,
        } = &self.plan
        {
            (
                build_online_intent_system_prompt(
                    candidates,
                    *fallback,
                    !self.selection.is_empty(),
                ),
                build_online_intent_user_prompt(
                    &polish,
                    scene,
                    *editable,
                    self.selection,
                    self.language,
                ),
            )
        } else {
            (crate::smart_prompt::SYSTEM_PROMPT.into(), polish)
        }
    }

    pub fn resolve_online(&self, raw: String, spoken: &str) -> Result<OnlineResolution, String> {
        let OnlineIntentPlan::Classify {
            candidates,
            fallback,
            ..
        } = &self.plan
        else {
            return Ok(OnlineResolution::Dictate(raw));
        };
        let (action, text) = parse_online_intent_output(&raw, *fallback)?;
        if !candidates.contains(&action) {
            return Err("模型返回了触发范围以外的操作".into());
        }
        Ok(if action == Intent::Dictate {
            OnlineResolution::Dictate(text)
        } else {
            OnlineResolution::Dispatch {
                action,
                selection: self.selection.to_owned(),
                spoken: spoken.to_owned(),
                editable: self.editable,
            }
        })
    }

    pub fn online(&self, raw: String, spoken: &str) -> Result<Output, String> {
        match self.resolve_online(raw, spoken)? {
            OnlineResolution::Dictate(text) => Ok(Output::Text(text)),
            OnlineResolution::Dispatch { action, spoken, .. } => Ok(self.review(action, &spoken)),
        }
    }

    pub fn local_input(&self) -> prompt::IntentInput {
        prompt::IntentInput {
            editable: !matches!(
                self.plan,
                OnlineIntentPlan::Classify {
                    editable: false,
                    ..
                }
            ),
            selection: self.selection.into(),
            target_lang: self.language,
            forced: None,
        }
    }
    pub fn resolve_local(&self, raw: &str, spoken: &str) -> Option<LocalResolution> {
        let OnlineIntentPlan::Classify { candidates, .. } = &self.plan else {
            return None;
        };
        let (_, body) = raw.split_once("</think>")?;
        let (intent, text) = prompt::INTENT_TAGS.iter().find_map(|(action, tag)| {
            body.trim_start()
                .strip_prefix(tag)
                .map(|v| (*action, v.trim()))
        })?;
        if !candidates.contains(&intent) {
            return None;
        }
        let has_selection = !self.selection.is_empty();
        let over_local_selection_limit =
            has_selection && self.selection.chars().count() > SELECTION_CHARS;
        match intent {
            Intent::Dictate => (!text.is_empty()).then(|| LocalResolution::Dictate(text.into())),
            Intent::Define if !text.is_empty() => Some(LocalResolution::Ready {
                action: Intent::Define,
                text: text.into(),
                editable: false,
            }),
            Intent::Ask | Intent::Define => Some(LocalResolution::Delegate {
                action: intent,
                selection: self.selection.to_owned(),
                spoken: spoken.to_owned(),
                editable: self.editable,
            }),
            Intent::Edit | Intent::Translate
                if has_selection
                    && (self.selection_truncated || (!text.is_empty() && over_local_selection_limit)) =>
            {
                Some(LocalResolution::SelectionTooLong)
            }
            Intent::Edit | Intent::Translate if text.is_empty() => Some(LocalResolution::Delegate {
                action: intent,
                selection: self.selection.to_owned(),
                spoken: spoken.to_owned(),
                editable: self.editable,
            }),
            Intent::Edit | Intent::Translate => Some(LocalResolution::Ready {
                action: intent,
                text: text.into(),
                editable: self.editable && !self.selection_changed,
            }),
        }
    }

    #[cfg(test)]
    pub fn local(&self, raw: &str, spoken: &str) -> Option<Output> {
        match self.resolve_local(raw, spoken)? {
            LocalResolution::Dictate(s) => Some(Output::Text(s)),
            LocalResolution::Ready {
                action,
                text,
                editable,
            } => {
                if action == Intent::Define || !editable {
                    Some(Output::Assistant(AssistantOutput::Definition(text)))
                } else {
                    Some(Output::Text(text))
                }
            }
            LocalResolution::Delegate { action, spoken, .. } => {
                Some(self.dispatch_fallback_output(action, &spoken))
            }
            LocalResolution::SelectionTooLong => None,
        }
    }
    fn dispatch_fallback_output(&self, action: Intent, spoken: &str) -> Output {
        match action {
            Intent::Ask => {
                let (text, command) = Task::Ask.input(self.selection.into(), spoken.into());
                let question = if command.trim().is_empty() {
                    text
                } else if text.trim().is_empty() {
                    command
                } else {
                    format!("{command}\n\n{text}")
                };
                Output::Assistant(AssistantOutput::Ask(question))
            }
            Intent::Define => Output::Assistant(AssistantOutput::Ask(format!(
                "请解释下列词语的含义和用法：\n{}",
                self.selection
            ))),
            _ => self.review(action, spoken),
        }
    }
    fn review(&self, action: Intent, spoken: &str) -> Output {
        let (tab, text, command) = match action {
            Intent::Edit => (1, self.selection.into(), spoken.into()),
            Intent::Translate if !self.selection.is_empty() => {
                (1, self.selection.into(), spoken.into())
            }
            Intent::Translate => (0, spoken.into(), String::new()),
            Intent::Define => (
                2,
                format!("请解释下列词语的含义和用法：\n{}", self.selection),
                String::new(),
            ),
            Intent::Ask => {
                let (text, command) = Task::Ask.input(self.selection.into(), spoken.into());
                (2, text, command)
            }
            Intent::Dictate => unreachable!(),
        };
        Output::Assistant(AssistantOutput::Review { tab, text, command })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intent_scope_ignores_process_aliases_and_keeps_assistant_opt_in() {
        let mut p: Preferences = serde_json::from_str(r#"{"auto_intent":true}"#).unwrap();
        assert!(!p.intent_scope.ask);
        p.intent_scope.ignore(" Chrome.exe ").unwrap();
        p.intent_scope.ignore("chrome").unwrap();
        let encoded = serde_json::to_string(&p).unwrap();
        let saved: Preferences = serde_json::from_str(&encoded).unwrap();
        assert_eq!(saved.intent_scope.ignored, ["chrome.exe"]);
        assert!(saved.intent_scope.ignores("CHROME"));
        assert!(!saved.intent_scope.ignores("other.exe"));
    }

    #[test]
    fn intent_routes_respect_selection_and_never_insert_assistant_replies() {
        let mut p = Preferences {
            auto_intent: true,
            ..Default::default()
        };
        p.intent_scope.translate = false;
        let focus = Focus {
            screen: String::new(),
            selection: "Example".into(),
            editable: true,
            ..Default::default()
        };
        let r = Routing::new(&p, Some(&focus), true);
        assert_eq!(
            r.local("</think><edit>New", "短一点"),
            Some(Output::Text("New".into()))
        );
        assert_eq!(r.local("</think><translate>New", "翻译"), None);
        assert_eq!(r.local("</think><ask>New", "提问"), None);
        assert!(matches!(
            r.local("</think><define>New", "查词"),
            Some(Output::Assistant(AssistantOutput::Definition(ref s))) if s=="New"
        ));
        assert!(
            matches!(r.online("<edit>New".into(),"短一点").unwrap(),Output::Assistant(AssistantOutput::Review{tab:1,text,..}) if text=="Example")
        );
        assert!(r.online("<translate>".into(), "翻译").is_err());
        p.intent_scope.ask = true;
        let readonly = Focus {
            editable: false,
            selection: String::new(),
            ..focus
        };
        assert!(matches!(
            Routing::new(&p, Some(&readonly), true).direct("问题"),
            Some(Output::Assistant(AssistantOutput::Review { tab: 2, .. }))
        ));
    }

    #[test]
    fn intent_translates_selection_with_spoken_instructions_and_assistant_language() {
        let mut p = Preferences {
            auto_intent: true,
            ..Default::default()
        };
        p.assistant.languages.target = "ja".into();
        let mut focus = Focus {
            selection: "示例".into(),
            screen: String::new(),
            editable: true,
            ..Default::default()
        };
        let route = Routing::new(&p, Some(&focus), true);
        assert_eq!(route.local_input().target_lang, "日文");
        assert!(
            matches!(route.online("<translate>".into(),"译成德文").unwrap(),
            Output::Assistant(AssistantOutput::Review{tab:1,text,command}) if text=="示例" && command=="译成德文")
        );
        focus.selection.clear();
        assert!(matches!(
            Routing::new(&p, Some(&focus), true).local("</think><translate>", "翻译示例"),
            Some(Output::Assistant(AssistantOutput::Review { tab: 0, .. }))
        ));
    }

    #[test]
    fn intent_short_commands_respect_scope_selection_and_focus() {
        let mut f = Focus {
            editable: true,
            screen: String::new(),
            selection: "保留原文".into(),
            ..Default::default()
        };
        let mut scope = Scope::default();
        assert!(f.bypass_min(&scope, "你好"));
        f.selection.clear();
        assert!(!f.bypass_min(&scope, "你好"));
        assert!(f.bypass_min(&scope, "用日语说谢谢"));
        scope.translate = false;
        assert!(!f.bypass_min(&scope, "用日语说谢谢"));
        f.editable = false;
        assert!(!f.bypass_min(&scope, "你好"));
        scope.ask = true;
        assert!(f.bypass_min(&scope, "你好"));
    }

    #[test]
    fn intent_online_selection_is_available_without_window_context() {
        let mut p = Preferences {
            auto_intent: true,
            ..Default::default()
        };
        let service = crate::application::Service {
            id: "test".into(),
            model: "sample".into(),
            endpoint: "https://example.org".into(),
            ..Default::default()
        };
        p.selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), service.id.clone());
        p.services.push(service);
        assert!(p.dictation_service().is_some());
        let focus = Focus {
            editable: true,
            screen: String::new(),
            selection: "selected text".into(),
            ..Default::default()
        };
        let route = Routing::new(&p, Some(&focus), true);
        let (system, user) = route.online_prompt("test".into(), "通用");
        assert!(user.contains("selected text"));
        assert!(system.contains("<edit>"));
        assert!(matches!(
            route.resolve_online("<edit>".into(), "改短一点").unwrap(),
            OnlineResolution::Dispatch {
                action: Intent::Edit,
                selection,
                editable: true,
                ..
            } if selection == "selected text"
        ));
    }

    #[test]
    fn resolve_local_handles_truncated_selection_changed_focus_and_empty_delegate() {
        let p = Preferences {
            auto_intent: true,
            ..Default::default()
        };
        let truncated = Focus {
            editable: true,
            selection: "abc".into(),
            selection_truncated: true,
            ..Default::default()
        };
        assert!(matches!(
            Routing::new(&p, Some(&truncated), true).resolve_local("</think><edit>改好", "改短"),
            Some(LocalResolution::SelectionTooLong)
        ));
        let changed = Focus {
            editable: true,
            selection: "abc".into(),
            selection_changed: true,
            ..Default::default()
        };
        assert!(matches!(
            Routing::new(&p, Some(&changed), true).resolve_local("</think><edit>改好", "改短"),
            Some(LocalResolution::Ready {
                action: Intent::Edit,
                editable: false,
                ..
            })
        ));
        assert!(matches!(
            Routing::new(&p, Some(&changed), true).resolve_local("</think><edit>", "改短"),
            Some(LocalResolution::Delegate {
                action: Intent::Edit,
                ..
            })
        ));
    }
}
