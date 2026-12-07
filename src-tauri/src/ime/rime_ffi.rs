//! `librime` C ABI 动态加载与 FFI 绑定（严格对齐 `rime_api.h` v1.18.0）。
//!
//! 仅在输入法启用时按需通过 `LoadLibraryW` 加载 `rime.dll`，未启用时零加载、零内存开销。

use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::Path;

pub(crate) type RimeBool = c_int;
pub(crate) type RimeSessionId = usize;

pub(crate) const RIME_FALSE: RimeBool = 0;
pub(crate) const RIME_TRUE: RimeBool = 1;

pub(crate) fn rime_struct_init<T>(value: &mut T) {
    let size = (std::mem::size_of::<T>() - std::mem::size_of::<c_int>()) as c_int;
    // 所有自版本化 Rime 结构体的首字段均为 `data_size: c_int`。
    unsafe {
        std::ptr::write(value as *mut T as *mut c_int, size);
    }
}

#[repr(C)]
pub(crate) struct RimeTraits {
    pub(crate) data_size: c_int,
    pub(crate) shared_data_dir: *const c_char,
    pub(crate) user_data_dir: *const c_char,
    pub(crate) distribution_name: *const c_char,
    pub(crate) distribution_code_name: *const c_char,
    pub(crate) distribution_version: *const c_char,
    pub(crate) app_name: *const c_char,
    pub(crate) modules: *const *const c_char,
    pub(crate) min_log_level: c_int,
    pub(crate) log_dir: *const c_char,
    pub(crate) prebuilt_data_dir: *const c_char,
    pub(crate) staging_dir: *const c_char,
}

