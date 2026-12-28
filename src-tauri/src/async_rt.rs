//! 异步运行时统一入口：桌面端委托给 `tauri::async_runtime`，独立 SDK 宿主（`sayit_sdk_host`）
//! 优先复用调用方注入的 Tokio handle，否则惰性创建受限线程数的共享多线程运行时。

#[cfg(not(sayit_sdk_host))]
pub fn handle() -> tokio::runtime::Handle {
    tauri::async_runtime::handle().inner().clone()
}

#[cfg(not(sayit_sdk_host))]
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    handle().spawn(future)
}

#[cfg(not(sayit_sdk_host))]
pub fn spawn_blocking<F, R>(func: F) -> tokio::task::JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    handle().spawn_blocking(func)
}

#[cfg(not(sayit_sdk_host))]
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tauri::async_runtime::block_on(future)
}

#[cfg(sayit_sdk_host)]
mod sdk_host_rt {
    use std::cell::Cell;
    use std::future::Future;
    use std::pin::pin;
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    use std::task::{Context, Poll, Wake, Waker};

    static CONFIGURED_HANDLE: OnceLock<tokio::runtime::Handle> = OnceLock::new();
    static FALLBACK_RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

    thread_local! {
        static IN_PARKED_BLOCK_ON: Cell<bool> = const { Cell::new(false) };
    }

    pub fn configure_runtime_handle(handle: tokio::runtime::Handle) {
        let _ = CONFIGURED_HANDLE.set(handle);
    }

    fn fallback_handle() -> tokio::runtime::Handle {
        FALLBACK_RUNTIME
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .worker_threads(
                        std::thread::available_parallelism()
                            .map(|n| n.get().clamp(2, 4))
                            .unwrap_or(4),
                    )
                    .thread_name("sayit-sdk-rt")
                    .build()
                    .expect("sayit-sdk tokio runtime")
            })
            .handle()
            .clone()
    }

    pub fn handle() -> tokio::runtime::Handle {
        if let Some(configured) = CONFIGURED_HANDLE.get() {
            return configured.clone();
        }
        fallback_handle()
    }

    fn multi_thread_handle() -> tokio::runtime::Handle {
        if let Some(configured) = CONFIGURED_HANDLE.get() {
            if configured.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
                return configured.clone();
            }
        }
        fallback_handle()
    }

    pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        handle().spawn(future)
    }

    pub fn spawn_blocking<F, R>(func: F) -> tokio::task::JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        handle().spawn_blocking(func)
    }

    struct CondvarWaker {
        notified: Mutex<bool>,
        condvar: Condvar,
    }

    impl Wake for CondvarWaker {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            let mut notified = self
                .notified
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *notified = true;
            self.condvar.notify_one();
        }
    }

    fn block_on_with_condvar<F: Future>(future: F) -> F::Output {
        let state = Arc::new(CondvarWaker {
            notified: Mutex::new(false),
            condvar: Condvar::new(),
        });
        let waker = Waker::from(Arc::clone(&state));
        let mut cx = Context::from_waker(&waker);
        let mut future = pin!(future);
        loop {
            {
                let mut notified = state
                    .notified
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *notified = false;
            }
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => {
                    let mut notified = state
                        .notified
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    while !*notified {
                        notified = state
                            .condvar
                            .wait(notified)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                }
            }
        }
    }

    pub fn block_on<F: Future>(future: F) -> F::Output {
        match tokio::runtime::Handle::try_current() {
            Ok(current)
                if current.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
                    && !IN_PARKED_BLOCK_ON.with(Cell::get) =>
            {
                let target = multi_thread_handle();
                tokio::task::block_in_place(|| target.block_on(future))
            }
            Ok(_) => {
                // CurrentThread 运行时不支持 block_in_place，且同一线程内也不能再次进入
                // Tokio Runtime::block_on；挂载多线程运行时上下文并用条件变量 Waker 驱动，
                // 既能支持非 Send Future，也让其内部的定时器、I/O 与 spawn 由后台多线程运行时推进。
                let target = multi_thread_handle();
                let _enter = target.enter();
                let prev = IN_PARKED_BLOCK_ON.with(|flag| flag.replace(true));
                struct ResetGuard(bool);
                impl Drop for ResetGuard {
                    fn drop(&mut self) {
                        IN_PARKED_BLOCK_ON.with(|flag| flag.set(self.0));
                    }
                }
                let _reset = ResetGuard(prev);
                block_on_with_condvar(future)
            }
            Err(_) => handle().block_on(future),
        }
    }
}

#[cfg(sayit_sdk_host)]
pub use sdk_host_rt::{block_on, configure_runtime_handle, spawn, spawn_blocking};
#[cfg(all(sayit_sdk_host, windows))]
pub use sdk_host_rt::handle;

#[cfg(all(test, sayit_sdk_host))]
mod tests {
    use super::block_on;
    use std::rc::Rc;
    use std::time::Duration;

    #[test]
    fn block_on_inside_current_thread_runtime_handles_non_send_and_nested_futures() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let value = rt.block_on(async {
            let local = Rc::new(40usize);
            block_on(async {
                tokio::time::sleep(Duration::from_millis(5)).await;
                let inner = block_on(async {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    2usize
                });
                *local + inner
            })
        });
        assert_eq!(value, 42);
    }
}
