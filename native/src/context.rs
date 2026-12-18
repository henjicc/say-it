use crate::{
    application::{ExecutionMode, Preferences, Service},
    smart_prompt::ACTIVE_APP_CONTEXT_PLACEHOLDER,
};

#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/blocked.rs"]
mod blocked;
#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/redact.rs"]
mod redact;

// 授权只随当前进程和已确认的服务生效。任务只持有开始时的授权，不持有屏幕文字。
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Permission {
    #[default]
    Off,
    Local,
    Online(Service),
}

impl Preferences {
    pub fn context_enabled(&self) -> bool {
        match &self.read_context {
            Permission::Off => false,
            Permission::Local => {
                self.execution != ExecutionMode::Cloud && self.dictation_route().is_none()
            }
            Permission::Online(service) => self
                .dictation_service()
                .is_some_and(|current| current.same_target(service)),
        }
    }
    pub fn clear_context_access(&mut self) {
        self.read_context = Permission::Off;
        self.allow_unredacted = false;
    }
    pub fn clear_polish_access(&mut self) {
        self.polish_consent = None;
        self.clear_context_access();
    }
    pub(crate) fn wants_window_text(&self) -> bool {
        if !self.polish || !self.context_enabled() {
            return false;
        }
        let item = self.polish_templates.current();
        if self.dictation_service().is_some() {
            item.prompt.contains(ACTIVE_APP_CONTEXT_PLACEHOLDER)
                && item.prompt.contains(crate::smart_prompt::TEXT_PLACEHOLDER)
        } else {
            crate::polish::local(item)
        }
    }
}

#[cfg(windows)]
pub(crate) fn sensitive(app: &str) -> bool {
    app.trim().is_empty() || blocked::is_blocked_app_name(app, &[])
}

#[cfg(windows)]
pub(crate) fn window_text(
    p: &Preferences,
    app: &str,
    read: impl FnOnce(usize) -> Option<String>,
) -> String {
    if !p.wants_window_text() || sensitive(app) {
        return String::new();
    }
    let Some(text) = read(blocked::DEFAULT_MAX_CHARS) else {
        return String::new();
    };
    if text.encode_utf16().count() > blocked::DEFAULT_MAX_CHARS {
        return String::new();
    }
    if p.allow_unredacted {
        text
    } else {
        redact::redact_sensitive_text(&text)
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    #[test]
    fn context_skips_sensitive_targets_and_masks_before_processing() {
        let mut p = Preferences {
            polish: true,
            ..Default::default()
        };
        let denied = |_| panic!("禁止访问");
        assert!(window_text(&p, "Code.exe", denied).is_empty());
        p.read_context = Permission::Local;
        assert!(window_text(&p, "1Password.exe", denied).is_empty());
        assert!(window_text(&p, "", denied).is_empty());
        let sample = "示例 13800000000";
        let result = window_text(&p, "Code.exe", |_| Some(sample.into()));
        assert!(result.contains("示例") && !result.contains("13800000000"));
        p.allow_unredacted = true;
        assert_eq!(window_text(&p, "Code.exe", |_| Some(sample.into())), sample);
        p.clear_polish_access();
        assert!(!p.allow_unredacted && !p.context_enabled());
    }
    #[test]
    fn online_context_needs_its_own_consent_and_matching_template() {
        let mut p = Preferences {
            polish: true,
            ..Default::default()
        };
        let service = Service {
            id: "sample".into(),
            model: "example".into(),
            endpoint: "https://example.invalid".into(),
            ..Default::default()
        };
        p.services.push(service.clone());
        p.selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), service.id.clone());
        p.read_context = Permission::Local;
        p.polish_consent = Some(service.clone());
        let render = |p: &Preferences| {
            p.render_dictation("口述示例", &service, "窗口示例")
                .unwrap()
        };
        assert!(!render(&p).contains("窗口示例"));
        p.read_context = Permission::Online(service.clone());
        assert!(p.wants_window_text() && render(&p).contains("窗口示例"));
        let restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(!restored.context_enabled());
        p.polish_templates.active = 1;
        assert!(!p.wants_window_text());
        p.polish_templates.active = 0;
        p.change_models(|p| p.services[0].endpoint = "https://changed.invalid".into());
        assert!(!p.context_enabled() && !render(&p).contains("窗口示例"));
    }
}