impl Default for RimeTraits {
    fn default() -> Self {
        let mut s = Self {
            data_size: 0,
            shared_data_dir: std::ptr::null(),
            user_data_dir: std::ptr::null(),
            distribution_name: std::ptr::null(),
            distribution_code_name: std::ptr::null(),
            distribution_version: std::ptr::null(),
            app_name: std::ptr::null(),
            modules: std::ptr::null(),
            min_log_level: 2,
            log_dir: std::ptr::null(),
            prebuilt_data_dir: std::ptr::null(),
            staging_dir: std::ptr::null(),
        };
        rime_struct_init(&mut s);
        s
    }
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct RimeComposition {
    pub(crate) length: c_int,
    pub(crate) cursor_pos: c_int,
    pub(crate) sel_start: c_int,
    pub(crate) sel_end: c_int,
    pub(crate) preedit: *mut c_char,
}

#[repr(C)]
pub(crate) struct RimeCandidate {
    pub(crate) text: *mut c_char,
    pub(crate) comment: *mut c_char,
    pub(crate) reserved: *mut c_void,
}

#[repr(C)]
pub(crate) struct RimeMenu {
    pub(crate) page_size: c_int,
    pub(crate) page_no: c_int,
    pub(crate) is_last_page: RimeBool,
    pub(crate) highlighted_candidate_index: c_int,
    pub(crate) num_candidates: c_int,
    pub(crate) candidates: *mut RimeCandidate,
    pub(crate) select_keys: *mut c_char,
}

impl Default for RimeMenu {
    fn default() -> Self {
        Self {
            page_size: 0,
            page_no: 0,
            is_last_page: RIME_FALSE,
            highlighted_candidate_index: 0,
            num_candidates: 0,
            candidates: std::ptr::null_mut(),
            select_keys: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
pub(crate) struct RimeCommit {
    pub(crate) data_size: c_int,
    pub(crate) text: *mut c_char,
}

impl Default for RimeCommit {
    fn default() -> Self {
        let mut s = Self {
            data_size: 0,
            text: std::ptr::null_mut(),
        };
        rime_struct_init(&mut s);
        s
    }
}

#[repr(C)]
pub(crate) struct RimeContext {
    pub(crate) data_size: c_int,
    pub(crate) composition: RimeComposition,
    pub(crate) menu: RimeMenu,
    pub(crate) commit_text_preview: *mut c_char,
    pub(crate) select_labels: *mut *mut c_char,
}

impl Default for RimeContext {
    fn default() -> Self {
        let mut s = Self {
            data_size: 0,
            composition: RimeComposition::default(),
            menu: RimeMenu::default(),
            commit_text_preview: std::ptr::null_mut(),
            select_labels: std::ptr::null_mut(),
        };
        rime_struct_init(&mut s);
        s
    }
}

#[repr(C)]
pub(crate) struct RimeStatus {
    pub(crate) data_size: c_int,
    pub(crate) schema_id: *mut c_char,
    pub(crate) schema_name: *mut c_char,
    pub(crate) is_disabled: RimeBool,
    pub(crate) is_composing: RimeBool,
    pub(crate) is_ascii_mode: RimeBool,
    pub(crate) is_full_shape: RimeBool,
    pub(crate) is_simplified: RimeBool,
    pub(crate) is_traditional: RimeBool,
    pub(crate) is_ascii_punct: RimeBool,
}

impl Default for RimeStatus {
    fn default() -> Self {
        let mut s = Self {
            data_size: 0,
            schema_id: std::ptr::null_mut(),
            schema_name: std::ptr::null_mut(),
            is_disabled: RIME_FALSE,
            is_composing: RIME_FALSE,
            is_ascii_mode: RIME_FALSE,
            is_full_shape: RIME_FALSE,
            is_simplified: RIME_FALSE,
            is_traditional: RIME_FALSE,
            is_ascii_punct: RIME_FALSE,
        };
        rime_struct_init(&mut s);
        s
    }
}

#[repr(C)]
pub(crate) struct RimeSchemaListItem {
    pub(crate) schema_id: *mut c_char,
    pub(crate) name: *mut c_char,
    pub(crate) reserved: *mut c_void,
}

#[repr(C)]
pub(crate) struct RimeSchemaList {
    pub(crate) size: usize,
    pub(crate) list: *mut RimeSchemaListItem,
}

pub(crate) type RimeNotificationHandler = Option<
    unsafe extern "C" fn(
        context_object: *mut c_void,
        session_id: RimeSessionId,
        message_type: *const c_char,
        message_value: *const c_char,
    ),
>;

#[repr(C)]
pub(crate) struct RimeApi {
    pub(crate) data_size: c_int,

    pub(crate) setup: Option<unsafe extern "C" fn(*mut RimeTraits)>,
    pub(crate) set_notification_handler:
        Option<unsafe extern "C" fn(RimeNotificationHandler, *mut c_void)>,

    pub(crate) initialize: Option<unsafe extern "C" fn(*mut RimeTraits)>,
    pub(crate) finalize: Option<unsafe extern "C" fn()>,

    pub(crate) start_maintenance: Option<unsafe extern "C" fn(RimeBool) -> RimeBool>,
    pub(crate) is_maintenance_mode: Option<unsafe extern "C" fn() -> RimeBool>,
    pub(crate) join_maintenance_thread: Option<unsafe extern "C" fn()>,

    pub(crate) deployer_initialize: Option<unsafe extern "C" fn(*mut RimeTraits)>,
    pub(crate) prebuild: Option<unsafe extern "C" fn() -> RimeBool>,
    pub(crate) deploy: Option<unsafe extern "C" fn() -> RimeBool>,
    pub(crate) deploy_schema: Option<unsafe extern "C" fn(*const c_char) -> RimeBool>,
    pub(crate) deploy_config_file:
        Option<unsafe extern "C" fn(*const c_char, *const c_char) -> RimeBool>,

    pub(crate) sync_user_data: Option<unsafe extern "C" fn() -> RimeBool>,

    pub(crate) create_session: Option<unsafe extern "C" fn() -> RimeSessionId>,
    pub(crate) find_session: Option<unsafe extern "C" fn(RimeSessionId) -> RimeBool>,
    pub(crate) destroy_session: Option<unsafe extern "C" fn(RimeSessionId) -> RimeBool>,
    pub(crate) cleanup_stale_sessions: Option<unsafe extern "C" fn()>,
    pub(crate) cleanup_all_sessions: Option<unsafe extern "C" fn()>,

    pub(crate) process_key: Option<unsafe extern "C" fn(RimeSessionId, c_int, c_int) -> RimeBool>,
    pub(crate) commit_composition: Option<unsafe extern "C" fn(RimeSessionId) -> RimeBool>,
    pub(crate) clear_composition: Option<unsafe extern "C" fn(RimeSessionId)>,

    pub(crate) get_commit: Option<unsafe extern "C" fn(RimeSessionId, *mut RimeCommit) -> RimeBool>,
    pub(crate) free_commit: Option<unsafe extern "C" fn(*mut RimeCommit) -> RimeBool>,
    pub(crate) get_context:
        Option<unsafe extern "C" fn(RimeSessionId, *mut RimeContext) -> RimeBool>,
    pub(crate) free_context: Option<unsafe extern "C" fn(*mut RimeContext) -> RimeBool>,
    pub(crate) get_status: Option<unsafe extern "C" fn(RimeSessionId, *mut RimeStatus) -> RimeBool>,
    pub(crate) free_status: Option<unsafe extern "C" fn(*mut RimeStatus) -> RimeBool>,

    pub(crate) set_option: Option<unsafe extern "C" fn(RimeSessionId, *const c_char, RimeBool)>,
    pub(crate) get_option: Option<unsafe extern "C" fn(RimeSessionId, *const c_char) -> RimeBool>,

    pub(crate) set_property:
        Option<unsafe extern "C" fn(RimeSessionId, *const c_char, *const c_char)>,
    pub(crate) get_property: Option<
        unsafe extern "C" fn(RimeSessionId, *const c_char, *mut c_char, usize) -> RimeBool,
    >,

    pub(crate) get_schema_list: Option<unsafe extern "C" fn(*mut RimeSchemaList) -> RimeBool>,
    pub(crate) free_schema_list: Option<unsafe extern "C" fn(*mut RimeSchemaList)>,

    pub(crate) get_current_schema:
        Option<unsafe extern "C" fn(RimeSessionId, *mut c_char, usize) -> RimeBool>,
    pub(crate) select_schema:
        Option<unsafe extern "C" fn(RimeSessionId, *const c_char) -> RimeBool>,

    // configuration (readers)
    pub(crate) schema_open: *const c_void,
    pub(crate) config_open: *const c_void,
    pub(crate) config_close: *const c_void,
    pub(crate) config_get_bool: *const c_void,
    pub(crate) config_get_int: *const c_void,
    pub(crate) config_get_double: *const c_void,
    pub(crate) config_get_string: *const c_void,
    pub(crate) config_get_cstring: *const c_void,
    pub(crate) config_update_signature: *const c_void,
    pub(crate) config_begin_map: *const c_void,
    pub(crate) config_next: *const c_void,
    pub(crate) config_end: *const c_void,

    // testing & module
    pub(crate) simulate_key_sequence:
        Option<unsafe extern "C" fn(RimeSessionId, *const c_char) -> RimeBool>,
    pub(crate) register_module: *const c_void,
    pub(crate) find_module: *const c_void,
    pub(crate) run_task: *const c_void,

    pub(crate) get_shared_data_dir: *const c_void,
    pub(crate) get_user_data_dir: *const c_void,
    pub(crate) get_sync_dir: *const c_void,
    pub(crate) get_user_id: *const c_void,
    pub(crate) get_user_data_sync_dir: *const c_void,

    pub(crate) config_init: *const c_void,
    pub(crate) config_load_string: *const c_void,
    pub(crate) config_set_bool: *const c_void,
    pub(crate) config_set_int: *const c_void,
    pub(crate) config_set_double: *const c_void,
    pub(crate) config_set_string: *const c_void,
    pub(crate) config_get_item: *const c_void,
    pub(crate) config_set_item: *const c_void,
    pub(crate) config_clear: *const c_void,
    pub(crate) config_create_list: *const c_void,
    pub(crate) config_create_map: *const c_void,
    pub(crate) config_list_size: *const c_void,
    pub(crate) config_begin_list: *const c_void,

    pub(crate) get_input: Option<unsafe extern "C" fn(RimeSessionId) -> *const c_char>,
    pub(crate) get_caret_pos: Option<unsafe extern "C" fn(RimeSessionId) -> usize>,
    pub(crate) select_candidate: Option<unsafe extern "C" fn(RimeSessionId, usize) -> RimeBool>,
    pub(crate) get_version: Option<unsafe extern "C" fn() -> *const c_char>,
    pub(crate) set_caret_pos: Option<unsafe extern "C" fn(RimeSessionId, usize)>,
    pub(crate) select_candidate_on_current_page:
        Option<unsafe extern "C" fn(RimeSessionId, usize) -> RimeBool>,

    pub(crate) candidate_list_begin: *const c_void,
    pub(crate) candidate_list_next: *const c_void,
    pub(crate) candidate_list_end: *const c_void,
    pub(crate) user_config_open: *const c_void,
    pub(crate) candidate_list_from_index: *const c_void,

    pub(crate) get_prebuilt_data_dir: *const c_void,
    pub(crate) get_staging_dir: *const c_void,
    pub(crate) commit_proto: *const c_void,
    pub(crate) context_proto: *const c_void,
    pub(crate) status_proto: *const c_void,

    pub(crate) get_state_label: *const c_void,
    pub(crate) delete_candidate: Option<unsafe extern "C" fn(RimeSessionId, usize) -> RimeBool>,
    pub(crate) delete_candidate_on_current_page:
        Option<unsafe extern "C" fn(RimeSessionId, usize) -> RimeBool>,
    pub(crate) get_state_label_abbreviated: *const c_void,
    pub(crate) set_input: Option<unsafe extern "C" fn(RimeSessionId, *const c_char) -> RimeBool>,

    pub(crate) get_shared_data_dir_s: *const c_void,
    pub(crate) get_user_data_dir_s: *const c_void,
    pub(crate) get_prebuilt_data_dir_s: *const c_void,
    pub(crate) get_staging_dir_s: *const c_void,
    pub(crate) get_sync_dir_s: *const c_void,

    pub(crate) highlight_candidate: Option<unsafe extern "C" fn(RimeSessionId, usize) -> RimeBool>,
    pub(crate) highlight_candidate_on_current_page:
        Option<unsafe extern "C" fn(RimeSessionId, usize) -> RimeBool>,
    pub(crate) change_page: Option<unsafe extern "C" fn(RimeSessionId, RimeBool) -> RimeBool>,

    pub(crate) get_candidate_preview: *const c_void,
    pub(crate) free_candidate_preview: *const c_void,
}

impl RimeApi {
    pub(crate) fn has_field<F>(&self, field: &F) -> bool {
        let base = self as *const Self as usize;
        let ptr = field as *const F as usize;
        let offset = ptr.saturating_sub(base);
        let total = std::mem::size_of::<c_int>() + self.data_size.max(0) as usize;
        offset + std::mem::size_of::<F>() <= total
    }
}

pub(crate) unsafe fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    CStr::from_ptr(ptr).to_string_lossy().into_owned()
}

/// 动态加载的 `rime.dll` 句柄；释放时自动 `FreeLibrary`，避免残留文件锁。
pub(crate) struct RimeLibrary {
    #[cfg(windows)]
    module: windows::Win32::Foundation::HMODULE,
    api: *const RimeApi,
}

// 所有 FFI 调用均由 `RimeEngine` 内部互斥锁串行化。
unsafe impl Send for RimeLibrary {}
unsafe impl Sync for RimeLibrary {}

impl RimeLibrary {
    #[cfg(windows)]
    pub(crate) fn load(dll_path: &Path) -> Result<Self, String> {
        use windows::core::{s, PCWSTR};
        use windows::Win32::Foundation::FreeLibrary;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        if !dll_path.is_file() {
            return Err(format!("找不到 librime 动态库：{}", dll_path.display()));
        }
        let wide: Vec<u16> = dll_path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let module = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }
            .map_err(|e| format!("加载 {} 失败：{e}", dll_path.display()))?;

        let proc = unsafe { GetProcAddress(module, s!("rime_get_api")) };
        let Some(func) = proc else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err("rime.dll 缺少导出函数 rime_get_api".to_string());
        };
        let get_api: unsafe extern "C" fn() -> *const RimeApi =
            unsafe { std::mem::transmute(func) };
        let api = unsafe { get_api() };
        if api.is_null() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err("rime_get_api() 返回空指针".to_string());
        }
        let api_ref = unsafe { &*api };
        if api_ref.initialize.is_none()
            || api_ref.finalize.is_none()
            || api_ref.create_session.is_none()
            || api_ref.process_key.is_none()
            || api_ref.get_context.is_none()
            || api_ref.get_commit.is_none()
            || api_ref.get_status.is_none()
        {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err("rime.dll 导出的 RimeApi 缺少必要核心函数".to_string());
        }
        Ok(Self { module, api })
    }

