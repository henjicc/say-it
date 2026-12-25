//! 本地大模型推理进程。主程序经标准输入逐行发 JSON 命令，这里逐行回 JSON 结果。
//! 独立成进程：推理库与语音识别运行时各带一份 ggml，不能进同一个可执行文件；
//! 显卡驱动出错也只影响这个进程，退出即释放全部显存。

#[cfg(any(windows, target_os = "macos"))]
mod draft;
#[cfg(any(windows, target_os = "macos"))]
mod engine;

#[cfg(any(windows, target_os = "macos"))]
fn main() {
    use serde_json::{json, Value};
    use std::io::{BufRead, Write};
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Mutex};

    // 命令按到达顺序编号。让一次整理提前结束有两种情况：主程序点名取消它；
    // 或者它是边说边做的预先整理，而后面来了正式请求。正式请求之间互不打断，按顺序执行。
    let latest_final = Arc::new(AtomicU64::new(0));
    let cancel_state = Arc::new(Mutex::new((HashSet::<u64>::new(), HashSet::<u64>::new())));
    // 主程序的语音识别正在显卡上跑。预先整理每算一块就看一眼，占着就等，让识别先用：
    // 两边同时跑会把识别拖慢好几倍，而识别在松手后的关键路径上。
    let asr_on_gpu = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel::<(u64, Value)>();
    let (reader_final, reader_cancel, reader_asr) =
        (latest_final.clone(), cancel_state.clone(), asr_on_gpu.clone());
    std::thread::spawn(move || {
        use std::io::Read;
        const MAX_STDIN_LINE_BYTES: usize = 8 * 1024 * 1024;
        let mut order = 0;
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let mut limited = reader.by_ref().take((MAX_STDIN_LINE_BYTES + 1) as u64);
            let Ok(read) = limited.read_until(b'\n', &mut buf) else {
                break;
            };
            if read == 0 {
                break;
            }
            if buf.len() > MAX_STDIN_LINE_BYTES {
                // 按固定块丢弃本行剩余内容，避免无换行超长流耗尽内存或误吞下一条指令。
                if !buf.ends_with(b"\n") {
                    let mut discard = Vec::with_capacity(4096);
                    loop {
                        discard.clear();
                        let n = reader
                            .by_ref()
                            .take(4096)
                            .read_until(b'\n', &mut discard)
                            .unwrap_or(0);
                        if n == 0 || discard.ends_with(b"\n") {
                            break;
                        }
                    }
                }
                continue;
            }
            let Ok(line) = std::str::from_utf8(&buf) else {
                continue;
            };
            let Ok(command) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            order += 1;
            match command["op"].as_str() {
                Some("asrGpu") => {
                    reader_asr.store(command["busy"].as_bool() == Some(true), Ordering::SeqCst);
                    continue;
                }
                Some("cancel") => {
                    if let (Some(target), Ok(mut guard)) =
                        (command["target"].as_u64(), reader_cancel.lock())
                    {
                        // 仅登记尚未完成的请求，防止迟到 cancel 帧在集合中永久累积。
                        if guard.0.contains(&target) {
                            guard.1.insert(target);
                        }
                    }
                    continue;
                }
                Some("run") if command["speculative"].as_bool() != Some(true) => {
                    reader_final.store(order, Ordering::SeqCst);
                }
                _ => {}
            }
            if let (Some(req_id), Ok(mut guard)) = (command["id"].as_u64(), reader_cancel.lock()) {
                guard.0.insert(req_id);
            }
            if sender.send((order, command)).is_err() {
                break;
            }
        }
    });

    let mut engine: Option<engine::Engine> = None;
    for (order, command) in receiver {
        let id = command["id"].clone();
        let req_id = id.as_u64();
        let is_withdrawn = || {
            req_id.is_some_and(|id| {
                cancel_state
                    .lock()
                    .is_ok_and(|guard| guard.1.contains(&id))
            })
        };
        let result: Result<Value, String> = match command["op"].as_str() {
            Some("load") => serde_json::from_value::<engine::LoadRequest>(command)
                .map_err(|error| error.to_string())
                .and_then(|request| {
                    let started = std::time::Instant::now();
                    engine = None;
                    let loaded = engine.insert(engine::Engine::load(&request)?);
                    let vram = loaded.vram_status();
                    Ok(json!({
                        "loadMs": started.elapsed().as_millis() as u64,
                        "gpu": loaded.on_gpu(),
                        "gpuDevice": loaded.gpu_device(),
                        "gpuTotalMb": loaded.gpu_total_mb(),
                        "gpuFreeMb": loaded.gpu_free_mb(),
                        "gpuLocalUsedMb": vram.local_used_mb,
                        "gpuNonLocalUsedMb": vram.non_local_used_mb,
                        "vramReservedMb": loaded.vram_reserved_mb(),
                        "stagesMs": loaded.load_stages(),
                    }))
                }),
            Some("health") => match engine.as_ref() {
                Some(loaded) => {
                    let vram = loaded.vram_status();
                    Ok(json!({
                        "loaded": true,
                        "gpu": loaded.on_gpu(),
                        "gpuDevice": loaded.gpu_device(),
                        "gpuLocalUsedMb": vram.local_used_mb,
                        "gpuNonLocalUsedMb": vram.non_local_used_mb,
                        "vramReservedMb": loaded.vram_reserved_mb(),
                        "vramDemoted": vram.demoted,
                    }))
                }
                None => Ok(json!({ "loaded": false })),
            },
            Some("run") => serde_json::from_value::<engine::RunRequest>(command)
                .map_err(|error| error.to_string())
                .and_then(|request| {
                    let engine = engine.as_mut().ok_or("模型尚未加载")?;
                    let cancelled = || {
                        (request.speculative && latest_final.load(Ordering::SeqCst) > order)
                            || is_withdrawn()
                    };
                    let wait_turn = || {
                        while request.speculative && asr_on_gpu.load(Ordering::SeqCst) && !cancelled() {
                            std::thread::sleep(std::time::Duration::from_millis(2));
                        }
                    };
                    let outcome = engine.run(&request, &cancelled, &wait_turn)?;
                    serde_json::to_value(outcome).map_err(|error| error.to_string())
                }),
            Some("warm_prefix") => serde_json::from_value::<engine::WarmPrefixRequest>(command)
                .map_err(|error| error.to_string())
                .and_then(|request| {
                    let engine = engine.as_mut().ok_or("模型尚未加载")?;
                    let outcome = engine.warm_prefix(&request, &|| {
                        (request.speculative && latest_final.load(Ordering::SeqCst) > order)
                            || is_withdrawn()
                    })?;
                    serde_json::to_value(outcome).map_err(|error| error.to_string())
                }),
            Some("score") => serde_json::from_value::<engine::ScoreRequest>(command)
                .map_err(|error| error.to_string())
                .and_then(|request| {
                    let engine = engine.as_mut().ok_or("模型尚未加载")?;
                    let outcome = engine.score(&request, &|| {
                        (request.speculative && latest_final.load(Ordering::SeqCst) > order)
                            || is_withdrawn()
                    })?;
                    serde_json::to_value(outcome).map_err(|error| error.to_string())
                }),
            _ => Err("未知命令".into()),
        };
        if let Some(done_id) = req_id {
            if let Ok(mut guard) = cancel_state.lock() {
                guard.0.remove(&done_id);
                guard.1.remove(&done_id);
            }
        }
        let mut reply = match result {
            Ok(value) => value,
            Err(error) => json!({"error": error}),
        };
        reply["id"] = id;
        let mut stdout = std::io::stdout().lock();
        if writeln!(stdout, "{reply}").and_then(|_| stdout.flush()).is_err() {
            break;
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    eprintln!("本地大模型推理目前只支持 Windows 与 macOS");
    std::process::exit(1);
}
