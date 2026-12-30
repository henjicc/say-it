use std::path::Path;
use windows::core::PWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

struct ProcessHandleGuard(windows::Win32::Foundation::HANDLE);
impl Drop for ProcessHandleGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub(crate) fn process_name(process_id: u32) -> Option<String> {
    let process =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()? };
    let _guard = ProcessHandleGuard(process);
    // 绝大多数 Windows 路径远短于 512 UTF-16 字符，优先栈上缓冲避免频繁 64 KiB 堆分配。
    let mut stack_buf = [0u16; 512];
    let mut length = stack_buf.len() as u32;
    let path = if unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(stack_buf.as_mut_ptr()),
            &mut length,
        )
    }
    .is_ok()
        && length > 0
    {
        String::from_utf16_lossy(&stack_buf[..length as usize])
    } else {
        let mut heap_buf = vec![0u16; 32_768];
        let mut heap_len = heap_buf.len() as u32;
        let result = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(heap_buf.as_mut_ptr()),
                &mut heap_len,
            )
        };
        if result.is_err() || heap_len == 0 {
            return None;
        }
        String::from_utf16_lossy(&heap_buf[..heap_len as usize])
    };
    Path::new(&path)
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::to_string)
}