    #[cfg(not(windows))]
    pub(crate) fn load(_dll_path: &Path) -> Result<Self, String> {
        Err("当前平台暂未接入动态 librime 引擎".to_string())
    }

    pub(crate) fn api(&self) -> &RimeApi {
        unsafe { &*self.api }
    }

    pub(crate) fn version(&self) -> String {
        let api = self.api();
        if api.has_field(&api.get_version) {
            if let Some(f) = api.get_version {
                return unsafe { cstr_to_string(f()) };
            }
        }
        String::new()
    }
}

#[cfg(windows)]
impl Drop for RimeLibrary {
    fn drop(&mut self) {
        use windows::Win32::Foundation::FreeLibrary;
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rime_structs_initialize_data_size_correctly() {
        let traits = RimeTraits::default();
        assert_eq!(
            traits.data_size as usize,
            std::mem::size_of::<RimeTraits>() - std::mem::size_of::<c_int>()
        );
        let commit = RimeCommit::default();
        assert_eq!(
            commit.data_size as usize,
            std::mem::size_of::<RimeCommit>() - std::mem::size_of::<c_int>()
        );
        let ctx = RimeContext::default();
        assert_eq!(
            ctx.data_size as usize,
            std::mem::size_of::<RimeContext>() - std::mem::size_of::<c_int>()
        );
        let status = RimeStatus::default();
        assert_eq!(
            status.data_size as usize,
            std::mem::size_of::<RimeStatus>() - std::mem::size_of::<c_int>()
        );
    }

    #[test]
    fn load_missing_dll_fails_gracefully() {
        let err = RimeLibrary::load(Path::new(r"C:\Users\example\nonexistent\rime.dll"))
            .err()
            .unwrap();
        assert!(err.contains("找不到 librime 动态库") || err.contains("暂未接入"));
    }
}
