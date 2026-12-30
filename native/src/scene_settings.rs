use crate::{
    application::Preferences,
    scene_apps::{self, DefaultSceneApp, normalize_app_scene_key},
};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Dev,
    Chat,
    General,
}

impl Group {
    pub const COLUMNS: [Self; 2] = [Self::Dev, Self::Chat];
    pub const ALL: [Self; 3] = [Self::Dev, Self::Chat, Self::General];
    pub fn name(self) -> &'static str {
        match self {
            Self::Dev => "开发",
            Self::Chat => "聊天",
            Self::General => "通用",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Chat => "chat",
            Self::General => "general",
        }
    }
    fn from_scene(scene: &str) -> Self {
        let key = scene_apps::scene_group_of(scene);
        Self::ALL
            .into_iter()
            .find(|g| g.key() == key)
            .unwrap_or(Self::General)
    }
}

pub fn defaults() -> &'static [DefaultSceneApp] {
    static DEFAULTS: OnceLock<Vec<DefaultSceneApp>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        let mut apps = scene_apps::default_scene_apps();
        for app in &mut apps {
            app.label = match app.key {
                "feishu" => "飞书",
                "cmd" => "命令提示符",
                "terminal" => "终端",
                "notes" => "备忘录",
                "mail" => "邮件",
                _ => app.label,
            };
        }
        apps
    })
}

pub fn identity(name: &str) -> (String, String) {
    let key = normalize_app_scene_key(name);
    if let Some(app) = defaults()
        .iter()
        .find(|a| a.key == key || a.aliases.contains(&key.as_str()))
    {
        (app.key.into(), app.label.into())
    } else {
        let name = name.trim();
        let label = if name.to_ascii_lowercase().ends_with(".exe") {
            &name[..name.len() - 4]
        } else {
            name
        };
        (key, label.into())
    }
}

impl Preferences {
    pub fn scene_level(&self, group: Group) -> usize {
        let [dev, chat] = self.app_levels.unwrap_or([self.level; 2]);
        match group {
            Group::Dev => dev,
            Group::Chat => chat,
            Group::General => self.level,
        }
        .min(2)
    }
    pub fn set_scene_level(&mut self, group: Group, value: usize) {
        let [dev, chat] = self.app_levels.get_or_insert([self.level; 2]);
        match group {
            Group::Dev => *dev = value,
            Group::Chat => *chat = value,
            Group::General => self.level = value,
        }
    }
    pub fn assign_app(&mut self, name: &str, group: Group) {
        let (key, _) = identity(name);
        if key.is_empty() || key.contains(['/', '\\']) {
            return;
        }
        let default = defaults()
            .iter()
            .find(|a| a.key == key)
            .map_or("general", |a| a.group);
        if group.key() == default {
            self.scene_overrides.remove(&key);
        } else {
            self.scene_overrides.insert(key, group.key().into());
        }
    }
    pub fn group_of(&self, key: &str) -> Group {
        Group::from_scene(scene_apps::resolve_app_scene(
            key,
            Some(&self.scene_overrides),
        ))
    }
    // 只在听写任务的设置副本上解析场景，不把进程名或路径带入模型请求。
    pub fn apply_scene(&mut self, app: &str) {
        self.apply_scene_any(&[app]);
    }
    pub fn apply_scene_any(&mut self, candidates: &[&str]) {
        let mut scene = "通用";
        for app in candidates {
            let matched = scene_apps::resolve_app_scene(app, Some(&self.scene_overrides));
            if matched != "通用" {
                scene = matched;
                break;
            }
        }
        self.level = self.scene_level(Group::from_scene(scene));
        self.dictation_scene = Some(scene);
    }
}

#[cfg(windows)]
pub fn running_apps() -> Result<Vec<String>, String> {
    use std::collections::BTreeSet;
    use windows::Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, IsWindowVisible, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW,
        },
    };
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
        // 只枚举可见的应用窗口，并通过 UWP CoreWindow 解析宿主窗口对应的真实进程。
        unsafe {
            if IsWindowVisible(window).as_bool()
                && GetWindowLongPtrW(window, GWL_EXSTYLE) as u32
                    & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0
                    == 0
            {
                let (pid, name) = crate::context::resolve_window_pid_and_name(window);
                if pid != 0
                    && pid != std::process::id()
                    && !name.is_empty()
                    && !name.eq_ignore_ascii_case("ApplicationFrameHost.exe")
                {
                    (*(data.0 as *mut BTreeSet<String>)).insert(name);
                }
            }
        }
        BOOL(1)
    }
    let mut names_set = BTreeSet::<String>::new();
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM((&mut names_set as *mut BTreeSet<String>) as isize),
        )
    }
    .map_err(|e| format!("读取正在运行的软件失败：{e}"))?;
    let mut names = names_set.into_iter().collect::<Vec<_>>();
    names.sort_by_cached_key(|n| n.to_lowercase());
    Ok(names)
}

#[cfg(target_os = "macos")]
pub fn running_apps() -> Result<Vec<String>, String> {
    let windows = crate::macos_native::running_apps()?;
    let self_pid = std::process::id();
    let mut names = std::collections::BTreeSet::new();
    for info in windows {
        if info.process_id == self_pid {
            continue;
        }
        let candidate = if !info.app_name.trim().is_empty() {
            info.app_name.trim()
        } else {
            info.process_name.trim()
        };
        if !candidate.is_empty()
            && !candidate.eq_ignore_ascii_case("SayIt")
            && !candidate.eq_ignore_ascii_case("sayit-nsh")
        {
            names.insert(candidate.to_owned());
        }
    }
    let mut list: Vec<String> = names.into_iter().collect();
    list.sort_by_cached_key(|n| n.to_lowercase());
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scene_levels_keep_existing_prefs_and_only_change_the_job() {
        let mut p: Preferences = serde_json::from_str(r#"{"level":2}"#).unwrap();
        p.set_scene_level(Group::General, 0);
        p.set_scene_level(Group::Chat, 1);
        assert_eq!(p.scene_level(Group::Dev), 2);
        let mut job = p.clone();
        job.apply_scene("Weixin.exe");
        assert_eq!((job.level, job.dictation_scene), (1, Some("聊天")));
        assert_eq!(p.level, 0);
        assert!(
            !serde_json::to_string(&job)
                .unwrap()
                .contains("dictation_scene")
        );
        p.set_all_levels(1);
        assert!(Group::ALL.into_iter().all(|g| p.scene_level(g) == 1));
    }
    #[test]
    fn scene_assignments_use_aliases_and_forget_default_overrides() {
        let mut p = Preferences::default();
        p.assign_app(" 微信 ", Group::General);
        p.assign_app("Example.exe", Group::Dev);
        let mut p: Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(p.group_of("WeChat.exe"), Group::General);
        assert_eq!(p.group_of("EXAMPLE"), Group::Dev);
        p.assign_app("weixin", Group::Chat);
        p.assign_app("example", Group::General);
        assert!(p.scene_overrides.is_empty());
    }
}
