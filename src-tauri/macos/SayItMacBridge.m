#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>
#import <AVFoundation/AVFoundation.h>
#import <Carbon/Carbon.h>
#import <CoreMedia/CoreMedia.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/hid/IOHIDKeys.h>
#import <IOKit/hid/IOHIDManager.h>
#import <IOKit/hid/IOHIDUsageTables.h>
#import <IOKit/hidsystem/IOHIDLib.h>
#import <IOKit/hidsystem/IOHIDParameter.h>
#import <IOKit/hidsystem/IOHIDShared.h>
#import <IOKit/hidsystem/ev_keymap.h>
#import <ImageIO/ImageIO.h>
#import <Metal/Metal.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <Vision/Vision.h>
#import <dlfcn.h>
#import <mach/mach.h>
#import <math.h>
#import <objc/message.h>
#import <objc/runtime.h>
#import <stdatomic.h>
#import <sys/sysctl.h>
#import <unistd.h>

@interface SayItNonactivatingFloatingPanel : NSPanel
@end

@implementation SayItNonactivatingFloatingPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

typedef bool (*SayItCapsLockCallback)(void *context, uint64_t flags, bool trigger);
typedef bool (*SayItFnKeyCallback)(void *context, bool pressed, uint64_t flags);
typedef bool (*SayItEscapeCallback)(void *context, bool pressed);
typedef bool (*SayItMouseSideCallback)(void *context, uint16_t vk, bool pressed, uint64_t flags, uint64_t timestamp, bool *replay);
typedef void (*SayItAudioCallback)(void *context, const float *samples, size_t count);
typedef void (*SayItAudioErrorCallback)(void *context, const char *message);
typedef void (*SayItThemeChangedCallback)(void *context);
typedef void (*SayItPermissionGrantedCallback)(void *context, uint32_t kind);
typedef void (*SayItFinalDraftObserverCallback)(void *context, int32_t eventType, const char *value);
typedef void (*SayItMouseMonitorCallback)(
    void *context,
    double x,
    double y,
    bool buttonDown,
    bool leftPressed,
    bool leftReleased,
    uint8_t clickCount
);

typedef struct {
    uint8_t *data;
    size_t length;
    uint32_t width;
    uint32_t height;
} SayItByteBuffer;

typedef struct {
    double x;
    double y;
    bool leftDown;
    bool shiftDown;
    double doubleClickMs;
} SayItInputState;

typedef struct {
    double x;
    double y;
    double width;
    double height;
} SayItRect;

static char *SayItCopyString(NSString *value) {
    if (value == nil) return NULL;
    return strdup(value.UTF8String ?: "");
}

static void SayItSetError(char **error, NSString *message) {
    if (error != NULL) *error = SayItCopyString(message ?: @"未知 macOS 原生错误");
}

static void SayItRunOnMainThread(dispatch_block_t block);

static char *SayItCopyJSON(id value, char **error) {
    NSError *jsonError = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:&jsonError];
    if (data == nil) {
        SayItSetError(error, [NSString stringWithFormat:@"编码原生结果失败：%@", jsonError.localizedDescription]);
        return NULL;
    }
    NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return SayItCopyString(json);
}

void sayit_macos_free_string(char *value) {
    free(value);
}

void sayit_macos_free_bytes(uint8_t *value) {
    free(value);
}

char *sayit_macos_preferred_language(void) {
    @autoreleasepool {
        NSArray<NSString *> *languages = [NSLocale preferredLanguages];
        NSString *first = languages.firstObject;
        if (first == nil || first.length == 0) {
            return NULL;
        }
        return SayItCopyString(first);
    }
}

bool sayit_macos_decode_audio_file(const char *path, float **samples, size_t *count, char **error) {
    if (samples == NULL || count == NULL) {
        SayItSetError(error, @"macOS 音频解码输出参数无效");
        return false;
    }
    *samples = NULL;
    *count = 0;
    if (path == NULL) {
        SayItSetError(error, @"待解码音频路径无效");
        return false;
    }

    @autoreleasepool {
        NSString *filePath = [[NSString alloc] initWithUTF8String:path];
        if (filePath == nil) {
            SayItSetError(error, @"待解码音频路径不是有效的 UTF-8");
            return false;
        }
        ExtAudioFileRef audioFile = NULL;
        OSStatus status = ExtAudioFileOpenURL((__bridge CFURLRef)[NSURL fileURLWithPath:filePath], &audioFile);
        if (status != noErr || audioFile == NULL) {
            SayItSetError(error, [NSString stringWithFormat:@"打开 macOS 原生音频失败（OSStatus %d）", (int)status]);
            return false;
        }

        AudioStreamBasicDescription clientFormat = {0};
        clientFormat.mSampleRate = 16000.0;
        clientFormat.mFormatID = kAudioFormatLinearPCM;
        clientFormat.mFormatFlags = kAudioFormatFlagsNativeFloatPacked;
        clientFormat.mBytesPerPacket = sizeof(float);
        clientFormat.mFramesPerPacket = 1;
        clientFormat.mBytesPerFrame = sizeof(float);
        clientFormat.mChannelsPerFrame = 1;
        clientFormat.mBitsPerChannel = 8 * sizeof(float);
        status = ExtAudioFileSetProperty(
            audioFile,
            kExtAudioFileProperty_ClientDataFormat,
            sizeof(clientFormat),
            &clientFormat
        );
        if (status != noErr) {
            ExtAudioFileDispose(audioFile);
            SayItSetError(error, [NSString stringWithFormat:@"配置 macOS 音频转换失败（OSStatus %d）", (int)status]);
            return false;
        }

        NSMutableData *decoded = [NSMutableData data];
        float chunk[4096];
        while (true) {
            UInt32 frames = 4096;
            AudioBufferList buffers = {0};
            buffers.mNumberBuffers = 1;
            buffers.mBuffers[0].mNumberChannels = 1;
            buffers.mBuffers[0].mDataByteSize = sizeof(chunk);
            buffers.mBuffers[0].mData = chunk;
            status = ExtAudioFileRead(audioFile, &frames, &buffers);
            if (status != noErr) break;
            if (frames == 0) break;
            [decoded appendBytes:chunk length:(NSUInteger)frames * sizeof(float)];
        }
        ExtAudioFileDispose(audioFile);
        if (status != noErr) {
            SayItSetError(error, [NSString stringWithFormat:@"macOS 原生音频解码失败（OSStatus %d）", (int)status]);
            return false;
        }
        if (decoded.length == 0) {
            SayItSetError(error, @"macOS 原生音频解码没有输出音频数据");
            return false;
        }
        float *output = malloc(decoded.length);
        if (output == NULL) {
            SayItSetError(error, @"macOS 原生音频解码内存不足");
            return false;
        }
        memcpy(output, decoded.bytes, decoded.length);
        *samples = output;
        *count = decoded.length / sizeof(float);
        return true;
    }
}

static NSArray<NSDictionary<NSPasteboardType, NSData *> *> *SayItSnapshotPasteboard(NSPasteboard *pasteboard) {
    NSMutableArray<NSDictionary<NSPasteboardType, NSData *> *> *snapshot = [NSMutableArray array];
    for (NSPasteboardItem *item in pasteboard.pasteboardItems ?: @[]) {
        NSMutableDictionary<NSPasteboardType, NSData *> *types = [NSMutableDictionary dictionary];
        for (NSPasteboardType type in item.types) {
            NSData *data = [item dataForType:type];
            if (data != nil) types[type] = [data copy];
        }
        if (types.count > 0) [snapshot addObject:types];
    }
    return snapshot;
}

static bool SayItRestorePasteboard(
    NSPasteboard *pasteboard,
    NSArray<NSDictionary<NSPasteboardType, NSData *> *> *snapshot
) {
    NSMutableArray<NSPasteboardItem *> *items = [NSMutableArray arrayWithCapacity:snapshot.count];
    for (NSDictionary<NSPasteboardType, NSData *> *types in snapshot) {
        NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
        for (NSPasteboardType type in types) {
            if (![item setData:types[type] forType:type]) return false;
        }
        // 还原原剪贴板时同样附加瞬态标记，避免遵守 nspasteboard.org 约定的剪贴板管理器把还原当成新复制重复入库。
        if (types[@"org.nspasteboard.TransientType"] == nil) {
            (void)[item setData:[NSData data] forType:@"org.nspasteboard.TransientType"];
        }
        if (types[@"org.nspasteboard.AutoGeneratedType"] == nil) {
            (void)[item setData:[NSData data] forType:@"org.nspasteboard.AutoGeneratedType"];
        }
        [items addObject:item];
    }
    // selection-hook uses the host-only preparation path so restoring temporary
    // clipboard contents does not trigger Universal Clipboard / Handoff syncing.
    [pasteboard prepareForNewContentsWithOptions:NSPasteboardContentsCurrentHostOnly];
    return items.count == 0 || [pasteboard writeObjects:items];
}

// 听写结果以延迟提供的方式放进剪贴板：有人真正读取时才交出文字，借此知道何时读完，读完再恢复
// 原剪贴板。固定等一段时间的话，系统或目标应用繁忙时会赶在目标读取之前恢复，目标读到的是旧内容，
// 文字就丢了。文字只交出一次，之后的读取拿的是缓存；不遵守临时内容约定的剪贴板管理器抢先读走时，
// 等不到目标的读取，只能等满上限再恢复。
@interface SayItPasteProvider : NSObject <NSPasteboardItemDataProvider>
@property(nonatomic, copy) NSString *text;
@property(nonatomic, strong) dispatch_semaphore_t read;
@end

@implementation SayItPasteProvider
- (void)pasteboard:(NSPasteboard *)pasteboard
              item:(NSPasteboardItem *)item
provideDataForType:(NSPasteboardType)type {
    [item setString:self.text forType:type];
    dispatch_semaphore_signal(self.read);
}
@end

static bool SayItPostPasteShortcut(char **error) {
    // 直接发送物理 Command+V，避免从后台听写线程调用只能在主队列使用的
    // Text Services Manager 键盘布局查询 API。
    const CGKeyCode commandKeyCode = 0x37;
    const CGKeyCode vKeyCode = 0x09;
    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateCombinedSessionState);
    if (source == NULL) {
        SayItSetError(error, @"无法创建 macOS 键盘事件源");
        return false;
    }

    CGEventRef commandDown = CGEventCreateKeyboardEvent(source, commandKeyCode, true);
    CGEventRef vDown = CGEventCreateKeyboardEvent(source, vKeyCode, true);
    CGEventRef vUp = CGEventCreateKeyboardEvent(source, vKeyCode, false);
    CGEventRef commandUp = CGEventCreateKeyboardEvent(source, commandKeyCode, false);
    if (commandDown == NULL || vDown == NULL || vUp == NULL || commandUp == NULL) {
        if (commandDown != NULL) CFRelease(commandDown);
        if (vDown != NULL) CFRelease(vDown);
        if (vUp != NULL) CFRelease(vUp);
        if (commandUp != NULL) CFRelease(commandUp);
        CFRelease(source);
        SayItSetError(error, @"无法创建 macOS 粘贴键盘事件");
        return false;
    }

    CGEventSetFlags(commandDown, kCGEventFlagMaskCommand);
    CGEventSetFlags(vDown, kCGEventFlagMaskCommand);
    CGEventSetFlags(vUp, kCGEventFlagMaskCommand);
    CGEventSetFlags(commandUp, 0);
    CGEventPost(kCGHIDEventTap, commandDown);
    CGEventPost(kCGHIDEventTap, vDown);
    CGEventPost(kCGHIDEventTap, vUp);
    CGEventPost(kCGHIDEventTap, commandUp);

    CFRelease(commandDown);
    CFRelease(vDown);
    CFRelease(vUp);
    CFRelease(commandUp);
    CFRelease(source);
    return true;
}

bool sayit_macos_press_return(uint32_t processId, char **error) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"模拟回车需要辅助功能权限");
        return false;
    }
    if (processId == 0) {
        SayItSetError(error, @"模拟回车的目标应用无效");
        return false;
    }
    const CGKeyCode returnKeyCode = 0x24;
    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateCombinedSessionState);
    CGEventRef keyDown = source == NULL ? NULL : CGEventCreateKeyboardEvent(source, returnKeyCode, true);
    CGEventRef keyUp = source == NULL ? NULL : CGEventCreateKeyboardEvent(source, returnKeyCode, false);
    if (source == NULL || keyDown == NULL || keyUp == NULL) {
        if (keyDown != NULL) CFRelease(keyDown);
        if (keyUp != NULL) CFRelease(keyUp);
        if (source != NULL) CFRelease(source);
        SayItSetError(error, @"无法创建 macOS 回车键事件");
        return false;
    }
    CGEventSetFlags(keyDown, 0);
    CGEventSetFlags(keyUp, 0);
    // 点击非激活悬浮球时目标应用仍持有键盘焦点；定向投递可以避免事件被
    // WebView 的鼠标处理阶段或其他前台状态变化截获。
    CGEventPostToPid((pid_t)processId, keyDown);
    CGEventPostToPid((pid_t)processId, keyUp);
    CFRelease(keyDown);
    CFRelease(keyUp);
    CFRelease(source);
    return true;
}

bool sayit_macos_wait_modifiers_released(uint32_t timeoutMs) {
    const CGEventFlags mask =
        kCGEventFlagMaskShift
        | kCGEventFlagMaskControl
        | kCGEventFlagMaskAlternate
        | kCGEventFlagMaskCommand;
    if ((CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) & mask) == 0) {
        return true;
    }
    if (timeoutMs == 0) {
        return false;
    }
    const CFAbsoluteTime deadline = CFAbsoluteTimeGetCurrent() + (double)timeoutMs / 1000.0;
    while ((CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) & mask) != 0) {
        if (CFAbsoluteTimeGetCurrent() >= deadline) {
            return false;
        }
        [NSThread sleepForTimeInterval:0.01];
    }
    return true;
}

// 剪贴板备份、延迟粘贴、还原与选区复制全部在一条后台串行队列上执行：
// 粘贴发出按键后立即唤醒调用方，还原留在队列里继续完成，后续任何剪贴板操作都会等它做完，
// 避免把临时听写文字当成原剪贴板备份下来或覆盖用户新复制的内容。
// 所有操作都可能等主线程回调或同步切回主线程，不得在主线程调用。
static dispatch_queue_t SayItClipboardQueue(void) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        queue = dispatch_queue_create(
            "com.henjicc.sayit.clipboard",
            DISPATCH_QUEUE_SERIAL_WITH_AUTORELEASE_POOL
        );
    });
    return queue;
}

void sayit_macos_wait_clipboard_restored(void) {
    if ([NSThread isMainThread]) return;
    dispatch_sync(SayItClipboardQueue(), ^{});
}

static bool SayItPastePrepareAndPost(
    NSString *value,
    SayItPasteProvider * __strong *outProvider,
    NSPasteboard * __strong *outPasteboard,
    NSArray<NSDictionary<NSPasteboardType, NSData *> *> * __strong *outSnapshot,
    NSInteger *outChangeCount,
    char **error
);

static void SayItFinishPasteRestore(
    SayItPasteProvider *provider,
    NSPasteboard *pasteboard,
    NSArray<NSDictionary<NSPasteboardType, NSData *> *> *snapshot,
    NSInteger injectedChangeCount
);

bool sayit_macos_paste_text(const char *text, char **error) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"模拟粘贴需要辅助功能权限");
        return false;
    }
    if (text == NULL) {
        SayItSetError(error, @"待粘贴文本无效");
        return false;
    }

    NSString *value = [[NSString alloc] initWithUTF8String:text];
    if (value == nil) {
        SayItSetError(error, @"待粘贴文本不是有效的 UTF-8");
        return false;
    }
    if ([NSThread isMainThread]) {
        SayItSetError(error, @"macOS 粘贴必须在后台线程执行");
        return false;
    }

    dispatch_semaphore_t posted = dispatch_semaphore_create(0);
    __block bool pasted = false;
    __block char *pasteError = NULL;
    // 准备、发键与后台还原放在同一个串行块里：发键后立刻放行调用方，还原期间继续占着队列，
    // 防止并发请求插队到发键与还原之间。
    dispatch_async(SayItClipboardQueue(), ^{
        SayItPasteProvider *provider = nil;
        NSPasteboard *pasteboard = nil;
        NSArray<NSDictionary<NSPasteboardType, NSData *> *> *snapshot = nil;
        NSInteger injectedChangeCount = 0;
        bool ok = SayItPastePrepareAndPost(
            value, &provider, &pasteboard, &snapshot, &injectedChangeCount, &pasteError
        );
        pasted = ok;
        dispatch_semaphore_signal(posted);
        if (ok) {
            SayItFinishPasteRestore(provider, pasteboard, snapshot, injectedChangeCount);
        }
    });
    dispatch_semaphore_wait(posted, DISPATCH_TIME_FOREVER);
    if (!pasted && error != NULL) {
        *error = pasteError;
    } else if (pasteError != NULL) {
        free(pasteError);
    }
    return pasted;
}

static bool SayItPastePrepareAndPost(
    NSString *value,
    SayItPasteProvider * __strong *outProvider,
    NSPasteboard * __strong *outPasteboard,
    NSArray<NSDictionary<NSPasteboardType, NSData *> *> * __strong *outSnapshot,
    NSInteger *outChangeCount,
    char **error
) {
    SayItPasteProvider *provider = [[SayItPasteProvider alloc] init];
    provider.text = value;
    provider.read = dispatch_semaphore_create(0);
    __block NSPasteboard *pasteboard = nil;
    __block NSArray<NSDictionary<NSPasteboardType, NSData *> *> *snapshot = nil;
    __block NSInteger injectedChangeCount = 0;
    __block bool clipboardReady = false;
    __block bool clipboardChangedDuringSnapshot = false;
    SayItRunOnMainThread(^{
        pasteboard = NSPasteboard.generalPasteboard;
        NSInteger sourceChangeCount = pasteboard.changeCount;
        snapshot = SayItSnapshotPasteboard(pasteboard);
        if (pasteboard.changeCount != sourceChangeCount) {
            clipboardChangedDuringSnapshot = true;
            return;
        }
        // 只留在本机，不经通用剪贴板同步到其他设备；按 nspasteboard.org 的约定标成临时内容，
        // 遵守该约定的剪贴板管理器既不读取，也不把听写结果记进历史。
        [pasteboard prepareForNewContentsWithOptions:NSPasteboardContentsCurrentHostOnly];
        NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
        clipboardReady = [item setDataProvider:provider forTypes:@[NSPasteboardTypeString]]
            && [item setData:[NSData data] forType:@"org.nspasteboard.TransientType"]
            && [item setData:[NSData data] forType:@"org.nspasteboard.AutoGeneratedType"]
            && [pasteboard writeObjects:@[item]];
        injectedChangeCount = pasteboard.changeCount;
    });
    if (clipboardChangedDuringSnapshot) {
        SayItSetError(error, @"剪贴板在准备粘贴时已被更新，请重试");
        return false;
    }
    if (!clipboardReady) {
        SayItRunOnMainThread(^{
            if (pasteboard.changeCount == injectedChangeCount) {
                SayItRestorePasteboard(pasteboard, snapshot);
            }
        });
        SayItSetError(error, @"写入 macOS 剪贴板失败");
        return false;
    }

    if (!SayItPostPasteShortcut(error)) {
        SayItRunOnMainThread(^{
            if (pasteboard.changeCount == injectedChangeCount) {
                SayItRestorePasteboard(pasteboard, snapshot);
            }
        });
        return false;
    }

    *outProvider = provider;
    *outPasteboard = pasteboard;
    *outSnapshot = snapshot;
    *outChangeCount = injectedChangeCount;
    return true;
}

static void SayItFinishPasteRestore(
    SayItPasteProvider *provider,
    NSPasteboard *pasteboard,
    NSArray<NSDictionary<NSPasteboardType, NSData *> *> *snapshot,
    NSInteger injectedChangeCount
) {
    // 读取回调在主线程上执行，这里在后台串行队列等。读完后再留一点余量，让目标读完同一次粘贴里的
    // 其余类型；一直没人读（焦点不在输入框等）时最多等 1.5 秒。
    // 期间用户或其他应用主动修改了剪贴板时 changeCount 会变化，不能用旧快照覆盖对方的新内容。
    if (dispatch_semaphore_wait(
            provider.read, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.5 * NSEC_PER_SEC))) == 0) {
        [NSThread sleepForTimeInterval:0.1];
    }
    __block bool restored = true;
    SayItRunOnMainThread(^{
        if (pasteboard.changeCount == injectedChangeCount) {
            restored = SayItRestorePasteboard(pasteboard, snapshot);
        }
    });
    if (!restored) {
        fprintf(stderr, "[macos-clipboard] 恢复 macOS 剪贴板失败\n");
    }
}

static bool SayItPostUnicodeChunk(CGEventSourceRef source, NSString *value, NSRange range) {
    UniChar *characters = malloc(range.length * sizeof(UniChar));
    if (characters == NULL) return false;
    [value getCharacters:characters range:range];

    CGEventRef keyDown = CGEventCreateKeyboardEvent(source, 0, true);
    CGEventRef keyUp = CGEventCreateKeyboardEvent(source, 0, false);
    if (keyDown == NULL || keyUp == NULL) {
        if (keyDown != NULL) CFRelease(keyDown);
        if (keyUp != NULL) CFRelease(keyUp);
        free(characters);
        return false;
    }
    CGEventSetFlags(keyDown, 0);
    CGEventSetFlags(keyUp, 0);
    CGEventKeyboardSetUnicodeString(keyDown, range.length, characters);
    CGEventPost(kCGHIDEventTap, keyDown);
    CGEventPost(kCGHIDEventTap, keyUp);
    CFRelease(keyDown);
    CFRelease(keyUp);
    free(characters);
    return true;
}

bool sayit_macos_type_text(const char *text, char **error) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"逐字输入需要辅助功能权限");
        return false;
    }
    if (text == NULL) {
        SayItSetError(error, @"待输入文本无效");
        return false;
    }
    NSString *value = [[NSString alloc] initWithUTF8String:text];
    if (value == nil) {
        SayItSetError(error, @"待输入文本不是有效的 UTF-8");
        return false;
    }
    if (value.length == 0) return true;

    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateCombinedSessionState);
    if (source == NULL) {
        SayItSetError(error, @"无法创建 macOS 文字输入事件源");
        return false;
    }

    // Quartz 使用 UTF-16；按组合字符边界分批，既避免拆开 emoji/代理对，也避免部分
    // 应用丢弃单个事件里过长的 Unicode 文本。
    const NSUInteger maxChunkLength = 32;
    NSUInteger cursor = 0;
    NSRange chunk = NSMakeRange(0, 0);
    bool success = true;
    while (cursor < value.length) {
        NSRange character = [value rangeOfComposedCharacterSequenceAtIndex:cursor];
        if (chunk.length > 0 && NSMaxRange(character) - chunk.location > maxChunkLength) {
            if (!SayItPostUnicodeChunk(source, value, chunk)) {
                success = false;
                break;
            }
            chunk = NSMakeRange(character.location, 0);
        }
        if (chunk.length == 0) chunk.location = character.location;
        chunk.length = NSMaxRange(character) - chunk.location;
        cursor = NSMaxRange(character);
    }
    if (success && chunk.length > 0) success = SayItPostUnicodeChunk(source, value, chunk);
    CFRelease(source);

    if (!success) {
        SayItSetError(error, @"创建 macOS Unicode 输入事件失败");
        return false;
    }
    return true;
}

static void SayItRunOnMainThread(dispatch_block_t block) {
    if (NSThread.isMainThread) {
        block();
    } else {
        dispatch_sync(dispatch_get_main_queue(), block);
    }
}

enum {
    SayItContextOcrAccessibilityPermission = 1u << 0,
    SayItContextOcrScreenCapturePermission = 1u << 1,
};

enum {
    SayItPermissionHelperKindAccessibility = 1,
    SayItPermissionHelperKindInputMonitoring = 2,
    SayItPermissionHelperKindScreenRecording = 3,
};

static void SayItNotifyPermissionChanged(uint32_t kind);

static bool SayItAccessibilityAccess(bool request) {
    __block bool trusted = false;
    SayItRunOnMainThread(^{
        trusted = AXIsProcessTrusted();
        if (request && !trusted) {
            NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
            (void)AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
            // 申请函数只负责触发系统设置提示；必须再次检查，不能把“已提示”当成“已授权”。
            trusted = AXIsProcessTrusted();
        }
    });
    return trusted;
}

static bool SayItScreenCaptureAccess(bool request) {
    if (CGPreflightScreenCaptureAccess()) return true;
    if (request) {
        // CGRequestScreenCaptureAccess 在未决态会弹出系统授权框并同步等待响应，必须在后台队列异步触发，
        // 避免阻塞主线程导致系统设置跳转与贴边拖拽小窗被挂起。
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            if (!CGPreflightScreenCaptureAccess()) {
                (void)CGRequestScreenCaptureAccess();
                SayItNotifyPermissionChanged(SayItPermissionHelperKindScreenRecording);
            }
        });
    }
    return CGPreflightScreenCaptureAccess();
}

static uint32_t SayItContextOcrPermissionBits(bool request) {
    uint32_t bits = 0;
    if (SayItAccessibilityAccess(request)) bits |= SayItContextOcrAccessibilityPermission;
    if (SayItScreenCaptureAccess(request)) bits |= SayItContextOcrScreenCapturePermission;
    return bits;
}

uint32_t sayit_macos_context_ocr_permissions(bool request) {
    return SayItContextOcrPermissionBits(request);
}

/// 申请一次屏幕录制：没申请过的进程不会出现在系统设置的列表里。
void sayit_macos_request_screen_capture(void) {
    (void)SayItScreenCaptureAccess(true);
}

bool sayit_macos_accessibility_permission(bool request) {
    return SayItAccessibilityAccess(request);
}

static char *SayItCopySelectionTextLocked(uint32_t processId, char **error) {
    NSRunningApplication *frontmost = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (processId == 0 || frontmost.processIdentifier != (pid_t)processId) {
        SayItSetError(error, @"当前前台应用与选区来源不一致");
        return NULL;
    }

    __block NSPasteboard *pasteboard = nil;
    __block NSArray<NSDictionary<NSPasteboardType, NSData *> *> *snapshot = nil;
    __block NSInteger temporaryChangeCount = 0;
    SayItRunOnMainThread(^{
        pasteboard = NSPasteboard.generalPasteboard;
        NSInteger sourceChangeCount = pasteboard.changeCount;
        snapshot = SayItSnapshotPasteboard(pasteboard);
        if (pasteboard.changeCount == sourceChangeCount) {
            [pasteboard clearContents];
            temporaryChangeCount = pasteboard.changeCount;
        }
    });
    if (pasteboard == nil || snapshot == nil || temporaryChangeCount == 0) {
        SayItSetError(error, @"备份 macOS 剪贴板失败");
        return NULL;
    }

    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateCombinedSessionState);
    const CGKeyCode commandKeyCode = 0x37;
    const CGKeyCode cKeyCode = 0x08;
    CGEventRef commandDown = source == NULL ? NULL : CGEventCreateKeyboardEvent(source, commandKeyCode, true);
    CGEventRef cDown = source == NULL ? NULL : CGEventCreateKeyboardEvent(source, cKeyCode, true);
    CGEventRef cUp = source == NULL ? NULL : CGEventCreateKeyboardEvent(source, cKeyCode, false);
    CGEventRef commandUp = source == NULL ? NULL : CGEventCreateKeyboardEvent(source, commandKeyCode, false);
    if (source == NULL || commandDown == NULL || cDown == NULL || cUp == NULL || commandUp == NULL) {
        if (commandDown != NULL) CFRelease(commandDown);
        if (cDown != NULL) CFRelease(cDown);
        if (cUp != NULL) CFRelease(cUp);
        if (commandUp != NULL) CFRelease(commandUp);
        if (source != NULL) CFRelease(source);
        SayItRunOnMainThread(^{
            if (pasteboard.changeCount == temporaryChangeCount) SayItRestorePasteboard(pasteboard, snapshot);
        });
        SayItSetError(error, @"无法创建 macOS 复制选区事件");
        return NULL;
    }
    CGEventSetFlags(commandDown, kCGEventFlagMaskCommand);
    CGEventSetFlags(cDown, kCGEventFlagMaskCommand);
    CGEventSetFlags(cUp, kCGEventFlagMaskCommand);
    CGEventPost(kCGHIDEventTap, commandDown);
    CGEventPost(kCGHIDEventTap, cDown);
    CGEventPost(kCGHIDEventTap, cUp);
    CGEventPost(kCGHIDEventTap, commandUp);
    CFRelease(commandDown);
    CFRelease(cDown);
    CFRelease(cUp);
    CFRelease(commandUp);
    CFRelease(source);

    [NSThread sleepForTimeInterval:0.12];
    __block NSString *selected = nil;
    __block NSInteger copiedChangeCount = 0;
    __block bool restored = true;
    __block bool clipboardWasChangedByUser = false;
    SayItRunOnMainThread(^{
        copiedChangeCount = pasteboard.changeCount;
        if (copiedChangeCount > temporaryChangeCount) {
            selected = [pasteboard stringForType:NSPasteboardTypeString];
        }
    });
    [NSThread sleepForTimeInterval:0.04];
    SayItRunOnMainThread(^{
        if (pasteboard.changeCount == copiedChangeCount) {
            restored = SayItRestorePasteboard(pasteboard, snapshot);
        } else {
            clipboardWasChangedByUser = true;
        }
    });
    NSRunningApplication *currentFrontmost = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (clipboardWasChangedByUser) {
        SayItSetError(error, @"复制选区期间剪贴板被用户修改，已保留用户的新内容并放弃本次结果");
        return NULL;
    }
    if (!restored) {
        SayItSetError(error, @"恢复 macOS 剪贴板失败");
        return NULL;
    }
    if (currentFrontmost.processIdentifier != (pid_t)processId) {
        SayItSetError(error, @"复制选区期间前台应用已变化，已放弃本次结果");
        return NULL;
    }
    if (selected.length == 0) {
        SayItSetError(error, @"当前应用没有可复制的文本选区");
        return NULL;
    }
    return SayItCopyString(selected);
}

char *sayit_macos_copy_selection_text(uint32_t processId, char **error) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"复制当前选区需要辅助功能权限");
        return NULL;
    }
    if ([NSThread isMainThread]) {
        SayItSetError(error, @"复制当前选区必须在后台线程执行");
        return NULL;
    }
    __block char *copied = NULL;
    dispatch_sync(SayItClipboardQueue(), ^{
        copied = SayItCopySelectionTextLocked(processId, error);
    });
    return copied;
}

char *sayit_macos_system_fonts_json(char **error) {
    __block NSArray<NSString *> *families = nil;
    SayItRunOnMainThread(^{
        families = [NSFontManager.sharedFontManager.availableFontFamilies
            sortedArrayUsingSelector:@selector(localizedCaseInsensitiveCompare:)];
    });
    if (families == nil) {
        SayItSetError(error, @"macOS 没有返回可用字体列表");
        return NULL;
    }
    return SayItCopyJSON(families, error);
}

bool sayit_macos_volume_available_capacity(
    const char *path,
    uint64_t *capacity,
    char **error
) {
    if (path == NULL || capacity == NULL) {
        SayItSetError(error, @"macOS 磁盘容量查询参数无效");
        return false;
    }
    NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:YES relativeToURL:nil];
    if (url == nil) {
        SayItSetError(error, @"无法解析 macOS 数据目录路径");
        return false;
    }

    NSError *capacityError = nil;
    NSNumber *available = nil;
    if (![url getResourceValue:&available
                        forKey:NSURLVolumeAvailableCapacityForImportantUsageKey
                         error:&capacityError] || available == nil) {
        capacityError = nil;
        if (![url getResourceValue:&available
                            forKey:NSURLVolumeAvailableCapacityKey
                             error:&capacityError] || available == nil) {
            SayItSetError(error, [NSString stringWithFormat:@"读取 macOS 磁盘剩余空间失败：%@",
                capacityError.localizedDescription ?: @"未知错误"]);
            return false;
        }
    }
    long long value = available.longLongValue;
    if (value < 0) {
        SayItSetError(error, @"macOS 返回了无效的磁盘剩余空间");
        return false;
    }
    *capacity = (uint64_t)value;
    return true;
}

/// 输入监控（读取原始键盘事件）是否已授权；只查询，不弹授权。
bool sayit_macos_input_monitoring_granted(void) {
    return IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) == kIOHIDAccessTypeGranted;
}

/// 申请一次输入监控：没申请过的进程不会出现在系统设置的列表里。
/// IOHIDRequestAccess 在未决态会同步等待系统询问框，放到后台队列异步触发以避免阻塞主线程。
void sayit_macos_request_input_monitoring(void) {
    if (IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) == kIOHIDAccessTypeGranted) {
        return;
    }
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        if (IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) != kIOHIDAccessTypeGranted) {
            (void)IOHIDRequestAccess(kIOHIDRequestTypeListenEvent);
            SayItNotifyPermissionChanged(SayItPermissionHelperKindInputMonitoring);
        }
    });
}

/// 麦克风授权状态，取值同 AVAuthorizationStatus；只查询，不弹授权。
int sayit_macos_microphone_status(void) {
    return (int)[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
}

/// 麦克风是否已允许；尚未决定时弹出系统授权并等待用户作答，所以不能在主线程调用。
bool sayit_macos_microphone_access(void) {
    AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
    if (status != AVAuthorizationStatusNotDetermined) {
        return status == AVAuthorizationStatusAuthorized;
    }
    dispatch_semaphore_t answered = dispatch_semaphore_create(0);
    __block BOOL allowed = NO;
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
        allowed = granted;
        dispatch_semaphore_signal(answered);
        SayItNotifyPermissionChanged(0);
    }];
    dispatch_semaphore_wait(answered, DISPATCH_TIME_FOREVER);
    return allowed;
}

/// 现在不用换出就能给新程序的内存：空闲、可丢弃的文件缓存与可清除页。读不到时为 0。
static uint64_t SayItAvailableMemory(void) {
    vm_statistics64_data_t stats;
    mach_msg_type_number_t count = HOST_VM_INFO64_COUNT;
    if (host_statistics64(mach_host_self(), HOST_VM_INFO64, (host_info64_t)&stats, &count) != KERN_SUCCESS) return 0;
    uint64_t pages = (uint64_t)stats.free_count + stats.inactive_count + stats.purgeable_count + stats.speculative_count;
    return pages * vm_page_size;
}

/// 没有 Metal 设备时 gpuName 为 NULL、workingSet 为 0。
void sayit_macos_hardware(
    uint64_t *memory,
    uint64_t *availableMemory,
    char **gpuName,
    uint64_t *workingSet,
    bool *unifiedMemory
) {
    @autoreleasepool {
        *memory = NSProcessInfo.processInfo.physicalMemory;
        *availableMemory = SayItAvailableMemory();
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        *gpuName = device == nil ? NULL : SayItCopyString(device.name);
        // 显卡一次能常驻的内存上限；统一内存的 Mac 上它就是本地模型实际可用的「显存」。
        *workingSet = device == nil ? 0 : device.recommendedMaxWorkingSetSize;
        *unifiedMemory = device != nil && device.hasUnifiedMemory;
    }
}

static _Atomic int32_t gSayItMemoryPressureLevel = 0;

static bool SayItReadSysctlMemoryPressureLevel(int32_t *outLevel) {
    int32_t rawLevel = 0;
    size_t size = sizeof(rawLevel);
    if (sysctlbyname("kern.memorystatus_vm_pressure_level", &rawLevel, &size, NULL, 0) != 0) {
        return false;
    }
    // macOS kern.memorystatus_vm_pressure_level: 1=NORMAL, 2=WARN, 4=CRITICAL
    if (rawLevel >= 4) {
        *outLevel = 2;
    } else if (rawLevel >= 2) {
        *outLevel = 1;
    } else {
        *outLevel = 0;
    }
    return true;
}

/// 懒初始化内核内存压力事件源，返回当前系统内存压力等级：0=正常，1=警告，2=严重。
int32_t sayit_macos_memory_pressure_level(void) {
    static dispatch_once_t onceToken;
    static dispatch_source_t pressureSource = nil;
    dispatch_once(&onceToken, ^{
        int32_t initialLevel = 0;
        if (SayItReadSysctlMemoryPressureLevel(&initialLevel)) {
            gSayItMemoryPressureLevel = initialLevel;
        }
        pressureSource = dispatch_source_create(
            DISPATCH_SOURCE_TYPE_MEMORYPRESSURE,
            0,
            DISPATCH_MEMORYPRESSURE_NORMAL | DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL,
            dispatch_get_global_queue(QOS_CLASS_UTILITY, 0)
        );
        if (pressureSource != nil) {
            dispatch_source_set_event_handler(pressureSource, ^{
                // GCD 回调会将期间合并的事件按位或返回（如 WARN|NORMAL）；直接回查内核实时等级避免锁死在旧警告态。
                int32_t liveLevel = 0;
                if (SayItReadSysctlMemoryPressureLevel(&liveLevel)) {
                    gSayItMemoryPressureLevel = liveLevel;
                    return;
                }
                unsigned long flags = dispatch_source_get_data(pressureSource);
                if (flags & DISPATCH_MEMORYPRESSURE_CRITICAL) {
                    gSayItMemoryPressureLevel = 2;
                } else if (flags & DISPATCH_MEMORYPRESSURE_WARN) {
                    gSayItMemoryPressureLevel = 1;
                } else {
                    gSayItMemoryPressureLevel = 0;
                }
            });
            dispatch_resume(pressureSource);
        }
    });
    return gSayItMemoryPressureLevel;
}

static NSScreen *SayItIndicatorScreen(NSWindow *window) {
    // mainScreen 对应当前拥有键盘焦点窗口所在屏幕；全局快捷键触发时就是用户正在听写的应用。
    // 回退到悬浮窗当前屏幕，最后才使用主显示器。
    return NSScreen.mainScreen ?: window.screen ?: NSScreen.screens.firstObject;
}

bool sayit_macos_place_indicator_window(
    void *nsWindow,
    double width,
    double height,
    int32_t anchor,
    double offsetY,
    char **error
) {
    if (nsWindow == NULL || width <= 0 || height <= 0) {
        SayItSetError(error, @"macOS 悬浮窗口定位参数无效");
        return false;
    }
    __block bool success = false;
    SayItRunOnMainThread(^{
        NSWindow *window = (__bridge NSWindow *)nsWindow;
        NSScreen *screen = SayItIndicatorScreen(window);
        if (screen == nil) return;
        NSRect frame = screen.frame;
        NSRect visible = screen.visibleFrame;
        CGFloat x;
        CGFloat y;
        if (anchor == 0) {
            x = NSMidX(visible) - width / 2.0;
            y = NSMaxY(visible) - height - offsetY;
        } else if (anchor == 1) {
            x = NSMidX(visible) - width / 2.0;
            // 正 offset 与其他平台保持一致：视觉上向屏幕下方移动。
            y = NSMidY(visible) - height / 2.0 - offsetY;
        } else {
            // 底部 Dock 会抬高 visibleFrame 的下边缘，按该边缘自动适配 Dock 大小。
            // Dock 在左/右侧时，下边缘没有被占用，因此水平居中和底部锚点都按完整屏幕计算。
            BOOL hasBottomInset = NSMinY(visible) > NSMinY(frame) + 0.5;
            CGFloat bottomEdge = hasBottomInset ? NSMinY(visible) : NSMinY(frame);
            x = NSMidX(frame) - width / 2.0;
            y = bottomEdge + offsetY;
        }
        [window setFrame:NSMakeRect(x, y, width, height) display:NO];
        success = true;
    });
    if (!success) SayItSetError(error, @"macOS 没有可用的显示器");
    return success;
}

bool sayit_macos_indicator_visible_screen_size(
    void *nsWindow,
    double *width,
    double *height,
    char **error
) {
    if (nsWindow == NULL || width == NULL || height == NULL) {
        SayItSetError(error, @"macOS 可用屏幕区域参数无效");
        return false;
    }
    __block bool success = false;
    __block NSSize size = NSZeroSize;
    SayItRunOnMainThread(^{
        NSWindow *window = (__bridge NSWindow *)nsWindow;
        NSScreen *screen = SayItIndicatorScreen(window);
        if (screen == nil) return;
        size = screen.visibleFrame.size;
        success = true;
    });
    if (!success) {
        SayItSetError(error, @"macOS 没有可用的显示器");
        return false;
    }
    *width = size.width;
    *height = size.height;
    return true;
}

bool sayit_macos_configure_floating_orb_window(void *nsWindow, bool nonactivating, char **error) {
    if (nsWindow == NULL) {
        SayItSetError(error, @"macOS 悬浮球窗口参数无效");
        return false;
    }
    SayItRunOnMainThread(^{
        NSWindow *window = (__bridge NSWindow *)nsWindow;
        if (nonactivating && object_getClass(window) != SayItNonactivatingFloatingPanel.class) {
            object_setClass(window, SayItNonactivatingFloatingPanel.class);
            window.styleMask = NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel;
            NSPanel *panel = (NSPanel *)window;
            panel.floatingPanel = YES;
            panel.becomesKeyOnlyIfNeeded = YES;
        }
        window.level = NSStatusWindowLevel;
        window.collectionBehavior = window.collectionBehavior
            | NSWindowCollectionBehaviorCanJoinAllSpaces
            | NSWindowCollectionBehaviorFullScreenAuxiliary
            | NSWindowCollectionBehaviorStationary
            | NSWindowCollectionBehaviorIgnoresCycle;
        window.hidesOnDeactivate = NO;
        // 非激活面板默认不会收到 mouseMoved:，WKWebView 里的 CSS :hover 因此
        // 只能靠"按下拖动"时顺带的 mouseDragged 事件才会短暂触发，松开后又
        // 没有新的鼠标事件把它清掉，看起来就是"悬停没反应、拖一下就变蓝、
        // 松手后一直蓝"。开启这个开关让窗口持续收到鼠标移动事件即可。
        window.acceptsMouseMovedEvents = YES;
    });
    return true;
}

bool sayit_macos_floating_orb_owns_pointer_event(void *nsWindow) {
    if (nsWindow == NULL) return false;
    __block bool ownsPointerEvent = false;
    SayItRunOnMainThread(^{
        NSWindow *window = (__bridge NSWindow *)nsWindow;
        // NSApp.currentEvent is the last event dispatched by AppKit, not necessarily an event
        // that is still being handled. Keeping it in this hit test makes one click on the orb
        // suppress every later global mouse gesture until another application event arrives.
        ownsPointerEvent = NSPointInRect(NSEvent.mouseLocation, window.frame);
    });
    return ownsPointerEvent;
}

bool sayit_macos_pointer_is_over_dock(void) {
    __block bool overDock = false;
    SayItRunOnMainThread(^{
        NSPoint point = NSEvent.mouseLocation;
        NSScreen *targetScreen = nil;
        for (NSScreen *screen in NSScreen.screens) {
            if (NSPointInRect(point, screen.frame)) {
                targetScreen = screen;
                break;
            }
        }
        if (targetScreen == nil) return;

        NSDictionary *preferences =
            [NSUserDefaults.standardUserDefaults persistentDomainForName:@"com.apple.dock"];
        NSString *orientation = preferences[@"orientation"];
        if (![orientation isKindOfClass:NSString.class]) orientation = @"bottom";
        BOOL autoHide = [preferences[@"autohide"] boolValue];
        CGFloat tileSize = [preferences[@"tilesize"] doubleValue];
        CGFloat largeSize = [preferences[@"largesize"] doubleValue];
        CGFloat autoHideDepth = MAX(72.0, MAX(tileSize, largeSize) + 24.0);
        NSRect frame = targetScreen.frame;
        NSRect visible = targetScreen.visibleFrame;

        if ([orientation isEqualToString:@"left"]) {
            CGFloat occupied = MAX(0.0, NSMinX(visible) - NSMinX(frame));
            CGFloat depth = MAX(occupied, autoHide ? autoHideDepth : 0.0);
            overDock = point.x <= NSMinX(frame) + depth;
        } else if ([orientation isEqualToString:@"right"]) {
            CGFloat occupied = MAX(0.0, NSMaxX(frame) - NSMaxX(visible));
            CGFloat depth = MAX(occupied, autoHide ? autoHideDepth : 0.0);
            overDock = point.x >= NSMaxX(frame) - depth;
        } else {
            CGFloat occupied = MAX(0.0, NSMinY(visible) - NSMinY(frame));
            CGFloat depth = MAX(occupied, autoHide ? autoHideDepth : 0.0);
            overDock = point.y <= NSMinY(frame) + depth;
        }
    });
    return overDock;
}

static NSDictionary *SayItWindowInfoForApplication(NSRunningApplication *application, CGWindowID targetWindowId) {
    if (application == nil || application.processIdentifier <= 0) return nil;
    CFArrayRef rawWindows = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID
    );
    NSArray *windows = CFBridgingRelease(rawWindows);
    NSDictionary *selected = nil;
    for (NSDictionary *window in windows) {
        NSNumber *ownerPid = window[(id)kCGWindowOwnerPID];
        NSNumber *layer = window[(id)kCGWindowLayer];
        NSNumber *alpha = window[(id)kCGWindowAlpha];
        NSNumber *windowId = window[(id)kCGWindowNumber];
        NSDictionary *bounds = window[(id)kCGWindowBounds];
        if (ownerPid.intValue != application.processIdentifier || layer.intValue != 0 || alpha.doubleValue <= 0) continue;
        if (targetWindowId != 0 && windowId.unsignedIntValue != targetWindowId) continue;
        if ([bounds[@"Width"] doubleValue] < 2 || [bounds[@"Height"] doubleValue] < 2) continue;
        selected = window;
        break;
    }
    if (selected == nil) return nil;
    NSString *processName = application.executableURL.lastPathComponent ?: application.localizedName ?: @"";
    NSString *appName = application.localizedName ?: processName.stringByDeletingPathExtension;
    NSString *title = selected[(id)kCGWindowName];
    return @{
        @"windowId": selected[(id)kCGWindowNumber] ?: @0,
        @"processId": @(application.processIdentifier),
        @"processName": processName,
        @"appName": appName,
        @"bundleId": application.bundleIdentifier ?: [NSNull null],
        @"windowTitle": title ?: [NSNull null],
    };
}

bool sayit_macos_input_state(SayItInputState *output) {
    if (output == NULL) return false;
    CGEventRef event = CGEventCreate(NULL);
    if (event == NULL) return false;
    CGPoint location = CGEventGetLocation(event);
    CFRelease(event);

    double doubleClickSeconds = 0.5;
    CFPropertyListRef threshold = CFPreferencesCopyAppValue(
        CFSTR("com.apple.mouse.doubleClickThreshold"),
        kCFPreferencesAnyApplication
    );
    if (threshold != NULL) {
        if (CFGetTypeID(threshold) == CFNumberGetTypeID()) {
            double parsed = 0.0;
            if (CFNumberGetValue((CFNumberRef)threshold, kCFNumberDoubleType, &parsed)
                && isfinite(parsed) && parsed >= 0.1 && parsed <= 2.0) {
                doubleClickSeconds = parsed;
            }
        }
        CFRelease(threshold);
    }

    output->x = location.x;
    output->y = location.y;
    output->leftDown = CGEventSourceButtonState(
        kCGEventSourceStateCombinedSessionState,
        kCGMouseButtonLeft
    );
    output->shiftDown = (CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState)
        & kCGEventFlagMaskShift) != 0;
    output->doubleClickMs = doubleClickSeconds * 1000.0;
    return true;
}

bool sayit_macos_point_over_own_window(double x, double y) {
    @autoreleasepool {
        CFArrayRef rawWindows = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID
        );
        NSArray *windows = CFBridgingRelease(rawWindows);
        pid_t ownPid = NSProcessInfo.processInfo.processIdentifier;
        CGPoint point = CGPointMake(x, y);
        for (NSDictionary *window in windows) {
            NSNumber *ownerPid = window[(id)kCGWindowOwnerPID];
            NSNumber *alpha = window[(id)kCGWindowAlpha];
            NSDictionary *boundsDict = window[(id)kCGWindowBounds];
            if (ownerPid == nil || alpha.doubleValue <= 0) continue;
            CGRect bounds = CGRectZero;
            if (boundsDict == nil || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)boundsDict, &bounds)) {
                continue;
            }
            if (bounds.size.width < 2.0 || bounds.size.height < 2.0) continue;
            if (!CGRectContainsPoint(bounds, point)) continue;
            return (pid_t)ownerPid.intValue == ownPid;
        }
        return false;
    }
}

char *sayit_macos_window_at_point_json(double x, double y, char **error) {
    @autoreleasepool {
        CFArrayRef rawWindows = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID
        );
        NSArray *windows = CFBridgingRelease(rawWindows);
        pid_t ownPid = NSProcessInfo.processInfo.processIdentifier;
        CGPoint point = CGPointMake(x, y);
        for (NSDictionary *window in windows) {
            NSNumber *ownerPid = window[(id)kCGWindowOwnerPID];
            NSNumber *layer = window[(id)kCGWindowLayer];
            NSNumber *alpha = window[(id)kCGWindowAlpha];
            NSDictionary *boundsDict = window[(id)kCGWindowBounds];
            if (ownerPid == nil || layer.intValue != 0 || alpha.doubleValue <= 0) continue;
            CGRect bounds = CGRectZero;
            if (boundsDict == nil || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)boundsDict, &bounds)) {
                continue;
            }
            if (bounds.size.width < 2.0 || bounds.size.height < 2.0) continue;
            if (!CGRectContainsPoint(bounds, point)) continue;

            pid_t pid = (pid_t)ownerPid.intValue;
            if (pid <= 0 || pid == ownPid) {
                SayItSetError(error, @"光标位于本应用窗口上");
                return NULL;
            }
            NSRunningApplication *application =
                [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
            if (application == nil) {
                SayItSetError(error, @"未找到光标下的目标应用");
                return NULL;
            }
            NSString *processName = application.executableURL.lastPathComponent ?: application.localizedName ?: @"";
            NSString *appName = application.localizedName ?: processName.stringByDeletingPathExtension;
            NSString *title = window[(id)kCGWindowName];
            return SayItCopyJSON(@{
                @"windowId": window[(id)kCGWindowNumber] ?: @0,
                @"processId": @(pid),
                @"processName": processName,
                @"appName": appName,
                @"bundleId": application.bundleIdentifier ?: [NSNull null],
                @"windowTitle": title ?: [NSNull null],
                @"bounds": @{
                    @"x": @(bounds.origin.x),
                    @"y": @(bounds.origin.y),
                    @"width": @(bounds.size.width),
                    @"height": @(bounds.size.height),
                },
            }, error);
        }
        SayItSetError(error, @"光标位置下没有可识别的应用窗口");
        return NULL;
    }
}

char *sayit_macos_frontmost_window_json(char **error) {
    @autoreleasepool {
        NSRunningApplication *application = NSWorkspace.sharedWorkspace.frontmostApplication;
        if (application == nil || application.processIdentifier == NSProcessInfo.processInfo.processIdentifier) {
            SayItSetError(error, @"未找到其他前台应用");
            return NULL;
        }
        NSDictionary *window = SayItWindowInfoForApplication(application, 0);
        if (window == nil) {
            SayItSetError(error, @"前台应用没有可捕获的屏幕窗口");
            return NULL;
        }
        return SayItCopyJSON(window, error);
    }
}

bool sayit_macos_activate_application(uint32_t processId, char **error) {
    @autoreleasepool {
        NSRunningApplication *application =
            [NSRunningApplication runningApplicationWithProcessIdentifier:(pid_t)processId];
        if (application == nil || application.terminated) {
            SayItSetError(error, @"听写开始时的目标应用已经退出");
            return false;
        }
        if (![application activateWithOptions:0]) {
            SayItSetError(error, @"无法重新激活听写开始时的目标应用");
            return false;
        }
        return true;
    }
}

char *sayit_macos_top_external_window_json(char **error) {
    @autoreleasepool {
        CFArrayRef rawWindows = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID
        );
        NSArray *windows = CFBridgingRelease(rawWindows);
        pid_t ownPid = getpid();
        for (NSDictionary *window in windows) {
            NSNumber *ownerPid = window[(id)kCGWindowOwnerPID];
            NSNumber *layer = window[(id)kCGWindowLayer];
            NSNumber *alpha = window[(id)kCGWindowAlpha];
            NSNumber *windowId = window[(id)kCGWindowNumber];
            NSDictionary *boundsDict = window[(id)kCGWindowBounds];
            if (ownerPid == nil || layer == nil || alpha == nil || windowId == nil) continue;
            pid_t pid = (pid_t)ownerPid.intValue;
            if (pid <= 0 || pid == ownPid) continue;
            if (layer.intValue != 0 || alpha.doubleValue <= 0.0 || windowId.unsignedIntValue == 0) continue;
            CGRect bounds = CGRectZero;
            if (boundsDict == nil
                || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)boundsDict, &bounds)) {
                continue;
            }
            if (!isfinite(bounds.size.width) || !isfinite(bounds.size.height)
                || bounds.size.width < 16.0 || bounds.size.height < 16.0) {
                continue;
            }
            NSRunningApplication *application =
                [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
            if (application == nil || application.activationPolicy != NSApplicationActivationPolicyRegular) {
                continue;
            }
            NSString *processName = application.executableURL.lastPathComponent ?: application.localizedName ?: @"";
            NSString *appName = application.localizedName ?: processName.stringByDeletingPathExtension;
            NSString *title = window[(id)kCGWindowName];
            return SayItCopyJSON(@{
                @"windowId": windowId,
                @"processId": @(pid),
                @"processName": processName,
                @"appName": appName,
                @"bundleId": application.bundleIdentifier ?: [NSNull null],
                @"windowTitle": title ?: [NSNull null],
            }, error);
        }
        SayItSetError(error, @"未找到可见的外部常规窗口");
        return NULL;
    }
}

char *sayit_macos_window_json(uint32_t windowId, uint32_t processId, char **error) {
    @autoreleasepool {
        pid_t resolvedPid = (pid_t)processId;
        if (resolvedPid <= 0 && windowId > 0) {
            CFArrayRef raw = CGWindowListCopyWindowInfo(
                kCGWindowListOptionIncludingWindow,
                (CGWindowID)windowId
            );
            NSArray *windows = CFBridgingRelease(raw);
            NSDictionary *info = windows.firstObject;
            NSNumber *ownerPid = info[(id)kCGWindowOwnerPID];
            if (ownerPid != nil && ownerPid.intValue > 0) {
                resolvedPid = (pid_t)ownerPid.intValue;
            }
        }
        if (resolvedPid <= 0) {
            SayItSetError(error, @"目标 macOS 窗口已经关闭或不可见");
            return NULL;
        }
        NSRunningApplication *application = [NSRunningApplication runningApplicationWithProcessIdentifier:resolvedPid];
        NSDictionary *window = SayItWindowInfoForApplication(application, (CGWindowID)windowId);
        if (window == nil) {
            SayItSetError(error, @"目标 macOS 窗口已经关闭或不可见");
            return NULL;
        }
        return SayItCopyJSON(window, error);
    }
}

char *sayit_macos_running_apps_json(char **error) {
    @autoreleasepool {
        NSMutableArray *items = [NSMutableArray array];
        pid_t ownPid = NSProcessInfo.processInfo.processIdentifier;
        for (NSRunningApplication *application in NSWorkspace.sharedWorkspace.runningApplications) {
            if (application.processIdentifier == ownPid || application.activationPolicy != NSApplicationActivationPolicyRegular) continue;
            NSDictionary *window = SayItWindowInfoForApplication(application, 0);
            if (window != nil) [items addObject:window];
        }
        return SayItCopyJSON(items, error);
    }
}

char *sayit_macos_application_bundle_json(const char *path, char **error) {
    @autoreleasepool {
        if (path == NULL) {
            SayItSetError(error, @"macOS 应用路径无效");
            return NULL;
        }
        NSString *bundlePath = [[NSFileManager defaultManager]
            stringWithFileSystemRepresentation:path
            length:strlen(path)];
        NSBundle *bundle = [NSBundle bundleWithPath:bundlePath];
        NSURL *executableURL = bundle.executableURL;
        if (bundle == nil || executableURL == nil) {
            SayItSetError(error, @"请选择有效的 macOS .app 应用包");
            return NULL;
        }
        NSString *processName = executableURL.lastPathComponent;
        NSString *appName = [bundle objectForInfoDictionaryKey:@"CFBundleDisplayName"]
            ?: [bundle objectForInfoDictionaryKey:@"CFBundleName"]
            ?: bundlePath.lastPathComponent.stringByDeletingPathExtension;
        if (processName.length == 0 || appName.length == 0) {
            SayItSetError(error, @"macOS 应用包缺少可执行文件或显示名称");
            return NULL;
        }
        return SayItCopyJSON(@{
            @"processName": processName,
            @"appName": appName,
        }, error);
    }
}

static void SayItAXEnableEnhancedUI(AXUIElementRef application) {
    if (application == NULL) return;
    // Chromium/Electron may not publish its accessibility tree until these
    // application attributes are enabled.
    AXUIElementSetAttributeValue(application, CFSTR("AXEnhancedUserInterface"), kCFBooleanTrue);
    AXUIElementSetAttributeValue(application, CFSTR("AXManualAccessibility"), kCFBooleanTrue);
}

int32_t sayit_macos_focused_input_security(uint32_t processId, char **error) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"检查密码输入区域需要辅助功能权限");
        return -1;
    }
    // 系统密码框、密码管理器与终端密码输入会开启 Secure Event Input，优先直接拦截。
    if (IsSecureEventInputEnabled()) {
        return 1;
    }
    AXUIElementRef application = AXUIElementCreateApplication((pid_t)processId);
    AXUIElementSetMessagingTimeout(application, 0.5f);
    CFTypeRef focused = NULL;
    AXError focusedError = AXUIElementCopyAttributeValue(application, kAXFocusedUIElementAttribute, &focused);
    if (focusedError == kAXErrorNoValue
        || focusedError == kAXErrorAttributeUnsupported
        || (focusedError == kAXErrorSuccess && focused == NULL)) {
        if (focused != NULL) {
            CFRelease(focused);
            focused = NULL;
        }
        SayItAXEnableEnhancedUI(application);
        focusedError = AXUIElementCopyAttributeValue(application, kAXFocusedUIElementAttribute, &focused);
    }
    CFRelease(application);
    if (focusedError == kAXErrorNoValue
        || focusedError == kAXErrorAttributeUnsupported
        || (focusedError == kAXErrorSuccess && focused == NULL)) {
        // 已确认未开启 Secure Event Input 且窗口无焦点输入控件（如 Finder、PDF、纯阅读页）。
        return 0;
    }
    if (focusedError != kAXErrorSuccess || focused == NULL) {
        if (focused != NULL) CFRelease(focused);
        SayItSetError(error, @"无法确认当前输入区域是否受保护，已停止 OCR 截图");
        return -1;
    }
    CFTypeRef role = NULL;
    AXError roleError = AXUIElementCopyAttributeValue((AXUIElementRef)focused, kAXSubroleAttribute, &role);
    CFRelease(focused);
    if (roleError == kAXErrorAttributeUnsupported || roleError == kAXErrorNoValue) return 0;
    if (roleError != kAXErrorSuccess || role == NULL) {
        if (role != NULL) CFRelease(role);
        SayItSetError(error, @"无法读取当前输入区域类型，已停止 OCR 截图");
        return -1;
    }
    bool secure = CFGetTypeID(role) == CFStringGetTypeID()
        && CFEqual(role, kAXSecureTextFieldSubrole);
    CFRelease(role);
    return secure ? 1 : 0;
}

static NSString *SayItAXStringAttribute(AXUIElementRef element, CFStringRef attribute) {
    CFTypeRef value = NULL;
    AXError result = AXUIElementCopyAttributeValue(element, attribute, &value);
    if (result != kAXErrorSuccess || value == NULL) return nil;
    NSString *text = nil;
    if (CFGetTypeID(value) == CFStringGetTypeID()) {
        text = [(__bridge NSString *)value copy];
    } else if (CFGetTypeID(value) == CFAttributedStringGetTypeID()) {
        CFStringRef string = CFAttributedStringGetString((CFAttributedStringRef)value);
        if (string != NULL) text = [(__bridge NSString *)string copy];
    }
    CFRelease(value);
    return text;
}

// selection-hook 会在 AXSelectedText 不可用时用 AXValue + AXSelectedTextRange
// 还原选区。部分原生控件、WebKit 控件只实现后一组属性，因此这里保留同样的回退。
static NSString *SayItAXSelectedTextFromElement(AXUIElementRef element) {
    CFTypeRef selectedValue = NULL;
    AXError selectedError = AXUIElementCopyAttributeValue(element, kAXSelectedTextAttribute, &selectedValue);
    if (selectedError == kAXErrorSuccess && selectedValue != NULL) {
        NSString *selected = nil;
        if (CFGetTypeID(selectedValue) == CFStringGetTypeID()) {
            selected = [(__bridge NSString *)selectedValue copy];
        } else if (CFGetTypeID(selectedValue) == CFAttributedStringGetTypeID()) {
            CFStringRef string = CFAttributedStringGetString((CFAttributedStringRef)selectedValue);
            if (string != NULL) selected = [(__bridge NSString *)string copy];
        } else if (CFGetTypeID(selectedValue) == CFNumberGetTypeID()) {
            selected = [(__bridge NSNumber *)selectedValue stringValue];
        }
        CFRelease(selectedValue);
        if (selected.length > 0) return selected;
    } else if (selectedValue != NULL) {
        CFRelease(selectedValue);
    }

    NSString *value = SayItAXStringAttribute(element, kAXValueAttribute);
    if (value.length == 0) return nil;
    CFTypeRef rangeValue = NULL;
    AXError rangeError = AXUIElementCopyAttributeValue(
        element,
        kAXSelectedTextRangeAttribute,
        &rangeValue
    );
    if (rangeError != kAXErrorSuccess
        || rangeValue == NULL
        || CFGetTypeID(rangeValue) != AXValueGetTypeID()
        || AXValueGetType((AXValueRef)rangeValue) != kAXValueCFRangeType) {
        if (rangeValue != NULL) CFRelease(rangeValue);
        return nil;
    }
    CFRange range = CFRangeMake(0, 0);
    bool valid = AXValueGetValue((AXValueRef)rangeValue, kAXValueCFRangeType, &range)
        && range.location >= 0
        && range.length > 0
        && (NSUInteger)range.location < value.length;
    CFRelease(rangeValue);
    if (!valid) return nil;
    NSUInteger location = (NSUInteger)range.location;
    NSUInteger length = MIN((NSUInteger)range.length, value.length - location);
    return length > 0 ? [value substringWithRange:NSMakeRange(location, length)] : nil;
}

static NSDictionary<NSString *, NSNumber *> *SayItAXSelectionBounds(AXUIElementRef element) {
    CFTypeRef rangeValue = NULL;
    AXError rangeError = AXUIElementCopyAttributeValue(
        element,
        kAXSelectedTextRangeAttribute,
        &rangeValue
    );
    if (rangeError != kAXErrorSuccess
        || rangeValue == NULL
        || CFGetTypeID(rangeValue) != AXValueGetTypeID()
        || AXValueGetType((AXValueRef)rangeValue) != kAXValueCFRangeType) {
        if (rangeValue != NULL) CFRelease(rangeValue);
        return nil;
    }
    CFRange range = CFRangeMake(0, 0);
    if (!AXValueGetValue((AXValueRef)rangeValue, kAXValueCFRangeType, &range) || range.length <= 0) {
        CFRelease(rangeValue);
        return nil;
    }
    CFTypeRef boundsValue = NULL;
    AXError boundsError = AXUIElementCopyParameterizedAttributeValue(
        element,
        kAXBoundsForRangeParameterizedAttribute,
        rangeValue,
        &boundsValue
    );
    CFRelease(rangeValue);
    if (boundsError != kAXErrorSuccess
        || boundsValue == NULL
        || CFGetTypeID(boundsValue) != AXValueGetTypeID()
        || AXValueGetType((AXValueRef)boundsValue) != kAXValueCGRectType) {
        if (boundsValue != NULL) CFRelease(boundsValue);
        return nil;
    }
    CGRect bounds = CGRectZero;
    bool valid = AXValueGetValue((AXValueRef)boundsValue, kAXValueCGRectType, &bounds)
        && isfinite(bounds.origin.x)
        && isfinite(bounds.origin.y)
        && isfinite(bounds.size.width)
        && isfinite(bounds.size.height)
        && bounds.size.width > 0
        && bounds.size.height > 0;
    CFRelease(boundsValue);
    if (!valid) return nil;
    return @{
        @"x": @(bounds.origin.x),
        @"y": @(bounds.origin.y),
        @"width": @(bounds.size.width),
        @"height": @(bounds.size.height),
    };
}

static bool SayItAXRoleIsExplicitlyNonEditable(NSString *role) {
    if (role.length == 0) return false;
    static NSSet<NSString *> *roles = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        roles = [NSSet setWithArray:@[
            @"AXStaticText",
            @"AXButton",
            @"AXCheckBox",
            @"AXRadioButton",
            @"AXPopUpButton",
            @"AXLink",
            @"AXImage",
            @"AXMenuItem",
            @"AXTabGroup",
            @"AXToolbar",
        ]];
    });
    return [roles containsObject:role];
}

static NSNumber *SayItAXSelectionEditable(AXUIElementRef element) {
    CFTypeRef enabledValue = NULL;
    AXError enabledError = AXUIElementCopyAttributeValue(element, kAXEnabledAttribute, &enabledValue);
    if (enabledError == kAXErrorSuccess
        && enabledValue != NULL
        && CFGetTypeID(enabledValue) == CFBooleanGetTypeID()
        && !CFBooleanGetValue((CFBooleanRef)enabledValue)) {
        CFRelease(enabledValue);
        return @NO;
    }
    if (enabledValue != NULL) CFRelease(enabledValue);
    Boolean valueSettable = false;
    Boolean selectionSettable = false;
    AXError valueError = AXUIElementIsAttributeSettable(element, kAXValueAttribute, &valueSettable);
    AXError selectionError = AXUIElementIsAttributeSettable(
        element,
        kAXSelectedTextAttribute,
        &selectionSettable
    );
    if ((valueError == kAXErrorSuccess && valueSettable)
        || (selectionError == kAXErrorSuccess && selectionSettable)) return @YES;
    NSString *role = SayItAXStringAttribute(element, kAXRoleAttribute);
    if (SayItAXRoleIsExplicitlyNonEditable(role)) return @NO;
    return nil;
}

// 返回值：1 = 确定可编辑，0 = 确定不可编辑，2 = 无法判断（如容器/自绘/未暴露 AX），-1 = 权限或系统错误。
int32_t sayit_macos_focused_input_editable(uint32_t processId, char **error) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"检查焦点输入区域需要辅助功能权限");
        return -1;
    }
    AXUIElementRef application = AXUIElementCreateApplication((pid_t)processId);
    AXUIElementSetMessagingTimeout(application, 0.15f);
    CFTypeRef focusedValue = NULL;
    AXError focusedError = AXUIElementCopyAttributeValue(
        application,
        kAXFocusedUIElementAttribute,
        &focusedValue
    );
    if (focusedError != kAXErrorSuccess || focusedValue == NULL) {
        if (focusedValue != NULL) {
            CFRelease(focusedValue);
            focusedValue = NULL;
        }
        SayItAXEnableEnhancedUI(application);
        focusedError = AXUIElementCopyAttributeValue(
            application,
            kAXFocusedUIElementAttribute,
            &focusedValue
        );
    }
    CFRelease(application);
    if (focusedError != kAXErrorSuccess || focusedValue == NULL) {
        if (focusedValue != NULL) CFRelease(focusedValue);
        return 2;
    }
    AXUIElementRef focused = (AXUIElementRef)focusedValue;
    AXUIElementSetMessagingTimeout(focused, 0.15f);
    NSNumber *editable = SayItAXSelectionEditable(focused);
    CFRelease(focusedValue);
    if (editable == nil) return 2;
    return editable.boolValue ? 1 : 0;
}

static bool SayItAXRapidClickRoleIsExplicitlyNonEditable(NSString *role) {
    if (role.length == 0) return false;
    // 不把 AXStaticText 列入硬排除，避免富文本/contenteditable 已有文字处跳过祖先回溯与工字光标兜底。
    static NSSet<NSString *> *roles = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        roles = [NSSet setWithArray:@[
            @"AXButton",
            @"AXCheckBox",
            @"AXRadioButton",
            @"AXPopUpButton",
            @"AXLink",
            @"AXImage",
            @"AXMenuItem",
            @"AXMenuBar",
            @"AXMenuBarItem",
            @"AXTabGroup",
            @"AXToolbar",
            @"AXScrollBar",
            @"AXSlider",
        ]];
    });
    return [roles containsObject:role];
}

// 合并密码框、禁用态、可写性与非输入 role 检查，单次读取 kAXRoleAttribute 减少跨进程 IPC。
static NSNumber *SayItAXRapidClickElementEditable(
    AXUIElementRef element,
    NSString **outRole
) {
    if (element == NULL) return nil;
    CFTypeRef subrole = NULL;
    if (AXUIElementCopyAttributeValue(element, kAXSubroleAttribute, &subrole) == kAXErrorSuccess && subrole != NULL) {
        bool secure = CFGetTypeID(subrole) == CFStringGetTypeID() && CFEqual(subrole, kAXSecureTextFieldSubrole);
        CFRelease(subrole);
        if (secure) return @NO;
    }
    NSString *role = SayItAXStringAttribute(element, kAXRoleAttribute);
    if (outRole != NULL) *outRole = role;
    if ([role isEqualToString:(NSString *)kAXSecureTextFieldSubrole]) {
        return @NO;
    }
    CFTypeRef enabledValue = NULL;
    AXError enabledError = AXUIElementCopyAttributeValue(element, kAXEnabledAttribute, &enabledValue);
    if (enabledError == kAXErrorSuccess
        && enabledValue != NULL
        && CFGetTypeID(enabledValue) == CFBooleanGetTypeID()
        && !CFBooleanGetValue((CFBooleanRef)enabledValue)) {
        CFRelease(enabledValue);
        return @NO;
    }
    if (enabledValue != NULL) CFRelease(enabledValue);
    if (SayItAXRapidClickRoleIsExplicitlyNonEditable(role)) return @NO;

    Boolean valueSettable = false;
    Boolean selectionSettable = false;
    AXError valueError = AXUIElementIsAttributeSettable(element, kAXValueAttribute, &valueSettable);
    AXError selectionError = AXUIElementIsAttributeSettable(
        element,
        kAXSelectedTextAttribute,
        &selectionSettable
    );
    if ((valueError == kAXErrorSuccess && valueSettable)
        || (selectionError == kAXErrorSuccess && selectionSettable)) {
        return @YES;
    }
    return nil;
}

static bool SayItAXElementRect(AXUIElementRef element, CGRect *outRect) {
    if (element == NULL || outRect == NULL) return false;
    CFTypeRef posValue = NULL;
    CFTypeRef sizeValue = NULL;
    if (AXUIElementCopyAttributeValue(element, kAXPositionAttribute, &posValue) != kAXErrorSuccess || posValue == NULL) {
        if (posValue != NULL) CFRelease(posValue);
        return false;
    }
    if (AXUIElementCopyAttributeValue(element, kAXSizeAttribute, &sizeValue) != kAXErrorSuccess || sizeValue == NULL) {
        CFRelease(posValue);
        if (sizeValue != NULL) CFRelease(sizeValue);
        return false;
    }
    CGPoint origin = CGPointZero;
    CGSize size = CGSizeZero;
    bool ok = CFGetTypeID(posValue) == AXValueGetTypeID()
        && CFGetTypeID(sizeValue) == AXValueGetTypeID()
        && AXValueGetType((AXValueRef)posValue) == kAXValueCGPointType
        && AXValueGetType((AXValueRef)sizeValue) == kAXValueCGSizeType
        && AXValueGetValue((AXValueRef)posValue, kAXValueCGPointType, &origin)
        && AXValueGetValue((AXValueRef)sizeValue, kAXValueCGSizeType, &size)
        && isfinite(origin.x) && isfinite(origin.y)
        && isfinite(size.width) && isfinite(size.height);
    CFRelease(posValue);
    CFRelease(sizeValue);
    if (!ok) return false;
    *outRect = CGRectMake(origin.x, origin.y, size.width, size.height);
    return true;
}

static bool SayItAXFocusedWindowRect(AXUIElementRef application, CGRect *outRect) {
    if (application == NULL || outRect == NULL) return false;
    CFTypeRef windowValue = NULL;
    AXError error = AXUIElementCopyAttributeValue(application, kAXFocusedWindowAttribute, &windowValue);
    if (error != kAXErrorSuccess || windowValue == NULL || CFGetTypeID(windowValue) != AXUIElementGetTypeID()) {
        if (windowValue != NULL) CFRelease(windowValue);
        return false;
    }
    AXUIElementRef window = (AXUIElementRef)windowValue;
    AXUIElementSetMessagingTimeout(window, 0.08f);
    bool ok = SayItAXElementRect(window, outRect);
    CFRelease(windowValue);
    return ok;
}

static bool SayItOwnAppHasActiveWindowOnMainThread(void) {
    __block bool hasKeyWindow = false;
    void (^check)(void) = ^{
        hasKeyWindow = (NSApp != nil && NSApp.keyWindow != nil);
    };
    if ([NSThread isMainThread]) {
        check();
    } else {
        dispatch_sync(dispatch_get_main_queue(), check);
    }
    return hasKeyWindow;
}

static bool SayItCursorMatchesIBeamOnMainThread(void) {
    @autoreleasepool {
        NSCursor *current = [NSCursor currentSystemCursor];
        if (current == nil) return false;
        NSCursor *ibeam = [NSCursor IBeamCursor];
        NSCursor *vibeam = [NSCursor IBeamCursorForVerticalLayout];
        if ([current isEqual:ibeam] || (vibeam != nil && [current isEqual:vibeam])) {
            return true;
        }
        NSData *currentTiff = current.image.TIFFRepresentation;
        if (currentTiff.length == 0) return false;
        NSData *ibeamTiff = ibeam.image.TIFFRepresentation;
        if (ibeamTiff.length > 0 && [currentTiff isEqualToData:ibeamTiff]) {
            return true;
        }
        NSData *vibeamTiff = vibeam.image.TIFFRepresentation;
        return vibeamTiff.length > 0 && [currentTiff isEqualToData:vibeamTiff];
    }
}

bool sayit_macos_cursor_is_ibeam(void) {
    if ([NSThread isMainThread]) {
        return SayItCursorMatchesIBeamOnMainThread();
    }
    __block bool matched = false;
    dispatch_sync(dispatch_get_main_queue(), ^{
        matched = SayItCursorMatchesIBeamOnMainThread();
    });
    return matched;
}

// 返回值：1 = 确定可编辑，0 = 确定不可编辑，2 = 无法判断（交由工字光标兜底），-1 = 权限或系统错误。
int32_t sayit_macos_rapid_click_input_verdict(
    uint32_t processId,
    double x,
    double y,
    char **error
) {
    @autoreleasepool {
        // 终端密码输入与系统密码框会开启 Secure Event Input，直接拦截避免被工字光标放行。
        if (IsSecureEventInputEnabled()) {
            return 0;
        }
        if (processId == 0) {
            NSRunningApplication *frontmost = NSWorkspace.sharedWorkspace.frontmostApplication;
            if (frontmost != nil
                && frontmost.processIdentifier == NSProcessInfo.processInfo.processIdentifier
                && SayItOwnAppHasActiveWindowOnMainThread()) {
                // 说吧！主窗口前台（含试说框）不跨 Mach port 自查同进程 AX，直接交由工字光标判定。
                return 2;
            }
            return 0;
        }
        if (!AXIsProcessTrusted()) {
            SayItSetError(error, @"检查连击输入区域需要辅助功能权限");
            return -1;
        }
        AXUIElementRef application = AXUIElementCreateApplication((pid_t)processId);
        AXUIElementSetMessagingTimeout(application, 0.08f);

        NSNumber *pointEditable = nil;
        AXUIElementRef pointElement = NULL;
        if (AXUIElementCopyElementAtPosition(application, (float)x, (float)y, &pointElement) == kAXErrorSuccess
            && pointElement != NULL) {
            AXUIElementSetMessagingTimeout(pointElement, 0.08f);
            pointEditable = SayItAXRapidClickElementEditable(pointElement, NULL);
            CFRelease(pointElement);
            if (pointEditable != nil && !pointEditable.boolValue) {
                CFRelease(application);
                return 0;
            }
        }

        CGRect windowRect = CGRectZero;
        bool hasWindowRect = SayItAXFocusedWindowRect(application, &windowRect);

        CFTypeRef focusedValue = NULL;
        AXError focusedError = AXUIElementCopyAttributeValue(
            application,
            kAXFocusedUIElementAttribute,
            &focusedValue
        );
        if (focusedError != kAXErrorSuccess || focusedValue == NULL) {
            if (focusedValue != NULL) {
                CFRelease(focusedValue);
                focusedValue = NULL;
            }
            SayItAXEnableEnhancedUI(application);
            focusedError = AXUIElementCopyAttributeValue(
                application,
                kAXFocusedUIElementAttribute,
                &focusedValue
            );
        }
        CFRelease(application);

        if (focusedError != kAXErrorSuccess || focusedValue == NULL) {
            if (focusedValue != NULL) CFRelease(focusedValue);
            if (pointEditable != nil) return pointEditable.boolValue ? 1 : 0;
            return 2;
        }

        AXUIElementRef current = (AXUIElementRef)focusedValue;
        NSNumber *verdict = nil;
        AXUIElementRef matchedEditable = NULL;
        for (NSUInteger depth = 0; current != NULL && depth <= 3; depth += 1) {
            AXUIElementSetMessagingTimeout(current, 0.08f);
            NSString *role = nil;
            NSNumber *editable = SayItAXRapidClickElementEditable(current, &role);
            if (editable != nil) {
                verdict = editable;
                if (editable.boolValue) {
                    matchedEditable = (AXUIElementRef)CFRetain(current);
                }
                break;
            }
            if (depth == 3 || [role isEqualToString:@"AXWindow"]) {
                break;
            }
            CFTypeRef parentValue = NULL;
            AXError parentError = AXUIElementCopyAttributeValue(current, kAXParentAttribute, &parentValue);
            CFRelease(current);
            current = NULL;
            if (parentError != kAXErrorSuccess || parentValue == NULL || CFGetTypeID(parentValue) != AXUIElementGetTypeID()) {
                if (parentValue != NULL) CFRelease(parentValue);
                break;
            }
            current = (AXUIElementRef)parentValue;
        }
        if (current != NULL) CFRelease(current);

        if (verdict != nil && !verdict.boolValue) {
            if (matchedEditable != NULL) CFRelease(matchedEditable);
            return 0;
        }
        if (verdict != nil && verdict.boolValue) {
            CGRect rect = CGRectZero;
            bool hasRect = matchedEditable != NULL && SayItAXElementRect(matchedEditable, &rect);
            if (matchedEditable != NULL) CFRelease(matchedEditable);
            if (!hasRect) {
                return 1;
            }
            bool isHiddenProxy = rect.size.width <= 12.0
                || rect.size.height <= 12.0
                || (hasWindowRect && !CGRectIntersectsRect(rect, windowRect));
            if (isHiddenProxy) {
                return (!hasWindowRect || CGRectContainsPoint(windowRect, CGPointMake(x, y))) ? 1 : 0;
            }
            CGRect expanded = CGRectInset(rect, -8.0, -8.0);
            if (CGRectContainsPoint(expanded, CGPointMake(x, y))
                || (pointEditable != nil && pointEditable.boolValue)) {
                return 1;
            }
            return 0;
        }
        if (matchedEditable != NULL) CFRelease(matchedEditable);
        if (pointEditable != nil) return pointEditable.boolValue ? 1 : 0;
        return 2;
    }
}

static NSString *SayItAXSelectedTextInTree(
    AXUIElementRef element,
    NSUInteger depth,
    NSUInteger *remaining,
    CFAbsoluteTime deadline,
    AXUIElementRef *matchedElement
) {
    if (element == NULL || remaining == NULL || *remaining == 0) return nil;
    if (CFAbsoluteTimeGetCurrent() >= deadline) return nil;
    *remaining -= 1;
    NSString *selected = SayItAXSelectedTextFromElement(element);
    if (selected.length > 0) {
        if (matchedElement != NULL) *matchedElement = (AXUIElementRef)CFRetain(element);
        return selected;
    }
    if (depth == 0) return nil;

    CFTypeRef childrenValue = NULL;
    AXError childrenError = AXUIElementCopyAttributeValue(element, kAXChildrenAttribute, &childrenValue);
    if (childrenError != kAXErrorSuccess || childrenValue == NULL || CFGetTypeID(childrenValue) != CFArrayGetTypeID()) {
        if (childrenValue != NULL) CFRelease(childrenValue);
        return nil;
    }
    CFArrayRef children = (CFArrayRef)childrenValue;
    for (CFIndex index = 0; index < CFArrayGetCount(children) && *remaining > 0; index += 1) {
        if (CFAbsoluteTimeGetCurrent() >= deadline) break;
        CFTypeRef child = CFArrayGetValueAtIndex(children, index);
        if (child == NULL || CFGetTypeID(child) != AXUIElementGetTypeID()) continue;
        AXUIElementSetMessagingTimeout((AXUIElementRef)child, 0.06f);
        selected = SayItAXSelectedTextInTree(
            (AXUIElementRef)child,
            depth - 1,
            remaining,
            deadline,
            matchedElement
        );
        if (selected.length > 0) break;
    }
    CFRelease(childrenValue);
    return selected;
}

static NSString *SayItAXSelectedTextWithAncestors(
    AXUIElementRef element,
    CFAbsoluteTime deadline,
    AXUIElementRef *matchedElement
) {
    AXUIElementRef current = (AXUIElementRef)CFRetain(element);
    NSString *selected = nil;
    for (NSUInteger depth = 0; current != NULL && depth < 10; depth += 1) {
        if (CFAbsoluteTimeGetCurrent() >= deadline) break;
        NSUInteger remaining = 96;
        selected = SayItAXSelectedTextInTree(current, 3, &remaining, deadline, matchedElement);
        if (selected.length > 0) break;
        CFTypeRef parentValue = NULL;
        AXError parentError = AXUIElementCopyAttributeValue(current, kAXParentAttribute, &parentValue);
        CFRelease(current);
        current = NULL;
        if (parentError != kAXErrorSuccess || parentValue == NULL || CFGetTypeID(parentValue) != AXUIElementGetTypeID()) {
            if (parentValue != NULL) CFRelease(parentValue);
            break;
        }
        current = (AXUIElementRef)parentValue;
        AXUIElementSetMessagingTimeout(current, 0.08f);
    }
    if (current != NULL) CFRelease(current);
    return selected;
}

static NSString *SayItTruncateAccessibilityText(NSString *text, NSUInteger maxLength) {
    if (text.length <= maxLength) return text;
    NSRange range = [text rangeOfComposedCharacterSequencesForRange:NSMakeRange(0, maxLength)];
    return [text substringWithRange:range];
}

static bool SayItAXElementIsSecure(AXUIElementRef element) {
    if (element == NULL) return false;
    CFTypeRef subrole = NULL;
    AXError subroleError = AXUIElementCopyAttributeValue(element, kAXSubroleAttribute, &subrole);
    bool secure = subroleError == kAXErrorSuccess
        && subrole != NULL
        && CFGetTypeID(subrole) == CFStringGetTypeID()
        && CFEqual(subrole, kAXSecureTextFieldSubrole);
    if (subrole != NULL) CFRelease(subrole);
    if (secure) return true;
    NSString *role = SayItAXStringAttribute(element, kAXRoleAttribute);
    return [role isEqualToString:(NSString *)kAXSecureTextFieldSubrole];
}

static bool SayItAXElementOrAncestorIsSecure(AXUIElementRef element, NSUInteger maxAncestors) {
    if (element == NULL) return false;
    AXUIElementRef current = (AXUIElementRef)CFRetain(element);
    bool secure = false;
    for (NSUInteger depth = 0; current != NULL && depth <= maxAncestors; depth += 1) {
        if (SayItAXElementIsSecure(current)) {
            secure = true;
            break;
        }
        if (depth == maxAncestors) break;
        CFTypeRef parentValue = NULL;
        AXError parentError = AXUIElementCopyAttributeValue(current, kAXParentAttribute, &parentValue);
        CFRelease(current);
        current = NULL;
        if (parentError != kAXErrorSuccess
            || parentValue == NULL
            || CFGetTypeID(parentValue) != AXUIElementGetTypeID()) {
            if (parentValue != NULL) CFRelease(parentValue);
            break;
        }
        current = (AXUIElementRef)parentValue;
        AXUIElementSetMessagingTimeout(current, 0.06f);
    }
    if (current != NULL) CFRelease(current);
    return secure;
}

static bool SayItStringLooksLikeUrl(NSString *text) {
    if (text.length < 6) return false;
    NSString *lower = [text lowercaseString];
    return [lower hasPrefix:@"http://"]
        || [lower hasPrefix:@"https://"]
        || [lower hasPrefix:@"file://"]
        || [lower hasPrefix:@"about:"]
        || [lower hasPrefix:@"chrome://"]
        || [lower hasPrefix:@"edge://"]
        || [lower hasPrefix:@"safari-extension://"];
}

static NSString *SayItAXStringForRange(AXUIElementRef element, CFRange range) {
    if (element == NULL || range.location < 0 || range.length <= 0) return nil;
    AXValueRef rangeValue = AXValueCreate(kAXValueCFRangeType, &range);
    if (rangeValue == NULL) return nil;
    CFTypeRef textValue = NULL;
    AXError err = AXUIElementCopyParameterizedAttributeValue(
        element,
        kAXStringForRangeParameterizedAttribute,
        rangeValue,
        &textValue
    );
    CFRelease(rangeValue);
    if (err != kAXErrorSuccess || textValue == NULL) {
        if (textValue != NULL) CFRelease(textValue);
        return nil;
    }
    NSString *text = nil;
    if (CFGetTypeID(textValue) == CFStringGetTypeID()) {
        text = [(__bridge NSString *)textValue copy];
    } else if (CFGetTypeID(textValue) == CFAttributedStringGetTypeID()) {
        CFStringRef str = CFAttributedStringGetString((CFAttributedStringRef)textValue);
        if (str != NULL) text = [(__bridge NSString *)str copy];
    }
    CFRelease(textValue);
    return text;
}

static NSString *SayItAXVisibleRangeText(AXUIElementRef element, NSUInteger maxChars) {
    if (element == NULL || maxChars == 0) return nil;
    CFTypeRef rangeValue = NULL;
    AXError err = AXUIElementCopyAttributeValue(element, kAXVisibleCharacterRangeAttribute, &rangeValue);
    if (err != kAXErrorSuccess
        || rangeValue == NULL
        || CFGetTypeID(rangeValue) != AXValueGetTypeID()
        || AXValueGetType((AXValueRef)rangeValue) != kAXValueCFRangeType) {
        if (rangeValue != NULL) CFRelease(rangeValue);
        return nil;
    }
    CFRange visibleRange = CFRangeMake(0, 0);
    bool valid = AXValueGetValue((AXValueRef)rangeValue, kAXValueCFRangeType, &visibleRange)
        && visibleRange.location >= 0
        && visibleRange.length > 0;
    CFRelease(rangeValue);
    if (!valid) return nil;
    if ((NSUInteger)visibleRange.length > maxChars) {
        visibleRange.length = (CFIndex)maxChars;
    }
    return SayItAXStringForRange(element, visibleRange);
}

static bool SayItAXRoleIsNonTextFocusedValue(NSString *role) {
    if (role.length == 0) return false;
    static NSSet<NSString *> *roles = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        roles = [NSSet setWithArray:@[
            @"AXWebArea",
            @"AXWindow",
            @"AXScrollArea",
            @"AXGroup",
            @"AXSplitGroup",
            @"AXTabGroup",
            @"AXLink",
            @"AXButton",
            @"AXToolbar",
            @"AXMenuBar",
            @"AXMenu",
        ]];
    });
    return [roles containsObject:role];
}

static bool SayItAXRoleShouldSkipInVisibleWalk(NSString *role) {
    if (role.length == 0) return false;
    static NSSet<NSString *> *roles = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        roles = [NSSet setWithArray:@[
            @"AXMenuBar",
            @"AXMenuBarItem",
            @"AXMenu",
            @"AXMenuItem",
            @"AXToolbar",
            @"AXScrollBar",
            @"AXSplitter",
            @"AXGrowArea",
            @"AXImage",
            @"AXProgressIndicator",
            @"AXBusyIndicator",
            @"AXRuler",
            @"AXRulerMarker",
            @"AXSlider",
            @"AXCheckBox",
            @"AXRadioButton",
            @"AXPopUpButton",
            @"AXColorWell",
            @"AXMenuButton",
            @"AXButton",
            @"AXDisclosureTriangle",
            @"AXIncrementor",
            @"AXValueIndicator",
        ]];
    });
    return [roles containsObject:role];
}

static bool SayItAXRolePrefersTailChildren(NSString *role) {
    return [role isEqualToString:@"AXList"]
        || [role isEqualToString:@"AXTable"]
        || [role isEqualToString:@"AXOutline"]
        || [role isEqualToString:@"AXScrollArea"];
}

static bool SayItAXRoleIsContentContainer(NSString *role) {
    return [role isEqualToString:@"AXWebArea"]
        || [role isEqualToString:@"AXScrollArea"]
        || [role isEqualToString:@"AXList"]
        || [role isEqualToString:@"AXTable"]
        || [role isEqualToString:@"AXOutline"]
        || [role isEqualToString:@"AXSplitGroup"];
}

static void SayItAppendVisibleSegment(
    NSString *raw,
    NSUInteger perSegmentLimit,
    NSUInteger totalCharLimit,
    NSUInteger maxSegments,
    NSMutableArray<NSString *> *segments,
    NSMutableSet<NSString *> *seen,
    NSUInteger *totalChars
) {
    if (raw.length == 0 || segments.count >= maxSegments || *totalChars >= totalCharLimit) return;
    NSString *trimmed = [raw stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if (trimmed.length < 2) return;
    NSUInteger remaining = totalCharLimit - *totalChars;
    NSUInteger cap = MIN(perSegmentLimit, remaining);
    NSString *limited = SayItTruncateAccessibilityText(trimmed, cap);
    if (limited.length < 2) return;
    NSString *key = [limited lowercaseString];
    if ([seen containsObject:key]) return;
    [seen addObject:key];
    [segments addObject:limited];
    *totalChars += limited.length;
}

static void SayItAXCollectVisibleTextFromRoot(
    AXUIElementRef root,
    AXUIElementRef skipSubtree,
    NSUInteger maxDepth,
    NSUInteger maxNodes,
    NSUInteger maxSegments,
    NSUInteger maxTotalChars,
    CFAbsoluteTime deadline,
    NSMutableArray<NSString *> *segments,
    NSMutableSet<NSString *> *seen,
    NSUInteger *totalChars
) {
    if (root == NULL || maxNodes == 0) return;
    if (CFAbsoluteTimeGetCurrent() >= deadline) return;
    if (segments.count >= maxSegments || *totalChars >= maxTotalChars) return;

    NSMutableArray *queueElements = [NSMutableArray arrayWithCapacity:64];
    NSMutableArray<NSNumber *> *queueDepths = [NSMutableArray arrayWithCapacity:64];
    [queueElements addObject:(__bridge id)root];
    [queueDepths addObject:@0];

    NSUInteger head = 0;
    NSUInteger visited = 0;
    while (head < queueElements.count
           && visited < maxNodes
           && segments.count < maxSegments
           && *totalChars < maxTotalChars) {
        if (CFAbsoluteTimeGetCurrent() >= deadline) break;
        AXUIElementRef node = (__bridge AXUIElementRef)queueElements[head];
        NSUInteger depth = queueDepths[head].unsignedIntegerValue;
        head += 1;

        if (skipSubtree != NULL && CFEqual(node, skipSubtree)) {
            continue;
        }
        visited += 1;
        AXUIElementSetMessagingTimeout(node, 0.05f);

        if (SayItAXElementIsSecure(node)) {
            continue;
        }
        NSString *role = SayItAXStringAttribute(node, kAXRoleAttribute);
        if (SayItAXRoleShouldSkipInVisibleWalk(role)) {
            continue;
        }

        BOOL isLeafText = NO;
        if ([role isEqualToString:@"AXStaticText"]) {
            isLeafText = YES;
            NSString *text = SayItAXStringAttribute(node, kAXValueAttribute);
            if (text.length == 0) text = SayItAXStringAttribute(node, kAXTitleAttribute);
            if (text.length > 0 && !SayItStringLooksLikeUrl(text)) {
                SayItAppendVisibleSegment(text, 400, maxTotalChars, maxSegments, segments, seen, totalChars);
            }
        } else if ([role isEqualToString:@"AXTextArea"]
                   || [role isEqualToString:@"AXTextField"]
                   || [role isEqualToString:@"AXComboBox"]) {
            isLeafText = YES;
            NSString *text = SayItAXVisibleRangeText(node, 600);
            if (text.length == 0) text = SayItAXStringAttribute(node, kAXValueAttribute);
            if (text.length > 0) {
                SayItAppendVisibleSegment(text, 600, maxTotalChars, maxSegments, segments, seen, totalChars);
            }
        } else if ([role isEqualToString:@"AXHeading"]) {
            NSString *text = SayItAXStringAttribute(node, kAXTitleAttribute);
            if (text.length == 0) text = SayItAXStringAttribute(node, kAXValueAttribute);
            if (text.length > 0 && !SayItStringLooksLikeUrl(text)) {
                SayItAppendVisibleSegment(text, 300, maxTotalChars, maxSegments, segments, seen, totalChars);
            }
        } else if ([role isEqualToString:@"AXLink"]) {
            isLeafText = YES;
            // 链接只取标题或描述，不取 URL 值。
            NSString *text = SayItAXStringAttribute(node, kAXTitleAttribute);
            if (text.length == 0) text = SayItAXStringAttribute(node, kAXDescriptionAttribute);
            if (text.length > 0 && !SayItStringLooksLikeUrl(text)) {
                SayItAppendVisibleSegment(text, 200, maxTotalChars, maxSegments, segments, seen, totalChars);
            }
        }

        if (isLeafText || depth >= maxDepth) {
            continue;
        }

        CFTypeRef childrenValue = NULL;
        AXError childrenError = AXUIElementCopyAttributeValue(node, kAXVisibleChildrenAttribute, &childrenValue);
        bool usedVisibleChildren = childrenError == kAXErrorSuccess
            && childrenValue != NULL
            && CFGetTypeID(childrenValue) == CFArrayGetTypeID()
            && CFArrayGetCount((CFArrayRef)childrenValue) > 0;
        if (!usedVisibleChildren) {
            if (childrenValue != NULL) {
                CFRelease(childrenValue);
                childrenValue = NULL;
            }
            childrenError = AXUIElementCopyAttributeValue(node, kAXChildrenAttribute, &childrenValue);
        }
        if (childrenError != kAXErrorSuccess
            || childrenValue == NULL
            || CFGetTypeID(childrenValue) != CFArrayGetTypeID()) {
            if (childrenValue != NULL) CFRelease(childrenValue);
            continue;
        }

        CFArrayRef children = (CFArrayRef)childrenValue;
        CFIndex count = CFArrayGetCount(children);
        const CFIndex maxBranchChildren = 32;
        CFIndex startIndex = 0;
        CFIndex endIndex = count;
        if (!usedVisibleChildren && count > maxBranchChildren) {
            if (SayItAXRolePrefersTailChildren(role)) {
                startIndex = count - maxBranchChildren;
            } else {
                endIndex = maxBranchChildren;
            }
        } else if (count > maxBranchChildren) {
            endIndex = maxBranchChildren;
        }

        for (CFIndex i = startIndex; i < endIndex; i += 1) {
            if (queueElements.count >= maxNodes * 2) break;
            CFTypeRef child = CFArrayGetValueAtIndex(children, i);
            if (child == NULL || CFGetTypeID(child) != AXUIElementGetTypeID()) continue;
            [queueElements addObject:(__bridge id)child];
            [queueDepths addObject:@(depth + 1)];
        }
        CFRelease(childrenValue);
    }
}

static AXUIElementRef SayItAXFindNearestContentContainer(AXUIElementRef element, NSUInteger maxAncestors) {
    if (element == NULL) return NULL;
    AXUIElementRef current = (AXUIElementRef)CFRetain(element);
    AXUIElementRef found = NULL;
    for (NSUInteger depth = 0; current != NULL && depth <= maxAncestors; depth += 1) {
        AXUIElementSetMessagingTimeout(current, 0.05f);
        NSString *role = SayItAXStringAttribute(current, kAXRoleAttribute);
        if ([role isEqualToString:@"AXWindow"]) {
            break;
        }
        if (depth > 0 && SayItAXRoleIsContentContainer(role)) {
            found = (AXUIElementRef)CFRetain(current);
            break;
        }
        if (depth == maxAncestors) break;
        CFTypeRef parentValue = NULL;
        AXError err = AXUIElementCopyAttributeValue(current, kAXParentAttribute, &parentValue);
        CFRelease(current);
        current = NULL;
        if (err != kAXErrorSuccess
            || parentValue == NULL
            || CFGetTypeID(parentValue) != AXUIElementGetTypeID()) {
            if (parentValue != NULL) CFRelease(parentValue);
            break;
        }
        current = (AXUIElementRef)parentValue;
    }
    if (current != NULL) CFRelease(current);
    return found;
}

static AXUIElementRef SayItAXCopyFocusedWindow(AXUIElementRef application) {
    if (application == NULL) return NULL;
    CFTypeRef windowValue = NULL;
    AXError err = AXUIElementCopyAttributeValue(application, kAXFocusedWindowAttribute, &windowValue);
    if (err != kAXErrorSuccess || windowValue == NULL || CFGetTypeID(windowValue) != AXUIElementGetTypeID()) {
        if (windowValue != NULL) {
            CFRelease(windowValue);
            windowValue = NULL;
        }
        err = AXUIElementCopyAttributeValue(application, kAXMainWindowAttribute, &windowValue);
    }
    if (err != kAXErrorSuccess || windowValue == NULL || CFGetTypeID(windowValue) != AXUIElementGetTypeID()) {
        if (windowValue != NULL) CFRelease(windowValue);
        return NULL;
    }
    return (AXUIElementRef)windowValue;
}

static NSDictionary *SayItRectDict(CGRect rect) {
    return @{
        @"x": @(rect.origin.x),
        @"y": @(rect.origin.y),
        @"width": @(rect.size.width),
        @"height": @(rect.size.height),
    };
}

static char *SayItAccessibilityContextJSON(
    uint32_t processId,
    uint32_t maxChars,
    bool includeVisibleText,
    bool includeFocusMetadata,
    char **error
) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"读取当前软件文本需要辅助功能权限");
        return NULL;
    }
    if (processId == 0) {
        SayItSetError(error, @"当前软件进程无效");
        return NULL;
    }
    if (IsSecureEventInputEnabled()) {
        return SayItCopyJSON(@{ @"secure": @YES }, error);
    }

    // 严格控制单次辅助功能读取总预算（180ms 内），绝不卡死目标进程。
    const CFAbsoluteTime deadline = CFAbsoluteTimeGetCurrent() + 0.18;
    AXUIElementRef application = AXUIElementCreateApplication((pid_t)processId);
    AXUIElementSetMessagingTimeout(application, 0.12f);

    bool enhancedEnabled = false;
    bool focusedIsWindowFallback = false;
    AXUIElementRef focusedWindow = NULL;
    CFTypeRef focusedValue = NULL;
    AXError focusedError = AXUIElementCopyAttributeValue(
        application,
        kAXFocusedUIElementAttribute,
        &focusedValue
    );
    if (focusedError != kAXErrorSuccess || focusedValue == NULL) {
        if (focusedValue != NULL) {
            CFRelease(focusedValue);
            focusedValue = NULL;
        }
        SayItAXEnableEnhancedUI(application);
        enhancedEnabled = true;
        focusedError = AXUIElementCopyAttributeValue(
            application,
            kAXFocusedUIElementAttribute,
            &focusedValue
        );
    }
    if (focusedError != kAXErrorSuccess || focusedValue == NULL) {
        if (focusedValue != NULL) {
            CFRelease(focusedValue);
            focusedValue = NULL;
        }
        focusedWindow = SayItAXCopyFocusedWindow(application);
        if (focusedWindow != NULL) {
            focusedValue = CFRetain(focusedWindow);
            focusedError = kAXErrorSuccess;
            focusedIsWindowFallback = true;
        } else {
            focusedError = kAXErrorNoValue;
        }
    }
    if (focusedError != kAXErrorSuccess || focusedValue == NULL) {
        if (focusedWindow != NULL) CFRelease(focusedWindow);
        CFRelease(application);
        SayItSetError(error, @"当前软件没有可读取的焦点文本区域或窗口");
        return NULL;
    }

    AXUIElementRef focused = (AXUIElementRef)focusedValue;
    AXUIElementSetMessagingTimeout(focused, 0.10f);
    if (SayItAXElementOrAncestorIsSecure(focused, 2)) {
        if (focusedWindow != NULL) CFRelease(focusedWindow);
        CFRelease(application);
        CFRelease(focusedValue);
        return SayItCopyJSON(@{ @"secure": @YES }, error);
    }

    NSUInteger limit = MAX((NSUInteger)1, MIN((NSUInteger)maxChars, (NSUInteger)6000));
    // Chromium、表格和跨子节点选区经常只在祖先元素暴露 AXSelectedText。
    // 最多向上检查 10 层，与 selection-hook 的被动读取策略保持一致。
    AXUIElementRef selectedElement = NULL;
    NSString *selectedText = SayItAXSelectedTextWithAncestors(focused, deadline, &selectedElement);
    if (selectedText.length == 0 && !enhancedEnabled && CFAbsoluteTimeGetCurrent() < deadline) {
        SayItAXEnableEnhancedUI(application);
        enhancedEnabled = true;
        selectedText = SayItAXSelectedTextWithAncestors(focused, deadline, &selectedElement);
    }

    NSString *focusedRole = nil;
    NSString *focusedText = nil;
    if (CFAbsoluteTimeGetCurrent() < deadline) {
        focusedRole = SayItAXStringAttribute(focused, kAXRoleAttribute);
        if (!SayItAXRoleIsNonTextFocusedValue(focusedRole) && CFAbsoluteTimeGetCurrent() < deadline) {
            focusedText = SayItAXStringAttribute(focused, kAXValueAttribute);
            if (focusedText.length > 0 && SayItStringLooksLikeUrl(focusedText)
                && ![focusedRole isEqualToString:@"AXTextField"]
                && ![focusedRole isEqualToString:@"AXTextArea"]
                && ![focusedRole isEqualToString:@"AXComboBox"]) {
                focusedText = nil;
            }
        }
    }

    NSMutableDictionary *result = [NSMutableDictionary dictionary];
    NSMutableSet<NSString *> *seen = [NSMutableSet set];
    BOOL truncated = NO;
    BOOL selectionTruncated = NO;

    if (includeFocusMetadata) {
        if (focusedWindow == NULL && CFAbsoluteTimeGetCurrent() < deadline) {
            focusedWindow = SayItAXCopyFocusedWindow(application);
        }
        if (focusedWindow != NULL && CFAbsoluteTimeGetCurrent() < deadline) {
            AXUIElementSetMessagingTimeout(focusedWindow, 0.06f);
            NSString *windowTitle = SayItAXStringAttribute(focusedWindow, kAXTitleAttribute);
            if (windowTitle.length > 0) {
                result[@"windowTitle"] = SayItTruncateAccessibilityText(windowTitle, 512);
            }
        }

        if (!focusedIsWindowFallback) {
            if (focusedRole.length > 0) {
                result[@"focusedRole"] = SayItTruncateAccessibilityText(focusedRole, 128);
            }
            if (CFAbsoluteTimeGetCurrent() < deadline) {
                NSString *focusedSubrole = SayItAXStringAttribute(focused, kAXSubroleAttribute);
                if (focusedSubrole.length > 0) {
                    result[@"focusedSubrole"] = SayItTruncateAccessibilityText(focusedSubrole, 128);
                }
            }
            if (CFAbsoluteTimeGetCurrent() < deadline) {
                NSString *focusedTitle = SayItAXStringAttribute(focused, kAXTitleAttribute);
                if (focusedTitle.length > 0) {
                    result[@"focusedTitle"] = SayItTruncateAccessibilityText(focusedTitle, 256);
                }
            }
            if (CFAbsoluteTimeGetCurrent() < deadline) {
                NSString *focusedIdentifier = SayItAXStringAttribute(focused, CFSTR("AXIdentifier"));
                if (focusedIdentifier.length > 0) {
                    result[@"focusedIdentifier"] = SayItTruncateAccessibilityText(focusedIdentifier, 256);
                }
            }
            if (CFAbsoluteTimeGetCurrent() < deadline) {
                NSString *focusedDomIdentifier = SayItAXStringAttribute(focused, CFSTR("AXDOMIdentifier"));
                if (focusedDomIdentifier.length > 0) {
                    result[@"focusedDomIdentifier"] = SayItTruncateAccessibilityText(focusedDomIdentifier, 256);
                }
            }
            if (CFAbsoluteTimeGetCurrent() < deadline) {
                CGRect focusedRect = CGRectZero;
                if (SayItAXElementRect(focused, &focusedRect)
                    && focusedRect.size.width > 0.0
                    && focusedRect.size.height > 0.0) {
                    result[@"focusedBounds"] = SayItRectDict(focusedRect);
                }
            }
        }
    }

    BOOL hasSelectedRange = NO;
    CFRange selectedRange = CFRangeMake(0, 0);
    if (!focusedIsWindowFallback
        && (includeFocusMetadata || focusedText.length > 0)
        && CFAbsoluteTimeGetCurrent() < deadline) {
        CFTypeRef rangeValue = NULL;
        AXError rangeError = AXUIElementCopyAttributeValue(
            focused,
            kAXSelectedTextRangeAttribute,
            &rangeValue
        );
        if (rangeError == kAXErrorSuccess
            && rangeValue != NULL
            && CFGetTypeID(rangeValue) == AXValueGetTypeID()
            && AXValueGetType((AXValueRef)rangeValue) == kAXValueCFRangeType) {
            if (AXValueGetValue((AXValueRef)rangeValue, kAXValueCFRangeType, &selectedRange)
                && selectedRange.location >= 0
                && selectedRange.length >= 0) {
                hasSelectedRange = YES;
                if (includeFocusMetadata) {
                    result[@"selectionLocation"] = @((NSUInteger)selectedRange.location);
                    result[@"selectionLength"] = @((NSUInteger)selectedRange.length);
                }
            }
        }
        if (rangeValue != NULL) CFRelease(rangeValue);
    }

    if (selectedText.length > 0) {
        if (selectedText.length > limit) {
            selectionTruncated = YES;
            truncated = YES;
        }
        NSString *limited = SayItTruncateAccessibilityText(selectedText, limit);
        result[@"selectedText"] = limited;
        NSString *trimmedKey = [[limited stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] lowercaseString];
        if (trimmedKey.length > 0) [seen addObject:trimmedKey];
        if (CFAbsoluteTimeGetCurrent() < deadline) {
            NSDictionary *bounds = SayItAXSelectionBounds(selectedElement ?: focused);
            if (bounds != nil) result[@"selectionBounds"] = bounds;
        }
        if (CFAbsoluteTimeGetCurrent() < deadline) {
            NSNumber *editable = SayItAXSelectionEditable(selectedElement ?: focused);
            if (editable != nil) result[@"selectionEditable"] = editable;
        }
    }

    if (focusedText.length > 0) {
        if (focusedText.length > limit) {
            truncated = YES;
        }
        NSString *limitedFocused = SayItTruncateAccessibilityText(focusedText, limit);
        result[@"focusedText"] = limitedFocused;
        NSString *trimmedKey = [[limitedFocused stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] lowercaseString];
        if (trimmedKey.length > 0) [seen addObject:trimmedKey];

        if (hasSelectedRange) {
            NSUInteger location = MIN((NSUInteger)selectedRange.location, focusedText.length);
            NSUInteger availableLength = focusedText.length - location;
            NSUInteger selectionLength = MIN((NSUInteger)selectedRange.length, availableLength);
            NSUInteger selectionEnd = location + selectionLength;
            NSUInteger contextStart = location > 256 ? location - 256 : 0;
            NSUInteger contextEnd = MIN(focusedText.length, selectionEnd + 256);
            NSRange contextRange = NSMakeRange(contextStart, contextEnd - contextStart);
            contextRange = [focusedText rangeOfComposedCharacterSequencesForRange:contextRange];
            NSString *caretContext = [focusedText substringWithRange:contextRange];
            if (caretContext.length > 0) {
                if (caretContext.length > limit) {
                    truncated = YES;
                }
                result[@"caretContext"] = SayItTruncateAccessibilityText(caretContext, limit);
            }
        }
    }

    result[@"truncated"] = @(truncated);
    result[@"selectionTruncated"] = @(selectionTruncated);

    if (includeVisibleText && CFAbsoluteTimeGetCurrent() < deadline) {
        NSMutableArray<NSString *> *visibleSegments = [NSMutableArray array];
        NSUInteger visibleChars = 0;
        NSUInteger visibleLimit = MIN(limit, (NSUInteger)2400);
        const NSUInteger maxSegments = 48;

        // 大文本控件（终端、编辑器等）优先取当前视口可见范围。
        if (focusedText.length > limit || focusedText.length == 0) {
            NSString *viewportText = SayItAXVisibleRangeText(focused, MIN(visibleLimit, (NSUInteger)1200));
            if (viewportText.length > 0) {
                SayItAppendVisibleSegment(
                    viewportText, 1200, visibleLimit, maxSegments, visibleSegments, seen, &visibleChars
                );
            }
        }

        // 阶段 A：优先扫描焦点所在内容容器（WebArea / ScrollArea / 聊天列表），避免先被侧栏或工具栏耗尽配额。
        AXUIElementRef contentContainer = SayItAXFindNearestContentContainer(focused, 6);
        if (contentContainer != NULL && CFAbsoluteTimeGetCurrent() < deadline) {
            SayItAXCollectVisibleTextFromRoot(
                contentContainer,
                NULL,
                8,
                110,
                maxSegments,
                visibleLimit,
                deadline,
                visibleSegments,
                seen,
                &visibleChars
            );
        }

        // 阶段 B：焦点容器文字较少（例如焦点在聊天输入框、对话列表在兄弟容器）时，补充扫描当前窗口。
        if (visibleChars < 400 && CFAbsoluteTimeGetCurrent() < deadline) {
            if (focusedWindow == NULL) {
                focusedWindow = SayItAXCopyFocusedWindow(application);
            }
            if (focusedWindow != NULL) {
                SayItAXCollectVisibleTextFromRoot(
                    focusedWindow,
                    contentContainer,
                    8,
                    160,
                    maxSegments,
                    visibleLimit,
                    deadline,
                    visibleSegments,
                    seen,
                    &visibleChars
                );
                // 首次在未开启增强无障碍的 Chromium/Electron 窗口内一无所获时，启用后重试一次。
                if (visibleSegments.count == 0
                    && focusedText.length == 0
                    && selectedText.length == 0
                    && !enhancedEnabled
                    && CFAbsoluteTimeGetCurrent() < deadline) {
                    SayItAXEnableEnhancedUI(application);
                    enhancedEnabled = true;
                    SayItAXCollectVisibleTextFromRoot(
                        focusedWindow,
                        NULL,
                        8,
                        120,
                        maxSegments,
                        visibleLimit,
                        deadline,
                        visibleSegments,
                        seen,
                        &visibleChars
                    );
                }
            }
        }
        if (contentContainer != NULL) CFRelease(contentContainer);
        if (visibleSegments.count > 0) {
            result[@"visibleText"] = visibleSegments;
        }
    }

    if (selectedElement != NULL) CFRelease(selectedElement);
    if (focusedWindow != NULL) CFRelease(focusedWindow);
    CFRelease(application);
    CFRelease(focusedValue);
    return SayItCopyJSON(result, error);
}

char *sayit_macos_accessibility_context_json(
    uint32_t processId,
    uint32_t maxChars,
    bool includeVisibleText,
    bool includeFocusMetadata,
    char **error
) {
    @autoreleasepool {
        return SayItAccessibilityContextJSON(
            processId,
            maxChars,
            includeVisibleText,
            includeFocusMetadata,
            error
        );
    }
}

static bool SayItAXLineAtPoint(
    AXUIElementRef startElement,
    CGPoint point,
    NSString **outLine,
    NSUInteger *outOffset
) {
    if (startElement == NULL || outLine == NULL || outOffset == NULL) return false;
    AXUIElementRef current = (AXUIElementRef)CFRetain(startElement);
    bool found = false;
    AXValueRef pointValue = AXValueCreate(kAXValueCGPointType, &point);
    if (pointValue == NULL) {
        CFRelease(current);
        return false;
    }

    for (NSUInteger depth = 0; current != NULL && depth <= 3; depth += 1) {
        AXUIElementSetMessagingTimeout(current, 0.08f);
        CFTypeRef rangeValue = NULL;
        AXError rangeError = AXUIElementCopyParameterizedAttributeValue(
            current,
            kAXRangeForPositionParameterizedAttribute,
            pointValue,
            &rangeValue
        );
        if (rangeError == kAXErrorSuccess
            && rangeValue != NULL
            && CFGetTypeID(rangeValue) == AXValueGetTypeID()
            && AXValueGetType((AXValueRef)rangeValue) == kAXValueCFRangeType) {
            CFRange charRange = CFRangeMake(0, 0);
            bool validChar = AXValueGetValue((AXValueRef)rangeValue, kAXValueCFRangeType, &charRange)
                && charRange.location >= 0;
            CFRelease(rangeValue);
            rangeValue = NULL;

            if (validChar) {
                // 优先取整行范围（kAXLineForIndex + kAXRangeForLine）。
                CFIndex charIndex = charRange.location;
                CFNumberRef indexNum = CFNumberCreate(kCFAllocatorDefault, kCFNumberCFIndexType, &charIndex);
                CFTypeRef lineNumValue = NULL;
                bool gotLineRange = false;
                CFRange lineRange = CFRangeMake(0, 0);
                if (indexNum != NULL) {
                    if (AXUIElementCopyParameterizedAttributeValue(
                            current,
                            kAXLineForIndexParameterizedAttribute,
                            indexNum,
                            &lineNumValue) == kAXErrorSuccess
                        && lineNumValue != NULL
                        && CFGetTypeID(lineNumValue) == CFNumberGetTypeID()) {
                        CFTypeRef lineRangeValue = NULL;
                        if (AXUIElementCopyParameterizedAttributeValue(
                                current,
                                kAXRangeForLineParameterizedAttribute,
                                lineNumValue,
                                &lineRangeValue) == kAXErrorSuccess
                            && lineRangeValue != NULL
                            && CFGetTypeID(lineRangeValue) == AXValueGetTypeID()
                            && AXValueGetType((AXValueRef)lineRangeValue) == kAXValueCFRangeType) {
                            gotLineRange = AXValueGetValue(
                                (AXValueRef)lineRangeValue,
                                kAXValueCFRangeType,
                                &lineRange
                            ) && lineRange.location >= 0 && lineRange.length > 0;
                        }
                        if (lineRangeValue != NULL) CFRelease(lineRangeValue);
                    }
                    if (lineNumValue != NULL) CFRelease(lineNumValue);
                    CFRelease(indexNum);
                }

                if (gotLineRange) {
                    if (lineRange.length > 2000) lineRange.length = 2000;
                    // 若控件能返回行边框，校验坐标确实落在行附近，避免某些软件返回陈旧行。
                    bool boundsValid = true;
                    AXValueRef lineRangeAx = AXValueCreate(kAXValueCFRangeType, &lineRange);
                    if (lineRangeAx != NULL) {
                        CFTypeRef boundsVal = NULL;
                        if (AXUIElementCopyParameterizedAttributeValue(
                                current,
                                kAXBoundsForRangeParameterizedAttribute,
                                lineRangeAx,
                                &boundsVal) == kAXErrorSuccess
                            && boundsVal != NULL
                            && CFGetTypeID(boundsVal) == AXValueGetTypeID()
                            && AXValueGetType((AXValueRef)boundsVal) == kAXValueCGRectType) {
                            CGRect lineRect = CGRectZero;
                            if (AXValueGetValue((AXValueRef)boundsVal, kAXValueCGRectType, &lineRect)
                                && lineRect.size.width > 0 && lineRect.size.height > 0) {
                                boundsValid = CGRectContainsPoint(CGRectInset(lineRect, -12.0, -12.0), point);
                            }
                        }
                        if (boundsVal != NULL) CFRelease(boundsVal);
                        CFRelease(lineRangeAx);
                    }
                    if (boundsValid) {
                        NSString *rawLine = SayItAXStringForRange(current, lineRange);
                        if (rawLine.length > 0) {
                            NSCharacterSet *ws = NSCharacterSet.whitespaceAndNewlineCharacterSet;
                            NSUInteger leading = 0;
                            while (leading < rawLine.length && [ws characterIsMember:[rawLine characterAtIndex:leading]]) {
                                leading += 1;
                            }
                            NSString *trimmed = [rawLine stringByTrimmingCharactersInSet:ws];
                            if (trimmed.length > 0) {
                                NSUInteger rawOffset = charIndex >= lineRange.location
                                    ? (NSUInteger)(charIndex - lineRange.location)
                                    : 0;
                                NSUInteger adjOffset = rawOffset > leading ? rawOffset - leading : 0;
                                *outLine = trimmed;
                                *outOffset = MIN(adjOffset, trimmed.length - 1);
                                found = true;
                                break;
                            }
                        }
                    }
                } else {
                    // 回退：部分浏览器/编辑器支持 RangeForPosition + StringForRange 但不支持 LineForIndex。
                    CFIndex start = charIndex > 80 ? charIndex - 80 : 0;
                    CFRange snippetRange = CFRangeMake(start, (charIndex - start) + 80);
                    NSString *snippet = SayItAXStringForRange(current, snippetRange);
                    if (snippet.length > 0) {
                        NSUInteger local = MIN((NSUInteger)(charIndex - start), snippet.length - 1);
                        NSRange lineSub = [snippet lineRangeForRange:NSMakeRange(local, 0)];
                        NSString *rawLine = [snippet substringWithRange:lineSub];
                        NSCharacterSet *ws = NSCharacterSet.whitespaceAndNewlineCharacterSet;
                        NSUInteger leading = 0;
                        while (leading < rawLine.length && [ws characterIsMember:[rawLine characterAtIndex:leading]]) {
                            leading += 1;
                        }
                        NSString *trimmed = [rawLine stringByTrimmingCharactersInSet:ws];
                        if (trimmed.length > 0) {
                            NSUInteger rawOffset = local >= lineSub.location ? (local - lineSub.location) : 0;
                            NSUInteger adjOffset = rawOffset > leading ? rawOffset - leading : 0;
                            *outLine = trimmed;
                            *outOffset = MIN(adjOffset, trimmed.length - 1);
                            found = true;
                            break;
                        }
                    }
                }
            }
        }
        if (rangeValue != NULL) CFRelease(rangeValue);

        if (depth == 3) break;
        NSString *role = SayItAXStringAttribute(current, kAXRoleAttribute);
        if ([role isEqualToString:@"AXWindow"]) break;
        CFTypeRef parentValue = NULL;
        AXError parentError = AXUIElementCopyAttributeValue(current, kAXParentAttribute, &parentValue);
        CFRelease(current);
        current = NULL;
        if (parentError != kAXErrorSuccess
            || parentValue == NULL
            || CFGetTypeID(parentValue) != AXUIElementGetTypeID()) {
            if (parentValue != NULL) CFRelease(parentValue);
            break;
        }
        current = (AXUIElementRef)parentValue;
    }

    if (current != NULL) CFRelease(current);
    CFRelease(pointValue);
    return found;
}

static bool SayItAXRoleIsTextInput(NSString *role) {
    return [role isEqualToString:@"AXTextField"]
        || [role isEqualToString:@"AXTextArea"]
        || [role isEqualToString:@"AXComboBox"]
        || [role isEqualToString:@"AXSearchField"];
}

static bool SayItAXElementIsFocused(AXUIElementRef element) {
    CFTypeRef focusedValue = NULL;
    AXError err = AXUIElementCopyAttributeValue(element, kAXFocusedAttribute, &focusedValue);
    bool focused = (err == kAXErrorSuccess
        && focusedValue != NULL
        && CFGetTypeID(focusedValue) == CFBooleanGetTypeID()
        && CFBooleanGetValue((CFBooleanRef)focusedValue));
    if (focusedValue != NULL) CFRelease(focusedValue);
    return focused;
}

/// 光标落在高度不超过 240pt 的当前聚焦可编辑输入框内时跳过指向（含其占位符子节点），
/// 避免把聊天输入框标签或占位符当作鼠标指着的内容，也不妨碍在大型编辑器内指文字。
static bool SayItAXElementOrAncestorIsCompactFocusedInput(AXUIElementRef element, NSUInteger maxAncestors) {
    if (element == NULL) return false;
    AXUIElementRef current = (AXUIElementRef)CFRetain(element);
    bool matched = false;
    for (NSUInteger depth = 0; current != NULL && depth <= maxAncestors; depth += 1) {
        NSString *role = SayItAXStringAttribute(current, kAXRoleAttribute);
        if ([role isEqualToString:@"AXWindow"]) break;
        if (SayItAXElementIsFocused(current)) {
            bool editable = SayItAXRoleIsTextInput(role)
                || [SayItAXSelectionEditable(current) boolValue];
            if (editable) {
                CGRect rect = CGRectZero;
                if (SayItAXElementRect(current, &rect)
                    && rect.size.height > 0.0
                    && rect.size.height <= 240.0) {
                    matched = true;
                    break;
                }
            }
        }
        if (depth == maxAncestors) break;
        CFTypeRef parentValue = NULL;
        AXError parentError = AXUIElementCopyAttributeValue(current, kAXParentAttribute, &parentValue);
        CFRelease(current);
        current = NULL;
        if (parentError != kAXErrorSuccess
            || parentValue == NULL
            || CFGetTypeID(parentValue) != AXUIElementGetTypeID()) {
            if (parentValue != NULL) CFRelease(parentValue);
            break;
        }
        current = (AXUIElementRef)parentValue;
        AXUIElementSetMessagingTimeout(current, 0.06f);
    }
    if (current != NULL) CFRelease(current);
    return matched;
}

char *sayit_macos_pointer_element_json(double x, double y, uint32_t processId, char **error) {
    @autoreleasepool {
        if (!AXIsProcessTrusted()) {
            SayItSetError(error, @"读取鼠标指向元素需要辅助功能权限");
            return NULL;
        }
        if (IsSecureEventInputEnabled()) {
            return SayItCopyJSON(@{ @"secure": @YES }, error);
        }
        if (processId == 0) {
            SayItSetError(error, @"鼠标指向目标进程无效");
            return NULL;
        }

        AXUIElementRef application = AXUIElementCreateApplication((pid_t)processId);
        AXUIElementSetMessagingTimeout(application, 0.12f);
        AXUIElementRef element = NULL;
        AXError err = AXUIElementCopyElementAtPosition(application, (float)x, (float)y, &element);
        if (err != kAXErrorSuccess || element == NULL) {
            if (element != NULL) {
                CFRelease(element);
                element = NULL;
            }
            SayItAXEnableEnhancedUI(application);
            err = AXUIElementCopyElementAtPosition(application, (float)x, (float)y, &element);
        }
        CFRelease(application);

        if (err != kAXErrorSuccess || element == NULL) {
            if (element != NULL) CFRelease(element);
            return SayItCopyJSON(@{ @"source": @"none" }, error);
        }
        AXUIElementSetMessagingTimeout(element, 0.10f);
        if (SayItAXElementOrAncestorIsSecure(element, 2)) {
            CFRelease(element);
            return SayItCopyJSON(@{ @"secure": @YES }, error);
        }
        if (SayItAXElementOrAncestorIsCompactFocusedInput(element, 4)) {
            CFRelease(element);
            return SayItCopyJSON(@{ @"source": @"focusedInput" }, error);
        }

        CGRect leafRect = CGRectZero;
        bool hasLeafRect = SayItAXElementRect(element, &leafRect)
            && leafRect.size.width > 0.0
            && leafRect.size.height > 0.0;
        NSDictionary *rectDict = hasLeafRect ? SayItRectDict(leafRect) : nil;

        // 第一级：按坐标取光标所在的整行原文。
        NSString *line = nil;
        NSUInteger offset = 0;
        if (SayItAXLineAtPoint(element, CGPointMake(x, y), &line, &offset) && line.length > 0) {
            CFRelease(element);
            NSMutableDictionary *payload = [NSMutableDictionary dictionaryWithDictionary:@{
                @"source": @"text",
                @"line": SayItTruncateAccessibilityText(line, 2000),
                @"offset": @(offset),
            }];
            if (rectDict != nil) payload[@"rect"] = rectDict;
            return SayItCopyJSON(payload, error);
        }

        // 第二级：光标下非输入小控件（高度不超过 80pt）的标签文字；输入控件的描述多为
        // "Message input" 等无障碍标签，不作为鼠标指向对象。
        if (hasLeafRect
            && leafRect.size.height <= 80.0
            && CGRectContainsPoint(CGRectInset(leafRect, -4.0, -4.0), CGPointMake(x, y))) {
            NSString *role = SayItAXStringAttribute(element, kAXRoleAttribute);
            if (!SayItAXRoleIsTextInput(role)) {
                NSString *text = nil;
                if ([role isEqualToString:@"AXStaticText"]) {
                    text = SayItAXStringAttribute(element, kAXValueAttribute);
                }
                if (text.length == 0) text = SayItAXStringAttribute(element, kAXTitleAttribute);
                if (text.length == 0) text = SayItAXStringAttribute(element, kAXDescriptionAttribute);
                NSString *trimmed = [text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
                if (trimmed.length > 0 && !SayItStringLooksLikeUrl(trimmed)) {
                    CFRelease(element);
                    return SayItCopyJSON(@{
                        @"source": @"control",
                        @"text": SayItTruncateAccessibilityText(trimmed, 400),
                        @"rect": rectDict,
                    }, error);
                }
            }
        }

        CFRelease(element);
        NSMutableDictionary *nonePayload = [NSMutableDictionary dictionaryWithDictionary:@{
            @"source": @"none",
        }];
        if (rectDict != nil) nonePayload[@"rect"] = rectDict;
        return SayItCopyJSON(nonePayload, error);
    }
}

static bool SayItWindowVisibleBounds(CGWindowID windowId, CGRect *outBounds) {
    CFArrayRef raw = CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, windowId);
    NSArray *windows = CFBridgingRelease(raw);
    NSDictionary *window = windows.firstObject;
    if (window == nil) return false;
    NSNumber *isOnscreen = window[(id)kCGWindowIsOnscreen];
    NSNumber *alpha = window[(id)kCGWindowAlpha];
    NSDictionary *boundsDict = window[(id)kCGWindowBounds];
    if ((isOnscreen != nil && !isOnscreen.boolValue) || alpha.doubleValue <= 0.0 || boundsDict == nil) {
        return false;
    }
    CGRect bounds = CGRectZero;
    if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)boundsDict, &bounds)) {
        return false;
    }
    if (!isfinite(bounds.origin.x) || !isfinite(bounds.origin.y)
        || bounds.size.width < 2.0 || bounds.size.height < 2.0) {
        return false;
    }
    if (outBounds != NULL) *outBounds = bounds;
    return true;
}

bool sayit_macos_window_bounds(uint32_t windowId, SayItRect *outRect) {
    if (outRect == NULL || windowId == 0) return false;
    @autoreleasepool {
        CGRect bounds = CGRectZero;
        if (!SayItWindowVisibleBounds((CGWindowID)windowId, &bounds)) {
            return false;
        }
        outRect->x = bounds.origin.x;
        outRect->y = bounds.origin.y;
        outRect->width = bounds.size.width;
        outRect->height = bounds.size.height;
        return true;
    }
}

static CGImageRef SayItCaptureWindowImageInternal(
    CGWindowID windowId,
    const CGRect *globalCropRect,
    uint32_t maxSide,
    uint32_t timeoutMs,
    CGRect *outCapturedGlobalRect,
    NSString **message
) {
    CGRect visibleBounds = CGRectZero;
    if (!SayItWindowVisibleBounds(windowId, &visibleBounds)) {
        *message = @"目标窗口已关闭、最小化或不可见";
        return NULL;
    }

    if (@available(macOS 14.0, *)) {
        const int64_t timeoutNs = (int64_t)MAX((uint32_t)500, timeoutMs) * (int64_t)NSEC_PER_MSEC;
        __block SCShareableContent *content = nil;
        __block NSError *contentError = nil;
        dispatch_semaphore_t contentReady = dispatch_semaphore_create(0);
        [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES completionHandler:^(SCShareableContent *value, NSError *valueError) {
            content = value;
            contentError = valueError;
            dispatch_semaphore_signal(contentReady);
        }];
        if (dispatch_semaphore_wait(contentReady, dispatch_time(DISPATCH_TIME_NOW, timeoutNs)) != 0) {
            *message = @"获取 macOS 可共享窗口列表超时";
            return NULL;
        }
        SCWindow *window = nil;
        for (SCWindow *candidate in content.windows) {
            if (candidate.windowID == windowId) {
                window = candidate;
                break;
            }
        }
        if (window == nil) {
            *message = contentError.localizedDescription ?: @"目标窗口不在 macOS 可共享内容中";
            return NULL;
        }

        SCContentFilter *filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
        double scale = filter.pointPixelScale > 0.0f ? (double)filter.pointPixelScale : 2.0;
        CGRect targetGlobalRect = window.frame;
        SCStreamConfiguration *configuration = [[SCStreamConfiguration alloc] init];
        configuration.showsCursor = NO;
        configuration.ignoreShadowsSingleWindow = YES;

        if (globalCropRect != NULL) {
            CGRect clamped = CGRectIntersection(*globalCropRect, window.frame);
            if (CGRectIsNull(clamped) || clamped.size.width < 2.0 || clamped.size.height < 2.0) {
                *message = @"局部截图区域超出目标窗口范围";
                return NULL;
            }
            targetGlobalRect = clamped;
            configuration.sourceRect = CGRectMake(
                clamped.origin.x - window.frame.origin.x,
                clamped.origin.y - window.frame.origin.y,
                clamped.size.width,
                clamped.size.height
            );
        }

        size_t sourceWidth = MAX((size_t)1, (size_t)llround(targetGlobalRect.size.width * scale));
        size_t sourceHeight = MAX((size_t)1, (size_t)llround(targetGlobalRect.size.height * scale));
        double outputScale = (maxSide > 0 && MAX(sourceWidth, sourceHeight) > maxSide)
            ? (double)maxSide / (double)MAX(sourceWidth, sourceHeight)
            : 1.0;
        configuration.width = MAX((size_t)1, (size_t)llround(sourceWidth * outputScale));
        configuration.height = MAX((size_t)1, (size_t)llround(sourceHeight * outputScale));
        if (outCapturedGlobalRect != NULL) *outCapturedGlobalRect = targetGlobalRect;

        __block CGImageRef captured = NULL;
        __block NSError *captureError = nil;
        dispatch_semaphore_t captureReady = dispatch_semaphore_create(0);
        [SCScreenshotManager captureImageWithFilter:filter configuration:configuration completionHandler:^(CGImageRef image, NSError *valueError) {
            if (image != NULL) captured = CGImageRetain(image);
            captureError = valueError;
            dispatch_semaphore_signal(captureReady);
        }];
        if (dispatch_semaphore_wait(captureReady, dispatch_time(DISPATCH_TIME_NOW, timeoutNs)) != 0) {
            *message = @"等待 macOS 窗口截图超时";
            return NULL;
        }
        if (captured == NULL) *message = captureError.localizedDescription ?: @"macOS 未返回窗口截图";
        return captured;
    }
    *message = @"当前 macOS 版本不支持 ScreenCaptureKit 单窗截图";
    return NULL;
}

static bool SayItEncodeCGImagePNG(
    CGImageRef image,
    uint32_t maxSide,
    SayItByteBuffer *output,
    char **error
) {
    size_t sourceWidth = CGImageGetWidth(image);
    size_t sourceHeight = CGImageGetHeight(image);
    CGImageRef imageToEncode = image;
    CGImageRef scaledImage = NULL;

    if (maxSide > 0 && MAX(sourceWidth, sourceHeight) > maxSide) {
        double scale = (double)maxSide / (double)MAX(sourceWidth, sourceHeight);
        size_t targetWidth = MAX((size_t)1, (size_t)llround(sourceWidth * scale));
        size_t targetHeight = MAX((size_t)1, (size_t)llround(sourceHeight * scale));
        CGColorSpaceRef colorSpace = CGColorSpaceCreateDeviceRGB();
        CGContextRef context = CGBitmapContextCreate(
            NULL, targetWidth, targetHeight, 8, targetWidth * 4, colorSpace,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big
        );
        CGColorSpaceRelease(colorSpace);
        if (context == NULL) {
            SayItSetError(error, @"创建 macOS 缩放截图失败");
            return false;
        }
        CGContextSetInterpolationQuality(context, kCGInterpolationHigh);
        CGContextDrawImage(context, CGRectMake(0, 0, targetWidth, targetHeight), image);
        scaledImage = CGBitmapContextCreateImage(context);
        CGContextRelease(context);
        if (scaledImage == NULL) {
            SayItSetError(error, @"生成 macOS 缩放截图失败");
            return false;
        }
        imageToEncode = scaledImage;
    }

    NSMutableData *png = [NSMutableData data];
    CGImageDestinationRef destination = CGImageDestinationCreateWithData(
        (__bridge CFMutableDataRef)png,
        CFSTR("public.png"),
        1,
        NULL
    );
    bool encoded = false;
    if (destination != NULL) {
        CGImageDestinationAddImage(destination, imageToEncode, NULL);
        encoded = CGImageDestinationFinalize(destination);
        CFRelease(destination);
    }
    uint32_t outWidth = (uint32_t)CGImageGetWidth(imageToEncode);
    uint32_t outHeight = (uint32_t)CGImageGetHeight(imageToEncode);
    if (scaledImage != NULL) CGImageRelease(scaledImage);

    if (!encoded || png.length == 0) {
        SayItSetError(error, @"编码 macOS 窗口截图失败");
        return false;
    }
    output->data = malloc(png.length);
    if (output->data == NULL) {
        SayItSetError(error, @"分配窗口截图内存失败");
        return false;
    }
    memcpy(output->data, png.bytes, png.length);
    output->length = png.length;
    output->width = outWidth;
    output->height = outHeight;
    return true;
}

bool sayit_macos_capture_window_png(uint32_t windowId, uint32_t maxSide, SayItByteBuffer *output, char **error) {
    if (output == NULL || windowId == 0) {
        SayItSetError(error, @"窗口截图参数无效");
        return false;
    }
    if (!SayItScreenCaptureAccess(false)) {
        SayItSetError(error, @"窗口 OCR 需要屏幕录制权限，请在系统设置 → 隐私与安全性 → 屏幕录制中允许当前运行的说吧!进程；授权后请完全退出并重新启动应用");
        return false;
    }
    @autoreleasepool {
        NSString *captureError = nil;
        CGImageRef image = SayItCaptureWindowImageInternal(
            (CGWindowID)windowId,
            NULL,
            maxSide,
            2500,
            NULL,
            &captureError
        );
        if (image == NULL) {
            SayItSetError(error, captureError ?: @"macOS 未返回目标窗口截图，请检查屏幕录制权限");
            return false;
        }
        bool ok = SayItEncodeCGImagePNG(image, maxSide, output, error);
        CGImageRelease(image);
        return ok;
    }
}

bool sayit_macos_capture_window_region_png(
    uint32_t windowId,
    double left,
    double top,
    double width,
    double height,
    SayItRect *capturedRect,
    SayItByteBuffer *output,
    char **error
) {
    if (output == NULL || windowId == 0 || width < 2.0 || height < 2.0) {
        SayItSetError(error, @"局部窗口截图参数无效");
        return false;
    }
    if (!SayItScreenCaptureAccess(false)) {
        SayItSetError(error, @"局部 OCR 需要屏幕录制权限");
        return false;
    }
    @autoreleasepool {
        CGRect requestRect = CGRectMake(left, top, width, height);
        CGRect actualRect = CGRectZero;
        NSString *captureError = nil;
        CGImageRef image = SayItCaptureWindowImageInternal(
            (CGWindowID)windowId,
            &requestRect,
            0,
            1200,
            &actualRect,
            &captureError
        );
        if (image == NULL) {
            SayItSetError(error, captureError ?: @"macOS 未返回局部窗口截图");
            return false;
        }
        bool ok = SayItEncodeCGImagePNG(image, 0, output, error);
        CGImageRelease(image);
        if (ok && capturedRect != NULL) {
            capturedRect->x = actualRect.origin.x;
            capturedRect->y = actualRect.origin.y;
            capturedRect->width = actualRect.size.width;
            capturedRect->height = actualRect.size.height;
        }
        return ok;
    }
}

char *sayit_macos_vision_ocr_png(const uint8_t *bytes, size_t length, char **error) {
    if (bytes == NULL || length == 0) {
        SayItSetError(error, @"OCR 图片为空");
        return NULL;
    }
    @autoreleasepool {
        NSData *data = [NSData dataWithBytes:bytes length:length];
        NSBitmapImageRep *bitmap = [NSBitmapImageRep imageRepWithData:data];
        CGImageRef image = bitmap.CGImage;
        if (image == NULL) {
            SayItSetError(error, @"macOS Vision 无法解码 OCR 图片");
            return NULL;
        }
        VNRecognizeTextRequest *request = [[VNRecognizeTextRequest alloc] init];
        request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
        request.usesLanguageCorrection = YES;
        if (@available(macOS 13.0, *)) request.automaticallyDetectsLanguage = YES;
        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
        NSError *visionError = nil;
        if (![handler performRequests:@[request] error:&visionError] && visionError != nil) {
            SayItSetError(error, [NSString stringWithFormat:@"macOS Vision OCR 失败：%@", visionError.localizedDescription]);
            return NULL;
        }
        NSMutableArray *blocks = [NSMutableArray array];
        for (VNRecognizedTextObservation *observation in request.results ?: @[]) {
            VNRecognizedText *candidate = [observation topCandidates:1].firstObject;
            if (candidate == nil || candidate.string.length == 0) continue;
            CGRect box = observation.boundingBox;
            [blocks addObject:@{
                @"text": candidate.string,
                @"confidence": @(candidate.confidence),
                @"left": @(box.origin.x),
                @"top": @(1.0 - CGRectGetMaxY(box)),
                @"right": @(CGRectGetMaxX(box)),
                @"bottom": @(1.0 - box.origin.y),
            }];
        }
        return SayItCopyJSON(blocks, error);
    }
}

@interface SayItFinalDraftObserver : NSObject
@property(nonatomic) pid_t processId;
@property(nonatomic) uint32_t maxChars;
@property(nonatomic) SayItFinalDraftObserverCallback callback;
@property(nonatomic) void *context;
@property(nonatomic) AXObserverRef observer;
@property(nonatomic) AXUIElementRef applicationElement;
@property(nonatomic) AXUIElementRef focusedElement;
@property(nonatomic) CFMachPortRef eventTap;
@property(nonatomic) CFRunLoopRef runLoop;
@property(nonatomic) dispatch_semaphore_t ready;
@property(nonatomic) dispatch_semaphore_t stopped;
@property(nonatomic) BOOL didStop;
@property(nonatomic, copy) NSString *startupError;
@property(nonatomic, copy) NSDictionary *initialSnapshot;
@property(atomic, copy) NSString *latestValue;
@end

static NSDictionary *SayItFinalDraftSnapshot(AXUIElementRef element, uint32_t maxChars) {
    if (element == NULL) return nil;
    NSString *value = SayItAXStringAttribute(element, kAXValueAttribute);
    if (value == nil) return nil;
    NSUInteger limit = MAX((NSUInteger)1, (NSUInteger)maxChars);
    BOOL truncated = value.length > limit;
    NSString *limited = truncated ? SayItTruncateAccessibilityText(value, limit) : value;
    CFTypeRef rangeValue = NULL;
    AXError rangeError = AXUIElementCopyAttributeValue(element, kAXSelectedTextRangeAttribute, &rangeValue);
    if (rangeError != kAXErrorSuccess
        || rangeValue == NULL
        || CFGetTypeID(rangeValue) != AXValueGetTypeID()
        || AXValueGetType((AXValueRef)rangeValue) != kAXValueCFRangeType) {
        if (rangeValue != NULL) CFRelease(rangeValue);
        return nil;
    }
    CFRange range = CFRangeMake(0, 0);
    BOOL valid = AXValueGetValue((AXValueRef)rangeValue, kAXValueCFRangeType, &range)
        && range.location >= 0
        && range.length >= 0;
    CFRelease(rangeValue);
    if (!valid) return nil;
    return @{
        @"value": limited ?: @"",
        @"selectionLocation": @((NSUInteger)range.location),
        @"selectionLength": @((NSUInteger)range.length),
        @"truncated": @(truncated),
    };
}

static void SayItFinalDraftInvokeCallback(
    SayItFinalDraftObserver *owner,
    uint32_t kind,
    const char *text
) {
    @synchronized (owner) {
        if (owner.didStop || owner.callback == NULL) return;
        owner.callback(owner.context, kind, text);
    }
}

static void SayItFinalDraftAXCallback(
    AXObserverRef observer,
    AXUIElementRef element,
    CFStringRef notification,
    void *context
) {
    (void)observer;
    SayItFinalDraftObserver *owner = (__bridge SayItFinalDraftObserver *)context;
    if (owner == nil) return;
    if (CFEqual(notification, kAXFocusedUIElementChangedNotification)) {
        SayItFinalDraftInvokeCallback(owner, 2, NULL);
        return;
    }
    if (element != owner.focusedElement) return;
    NSDictionary *snapshot = SayItFinalDraftSnapshot(owner.focusedElement, owner.maxChars);
    if ([snapshot[@"truncated"] boolValue]) {
        SayItFinalDraftInvokeCallback(owner, 1, NULL);
        return;
    }
    NSString *value = snapshot[@"value"];
    owner.latestValue = value;
    SayItFinalDraftInvokeCallback(owner, 1, value.UTF8String);
}

static CGEventRef SayItFinalDraftEventCallback(
    CGEventTapProxy proxy,
    CGEventType type,
    CGEventRef event,
    void *context
) {
    (void)proxy;
    SayItFinalDraftObserver *owner = (__bridge SayItFinalDraftObserver *)context;
    if (owner == nil) return event;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (owner.eventTap != NULL) CGEventTapEnable(owner.eventTap, true);
        return event;
    }
    if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != owner.processId) {
        return event;
    }
    if (type == kCGEventKeyDown) {
        int64_t keyCode = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
        if (keyCode == 36 || keyCode == 76) {
            NSString *value = owner.latestValue;
            SayItFinalDraftInvokeCallback(owner, 3, value.UTF8String);
        }
    } else if (type == kCGEventLeftMouseDown) {
        NSString *value = owner.latestValue;
        SayItFinalDraftInvokeCallback(owner, 4, value.UTF8String);
    }
    return event;
}

@implementation SayItFinalDraftObserver
- (void)startOnThread {
    @autoreleasepool {
        self.applicationElement = AXUIElementCreateApplication(self.processId);
        if (self.applicationElement == NULL) {
            self.startupError = @"无法创建目标应用辅助功能元素";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        AXUIElementSetMessagingTimeout(self.applicationElement, 0.2f);
        CFTypeRef focused = NULL;
        AXError focusedError = AXUIElementCopyAttributeValue(
            self.applicationElement,
            kAXFocusedUIElementAttribute,
            &focused
        );
        if (focusedError != kAXErrorSuccess || focused == NULL || CFGetTypeID(focused) != AXUIElementGetTypeID()) {
            if (focused != NULL) CFRelease(focused);
            self.startupError = @"当前应用没有可观察的焦点输入框";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        self.focusedElement = (AXUIElementRef)focused;
        AXUIElementSetMessagingTimeout(self.focusedElement, 0.15f);
        CFTypeRef subrole = NULL;
        AXError subroleError = AXUIElementCopyAttributeValue(self.focusedElement, kAXSubroleAttribute, &subrole);
        BOOL secure = subroleError == kAXErrorSuccess
            && subrole != NULL
            && CFGetTypeID(subrole) == CFStringGetTypeID()
            && CFEqual(subrole, kAXSecureTextFieldSubrole);
        if (subrole != NULL) CFRelease(subrole);
        if (secure) {
            self.startupError = @"安全输入框不会启动最终草稿观察";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        NSNumber *editable = SayItAXSelectionEditable(self.focusedElement);
        if (editable == nil || !editable.boolValue) {
            self.startupError = @"当前焦点控件不是可安全观察的输入框";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        self.initialSnapshot = SayItFinalDraftSnapshot(self.focusedElement, self.maxChars);
        if (self.initialSnapshot == nil) {
            self.startupError = @"焦点输入框没有暴露完整文本与光标范围";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        self.latestValue = self.initialSnapshot[@"value"];
        AXError observerError = AXObserverCreate(self.processId, SayItFinalDraftAXCallback, &_observer);
        if (observerError != kAXErrorSuccess || self.observer == NULL) {
            self.startupError = @"无法创建输入框值变化观察器";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        AXError valueError = AXObserverAddNotification(
            self.observer,
            self.focusedElement,
            kAXValueChangedNotification,
            (__bridge void *)self
        );
        if (valueError != kAXErrorSuccess) {
            self.startupError = @"当前输入框不支持值变化通知";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        (void)AXObserverAddNotification(
            self.observer,
            self.focusedElement,
            kAXSelectedTextChangedNotification,
            (__bridge void *)self
        );
        (void)AXObserverAddNotification(
            self.observer,
            self.applicationElement,
            kAXFocusedUIElementChangedNotification,
            (__bridge void *)self
        );

        CGEventMask mask = CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventLeftMouseDown);
        self.eventTap = CGEventTapCreate(
            kCGSessionEventTap,
            kCGTailAppendEventTap,
            kCGEventTapOptionListenOnly,
            mask,
            SayItFinalDraftEventCallback,
            (__bridge void *)self
        );
        if (self.eventTap == NULL) {
            self.startupError = @"无法创建最终草稿发送动作监听器";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        self.runLoop = CFRunLoopGetCurrent();
        CFRetain(self.runLoop);
        CFRunLoopAddSource(
            self.runLoop,
            AXObserverGetRunLoopSource(self.observer),
            kCFRunLoopCommonModes
        );
        CFRunLoopSourceRef tapSource = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, self.eventTap, 0);
        CFRunLoopAddSource(self.runLoop, tapSource, kCFRunLoopCommonModes);
        CFRelease(tapSource);
        CGEventTapEnable(self.eventTap, true);
        dispatch_semaphore_signal(self.ready);
        BOOL stoppedEarly = NO;
        @synchronized (self) {
            stoppedEarly = self.didStop;
        }
        if (stoppedEarly) {
            dispatch_semaphore_signal(self.stopped);
            return;
        }
        CFRunLoopRun();
        dispatch_semaphore_signal(self.stopped);
    }
}
- (void)stop {
    @synchronized (self) {
        if (self.didStop) return;
        self.didStop = YES;
        self.callback = NULL;
        self.context = NULL;
    }
    if (self.eventTap != NULL) {
        CGEventTapEnable(self.eventTap, false);
        CFMachPortInvalidate(self.eventTap);
    }
    if (self.runLoop != NULL) {
        CFRunLoopStop(self.runLoop);
        dispatch_semaphore_wait(self.stopped, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC));
    }
}
- (void)dealloc {
    if (_observer != NULL) CFRelease(_observer);
    if (_applicationElement != NULL) CFRelease(_applicationElement);
    if (_focusedElement != NULL) CFRelease(_focusedElement);
    if (_eventTap != NULL) CFRelease(_eventTap);
    if (_runLoop != NULL) CFRelease(_runLoop);
}
@end

void *sayit_macos_final_draft_observer_start(
    uint32_t processId,
    uint32_t maxChars,
    SayItFinalDraftObserverCallback callback,
    void *context,
    char **initialJson,
    char **error
) {
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"最终草稿观察需要辅助功能权限");
        return NULL;
    }
    if (processId == 0 || callback == NULL || initialJson == NULL) {
        SayItSetError(error, @"最终草稿观察参数无效");
        return NULL;
    }
    if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != (pid_t)processId) {
        SayItSetError(error, @"最终草稿观察目标已不在前台");
        return NULL;
    }
    SayItFinalDraftObserver *owner = [[SayItFinalDraftObserver alloc] init];
    owner.processId = (pid_t)processId;
    owner.maxChars = maxChars;
    owner.callback = callback;
    owner.context = context;
    owner.ready = dispatch_semaphore_create(0);
    owner.stopped = dispatch_semaphore_create(0);
    [NSThread detachNewThreadSelector:@selector(startOnThread) toTarget:owner withObject:nil];
    if (dispatch_semaphore_wait(owner.ready, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) {
        [owner stop];
        SayItSetError(error, @"启动最终草稿观察器超时");
        return NULL;
    }
    if (owner.startupError != nil) {
        [owner stop];
        SayItSetError(error, owner.startupError);
        return NULL;
    }
    *initialJson = SayItCopyJSON(owner.initialSnapshot, error);
    if (*initialJson == NULL) {
        [owner stop];
        return NULL;
    }
    return (void *)CFBridgingRetain(owner);
}

char *sayit_macos_final_draft_observer_snapshot(void *handle, char **error) {
    if (handle == NULL) {
        SayItSetError(error, @"最终草稿观察器不存在");
        return NULL;
    }
    SayItFinalDraftObserver *owner = (__bridge SayItFinalDraftObserver *)handle;
    NSDictionary *snapshot = SayItFinalDraftSnapshot(owner.focusedElement, owner.maxChars);
    if (snapshot == nil) {
        SayItSetError(error, @"当前输入框已无法读取");
        return NULL;
    }
    if (![snapshot[@"truncated"] boolValue]) {
        owner.latestValue = snapshot[@"value"];
    }
    return SayItCopyJSON(snapshot, error);
}

void sayit_macos_final_draft_observer_stop(void *handle) {
    if (handle == NULL) return;
    SayItFinalDraftObserver *owner = CFBridgingRelease(handle);
    [owner stop];
}

@interface SayItKeyboardTap : NSObject {
@public
    atomic_bool _stopped;
}
@property(nonatomic) SayItCapsLockCallback capsLockCallback;
@property(nonatomic) SayItFnKeyCallback fnKeyCallback;
@property(nonatomic) SayItEscapeCallback escapeCallback;
@property(nonatomic) SayItMouseSideCallback mouseSideCallback;
@property(nonatomic) void *context;
@property(nonatomic) CFMachPortRef tap;
@property(nonatomic) CFRunLoopRef runLoop;
@property(nonatomic) CFRunLoopTimerRef healthTimer;
@property(nonatomic) dispatch_semaphore_t ready;
@property(nonatomic, copy) NSString *startupError;
@property(nonatomic) bool monitorCapsLock;
@property(nonatomic) bool monitorFnKey;
@property(nonatomic) bool monitorEscape;
@property(nonatomic) bool monitorMouseSide;
@property(nonatomic) bool monitorMediaKey;
@property(nonatomic) io_connect_t hidConnection;
@property(nonatomic) IOHIDManagerRef hidManager;
@property(nonatomic) CFAbsoluteTime lastCapsLockEventAt;
@property(nonatomic) bool rawCapsLockPressed;
@property(nonatomic) bool rawCapsLockActive;
@property(nonatomic) bool fnKeyPressed;
@end

static void SayItHIDInputValueCallback(
    void *context,
    IOReturn result,
    void *sender,
    IOHIDValueRef value
) {
    (void)sender;
    if (result != kIOReturnSuccess || value == NULL || context == NULL) return;
    SayItKeyboardTap *owner = (__bridge SayItKeyboardTap *)context;
    IOHIDElementRef element = IOHIDValueGetElement(value);
    if (element == NULL
        || IOHIDElementGetUsagePage(element) != kHIDPage_KeyboardOrKeypad
        || IOHIDElementGetUsage(element) != kHIDUsage_KeyboardCapsLock) {
        return;
    }
    bool pressed = IOHIDValueGetIntegerValue(value) != 0;
    if (pressed && !owner.rawCapsLockPressed && owner.capsLockCallback != NULL) {
        CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
        owner.capsLockCallback(owner.context, (uint64_t)flags, true);
    }
    owner.rawCapsLockPressed = pressed;
}

static CGEventRef SayItKeyboardEventCallback(CGEventTapProxy proxy, CGEventType type, CGEventRef event, void *context) {
    SayItKeyboardTap *owner = (__bridge SayItKeyboardTap *)context;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (atomic_load_explicit(&owner->_stopped, memory_order_acquire)) return event;
        if (owner.tap != NULL) CGEventTapEnable(owner.tap, true);
        return event;
    }
    if (owner.monitorMouseSide && (type == kCGEventOtherMouseDown || type == kCGEventOtherMouseUp)) {
        int64_t buttonNumber = CGEventGetIntegerValueField(event, kCGMouseEventButtonNumber);
        uint16_t vk = 0;
        if (buttonNumber == 2) vk = 0x04;
        else if (buttonNumber == 3) vk = 0x05;
        else if (buttonNumber == 4) vk = 0x06;
        else if (buttonNumber == 5) vk = 0x101;
        else if (buttonNumber == 6) vk = 0x102;
        if (vk != 0) {
            bool pressed = (type == kCGEventOtherMouseDown);
            bool replay = false;
            bool swallow = owner.mouseSideCallback != NULL
                && owner.mouseSideCallback(owner.context, vk, pressed, (uint64_t)CGEventGetFlags(event),
                                           CGEventGetTimestamp(event), &replay);
            if (replay && !pressed && (buttonNumber == 3 || buttonNumber == 4)) {
                // 只向后续监听器补发按下，随后放行原始抬起，避免再次触发自己的快捷键。
                CGEventRef down = CGEventCreateCopy(event);
                if (down != NULL) {
                    CGEventSetType(down, kCGEventOtherMouseDown);
                    CGEventTapPostEvent(proxy, down);
                    CFRelease(down);
                    return event;
                }
                NSLog(@"[hotkey] 无法复制侧键事件，跳过短按补发");
            }
            return swallow ? NULL : event;
        }
        return event;
    }
    if (owner.monitorMediaKey && type == NX_SYSDEFINED) {
        bool swallow = false;
        @autoreleasepool {
            NSEvent *nsEvent = [NSEvent eventWithCGEvent:event];
            if (nsEvent != nil && nsEvent.type == NSEventTypeSystemDefined && nsEvent.subtype == 8) {
                NSInteger data1 = nsEvent.data1;
                int keyCode = (int)((data1 & 0xFFFF0000) >> 16);
                int keyFlags = (int)(data1 & 0x0000FFFF);
                int keyState = (keyFlags & 0xFF00) >> 8;
                if (keyState == 0x0A || keyState == 0x0B) {
                    uint16_t vk = 0;
                    switch (keyCode) {
                        case NX_KEYTYPE_SOUND_UP: vk = 0xAF; break;
                        case NX_KEYTYPE_SOUND_DOWN: vk = 0xAE; break;
                        case NX_KEYTYPE_MUTE: vk = 0xAD; break;
                        case NX_KEYTYPE_PLAY: vk = 0xB3; break;
                        case NX_KEYTYPE_NEXT:
                        case NX_KEYTYPE_FAST: vk = 0xB0; break;
                        case NX_KEYTYPE_PREVIOUS:
                        case NX_KEYTYPE_REWIND: vk = 0xB1; break;
                        default: break;
                    }
                    if (vk != 0 && owner.mouseSideCallback != NULL) {
                        bool pressed = (keyState == 0x0A);
                        swallow = owner.mouseSideCallback(
                            owner.context,
                            vk,
                            pressed,
                            (uint64_t)CGEventGetFlags(event),
                            CGEventGetTimestamp(event), NULL
                        );
                    }
                }
            }
        }
        return swallow ? NULL : event;
    }
    int64_t keyCode = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
    if (owner.monitorFnKey && type == kCGEventFlagsChanged && keyCode == 63) {
        CGEventFlags flags = CGEventGetFlags(event);
        bool pressed = (flags & kCGEventFlagMaskSecondaryFn) != 0;
        if (pressed == owner.fnKeyPressed) return NULL;
        owner.fnKeyPressed = pressed;
        bool swallow = owner.fnKeyCallback != NULL
            && owner.fnKeyCallback(owner.context, pressed, (uint64_t)flags);
        return swallow ? NULL : event;
    }
    if (owner.monitorEscape && keyCode == 53 && (type == kCGEventKeyDown || type == kCGEventKeyUp)) {
        bool swallow = owner.escapeCallback != NULL
            && owner.escapeCallback(owner.context, type == kCGEventKeyDown);
        return swallow ? NULL : event;
    }
    if (!owner.monitorCapsLock || type != kCGEventFlagsChanged || keyCode != 57) return event;
    CFAbsoluteTime now = CFAbsoluteTimeGetCurrent();
    bool duplicated = owner.lastCapsLockEventAt > 0 && now - owner.lastCapsLockEventAt < 0.12;
    owner.lastCapsLockEventAt = now;
    bool swallow = false;
    if (owner.capsLockCallback != NULL) {
        // HID 已负责触发听写时仅依据当前事件修饰键查询是否需要吞掉事件，避免跨 RunLoop Source 乱序。
        bool trigger = !owner.rawCapsLockActive && !duplicated;
        swallow = owner.capsLockCallback(owner.context, (uint64_t)CGEventGetFlags(event), trigger);
    }
    // 只有命中 Caps Lock 绑定被吞掉时才强行写回关闭大写锁灯，未匹配的修饰组合保留系统行为。
    if (swallow && owner.hidConnection != IO_OBJECT_NULL) {
        IOHIDSetModifierLockState(owner.hidConnection, kIOHIDCapsLockState, false);
    }
    return swallow ? NULL : event;
}

static void SayItKeyboardTapHealthTimerCallback(CFRunLoopTimerRef timer, void *info) {
    (void)timer;
    if (info == NULL) return;
    SayItKeyboardTap *owner = (__bridge SayItKeyboardTap *)info;
    if (atomic_load_explicit(&owner->_stopped, memory_order_acquire)) return;
    if (owner.tap == NULL || !CFMachPortIsValid(owner.tap)) return;
    if (!CGEventTapIsEnabled(owner.tap)) {
        CGEventTapEnable(owner.tap, true);
    }
}

@implementation SayItKeyboardTap
- (instancetype)init {
    self = [super init];
    if (self != nil) {
        atomic_init(&_stopped, false);
    }
    return self;
}
- (void)startOnThread {
    @autoreleasepool {
        if (self.monitorCapsLock) {
            // 后台键盘监听只做静默预检，绝不在此处调用 IOHIDRequestAccess 偷弹系统授权框；
            // 输入监控权限仅由用户在界面明确点击「授权」时触发。
            IOHIDAccessType access = IOHIDCheckAccess(kIOHIDRequestTypeListenEvent);
            if (access != kIOHIDAccessTypeGranted) {
                self.startupError = @"快速响应 Caps Lock 需要“输入监控”权限；请在系统设置 → 隐私与安全性 → 输入监控中授权";
                dispatch_semaphore_signal(self.ready);
                return;
            }
            self.hidManager = IOHIDManagerCreate(kCFAllocatorDefault, kIOHIDOptionsTypeNone);
            if (self.hidManager == NULL) {
                self.startupError = @"无法创建 macOS 原始键盘监听器";
                dispatch_semaphore_signal(self.ready);
                return;
            }
            NSDictionary *deviceMatching = @{
                @kIOHIDDeviceUsagePageKey: @(kHIDPage_GenericDesktop),
                @kIOHIDDeviceUsageKey: @(kHIDUsage_GD_Keyboard),
            };
            NSDictionary *valueMatching = @{
                @kIOHIDElementUsagePageKey: @(kHIDPage_KeyboardOrKeypad),
                @kIOHIDElementUsageKey: @(kHIDUsage_KeyboardCapsLock),
            };
            IOHIDManagerSetDeviceMatching(self.hidManager, (__bridge CFDictionaryRef)deviceMatching);
            IOHIDManagerSetInputValueMatching(self.hidManager, (__bridge CFDictionaryRef)valueMatching);
            IOHIDManagerRegisterInputValueCallback(
                self.hidManager,
                SayItHIDInputValueCallback,
                (__bridge void *)self
            );
            IOHIDManagerScheduleWithRunLoop(
                self.hidManager,
                CFRunLoopGetCurrent(),
                kCFRunLoopCommonModes
            );
            IOReturn opened = IOHIDManagerOpen(self.hidManager, kIOHIDOptionsTypeNone);
            if (opened != kIOReturnSuccess) {
                IOHIDManagerUnscheduleFromRunLoop(
                    self.hidManager,
                    CFRunLoopGetCurrent(),
                    kCFRunLoopCommonModes
                );
                CFRelease(self.hidManager);
                self.hidManager = NULL;
                self.startupError = @"无法打开 macOS 原始键盘监听器，请确认已授予输入监控权限";
                dispatch_semaphore_signal(self.ready);
                return;
            }
            self.rawCapsLockActive = true;
        }
        CGEventMask mask = 0;
        if (self.monitorCapsLock || self.monitorFnKey) mask |= CGEventMaskBit(kCGEventFlagsChanged);
        if (self.monitorEscape) {
            mask |= CGEventMaskBit(kCGEventKeyDown);
            mask |= CGEventMaskBit(kCGEventKeyUp);
        }
        if (self.monitorMouseSide) {
            mask |= CGEventMaskBit(kCGEventOtherMouseDown);
            mask |= CGEventMaskBit(kCGEventOtherMouseUp);
        }
        if (self.monitorMediaKey) {
            mask |= CGEventMaskBit(NX_SYSDEFINED);
        }
        self.tap = CGEventTapCreate(
            kCGSessionEventTap,
            kCGHeadInsertEventTap,
            kCGEventTapOptionDefault,
            mask,
            SayItKeyboardEventCallback,
            (__bridge void *)self
        );
        if (self.tap == NULL) {
            if (self.hidManager != NULL) {
                IOHIDManagerUnscheduleFromRunLoop(
                    self.hidManager,
                    CFRunLoopGetCurrent(),
                    kCFRunLoopCommonModes
                );
                IOHIDManagerClose(self.hidManager, kIOHIDOptionsTypeNone);
            }
            self.startupError = @"无法创建 macOS 键盘事件过滤器，请在系统设置中授予辅助功能权限";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        self.runLoop = CFRunLoopGetCurrent();
        CFRetain(self.runLoop);
        CFRunLoopSourceRef source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, self.tap, 0);
        CFRunLoopAddSource(self.runLoop, source, kCFRunLoopCommonModes);
        CFRelease(source);
        self.fnKeyPressed =
            (CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) & kCGEventFlagMaskSecondaryFn) != 0;
        CGEventTapEnable(self.tap, true);
        CFRunLoopTimerContext timerContext = {0, (__bridge void *)self, NULL, NULL, NULL};
        self.healthTimer = CFRunLoopTimerCreate(
            kCFAllocatorDefault,
            CFAbsoluteTimeGetCurrent() + 3.0,
            3.0,
            0,
            0,
            SayItKeyboardTapHealthTimerCallback,
            &timerContext
        );
        if (self.healthTimer != NULL) {
            CFRunLoopAddTimer(self.runLoop, self.healthTimer, kCFRunLoopCommonModes);
        }
        dispatch_semaphore_signal(self.ready);
        CFRunLoopRun();
    }
}
- (void)stop {
    atomic_store_explicit(&_stopped, true, memory_order_release);
    if (self.healthTimer != NULL) {
        CFRunLoopTimerInvalidate(self.healthTimer);
    }
    if (self.tap != NULL) {
        CGEventTapEnable(self.tap, false);
        CFMachPortInvalidate(self.tap);
    }
    if (self.hidManager != NULL) {
        IOHIDManagerUnscheduleFromRunLoop(
            self.hidManager,
            self.runLoop ?: CFRunLoopGetCurrent(),
            kCFRunLoopCommonModes
        );
        IOHIDManagerClose(self.hidManager, kIOHIDOptionsTypeNone);
    }
    if (self.runLoop != NULL) CFRunLoopStop(self.runLoop);
}
- (void)dealloc {
    if (_healthTimer != NULL) CFRelease(_healthTimer);
    if (_tap != NULL) CFRelease(_tap);
    if (_runLoop != NULL) CFRelease(_runLoop);
    if (_hidManager != NULL) CFRelease(_hidManager);
    if (_hidConnection != IO_OBJECT_NULL) IOServiceClose(_hidConnection);
}
@end

// Caps Lock 用作快捷键时大小写始终保持关闭，与 Windows 一致：打开键盘状态服务时就关掉，
// 之后每次按下都写回关闭。若保持绑定时的状态，启动时恰好开着就永远关不掉，想关只会触发听写。
static bool SayItOpenHIDSystem(io_connect_t *connection, NSString **message) {
    // IOKit 明确约定 NULL 表示默认 main port；这样可同时支持 macOS 11，
    // 避免引用仅在 macOS 12 引入的同义常量 kIOMainPortDefault。
    io_service_t service = IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching(kIOHIDSystemClass));
    if (service == IO_OBJECT_NULL) {
        *message = @"无法连接 macOS 键盘状态服务";
        return false;
    }
    kern_return_t opened = IOServiceOpen(service, mach_task_self(), kIOHIDParamConnectType, connection);
    IOObjectRelease(service);
    if (opened != KERN_SUCCESS) {
        *message = @"无法打开 macOS 键盘状态服务";
        return false;
    }
    kern_return_t writable = IOHIDSetModifierLockState(*connection, kIOHIDCapsLockState, false);
    if (writable != KERN_SUCCESS) {
        IOServiceClose(*connection);
        *connection = IO_OBJECT_NULL;
        *message = @"无法控制 macOS 大写锁定状态";
        return false;
    }
    return true;
}

bool sayit_macos_system_is_dark(void) {
    CFPropertyListRef style = CFPreferencesCopyAppValue(
        CFSTR("AppleInterfaceStyle"),
        kCFPreferencesAnyApplication
    );
    if (style == NULL) return false;
    bool isDark = CFGetTypeID(style) == CFStringGetTypeID()
        && CFStringCompare((CFStringRef)style, CFSTR("Dark"), kCFCompareCaseInsensitive) == kCFCompareEqualTo;
    CFRelease(style);
    return isDark;
}

void sayit_macos_observe_theme_changes(SayItThemeChangedCallback callback, void *context) {
    if (callback == NULL) return;
    static id observer = nil;
    if (observer != nil) return;
    observer = [[NSDistributedNotificationCenter defaultCenter]
        addObserverForName:@"AppleInterfaceThemeChangedNotification"
                    object:nil
                     queue:[NSOperationQueue mainQueue]
                usingBlock:^(__unused NSNotification *note) {
                    callback(context);
                }];
}

void *sayit_macos_keyboard_tap_start(
    SayItCapsLockCallback capsLockCallback,
    SayItFnKeyCallback fnKeyCallback,
    SayItEscapeCallback escapeCallback,
    SayItMouseSideCallback mouseSideCallback,
    void *context,
    bool monitorCapsLock,
    bool monitorFnKey,
    bool monitorEscape,
    bool monitorMouseSide,
    bool monitorMediaKey,
    char **error
) {
    if (!monitorCapsLock && !monitorFnKey && !monitorEscape && !monitorMouseSide && !monitorMediaKey) {
        SayItSetError(error, @"macOS 键盘监听没有指定目标按键");
        return NULL;
    }
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"监听 Caps Lock、Fn、鼠标按键、媒体键或 Esc 需要辅助功能权限；授权后请重启说吧!");
        return NULL;
    }
    SayItKeyboardTap *owner = [[SayItKeyboardTap alloc] init];
    owner.capsLockCallback = capsLockCallback;
    owner.fnKeyCallback = fnKeyCallback;
    owner.escapeCallback = escapeCallback;
    owner.mouseSideCallback = mouseSideCallback;
    owner.context = context;
    owner.monitorCapsLock = monitorCapsLock;
    owner.monitorFnKey = monitorFnKey;
    owner.monitorEscape = monitorEscape;
    owner.monitorMouseSide = monitorMouseSide;
    owner.monitorMediaKey = monitorMediaKey;
    owner.ready = dispatch_semaphore_create(0);
    owner.hidConnection = IO_OBJECT_NULL;
    if (monitorCapsLock) {
        NSString *hidError = nil;
        io_connect_t hidConnection = IO_OBJECT_NULL;
        if (!SayItOpenHIDSystem(&hidConnection, &hidError)) {
            SayItSetError(error, hidError);
            return NULL;
        }
        owner.hidConnection = hidConnection;
    }
    [NSThread detachNewThreadSelector:@selector(startOnThread) toTarget:owner withObject:nil];
    if (dispatch_semaphore_wait(owner.ready, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) {
        SayItSetError(error, @"启动 macOS 键盘事件过滤器超时");
        return NULL;
    }
    if (owner.startupError != nil) {
        SayItSetError(error, owner.startupError);
        return NULL;
    }
    return (void *)CFBridgingRetain(owner);
}

void sayit_macos_keyboard_tap_stop(void *handle) {
    if (handle == NULL) return;
    SayItKeyboardTap *owner = CFBridgingRelease(handle);
    [owner stop];
}

@interface SayItMouseMonitor : NSObject
@property(nonatomic) SayItMouseMonitorCallback callback;
@property(nonatomic) void *context;
@property(nonatomic) CFMachPortRef tap;
@property(nonatomic) CFRunLoopRef runLoop;
@property(nonatomic) dispatch_semaphore_t ready;
@property(nonatomic, copy) NSString *startupError;
@end

static CGEventRef SayItMouseMonitorEventCallback(
    CGEventTapProxy proxy,
    CGEventType type,
    CGEventRef event,
    void *context
) {
    (void)proxy;
    SayItMouseMonitor *owner = (__bridge SayItMouseMonitor *)context;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (owner.tap != NULL) CGEventTapEnable(owner.tap, true);
        return event;
    }
    if (owner.callback == NULL) return event;
    CGPoint point = CGEventGetLocation(event);
    bool leftDown = CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, kCGMouseButtonLeft);
    bool rightDown = CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, kCGMouseButtonRight);
    bool otherDown = CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, kCGMouseButtonCenter)
        || CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, (CGMouseButton)3)
        || CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, (CGMouseButton)4);
    // CGEventSourceButtonState 在 mouseUp 回调内可能仍是上一拍的状态，以当前事件沿为准修正。
    if (type == kCGEventLeftMouseDown) leftDown = true;
    if (type == kCGEventLeftMouseUp) leftDown = false;
    if (type == kCGEventRightMouseDown) rightDown = true;
    if (type == kCGEventRightMouseUp) rightDown = false;
    if (type == kCGEventOtherMouseDown) otherDown = true;
    if (type == kCGEventOtherMouseUp) otherDown = false;
    bool buttonDown = leftDown || rightDown || otherDown;
    int64_t rawClickCount = CGEventGetIntegerValueField(event, kCGMouseEventClickState);
    uint8_t clickCount = (uint8_t)MAX(0, MIN(rawClickCount, UINT8_MAX));
    owner.callback(
        owner.context,
        point.x,
        point.y,
        buttonDown,
        type == kCGEventLeftMouseDown,
        type == kCGEventLeftMouseUp,
        clickCount
    );
    return event;
}

@implementation SayItMouseMonitor
- (void)startOnThread {
    @autoreleasepool {
        CGEventMask mask = CGEventMaskBit(kCGEventMouseMoved)
            | CGEventMaskBit(kCGEventLeftMouseDragged)
            | CGEventMaskBit(kCGEventRightMouseDragged)
            | CGEventMaskBit(kCGEventOtherMouseDragged)
            | CGEventMaskBit(kCGEventLeftMouseDown)
            | CGEventMaskBit(kCGEventLeftMouseUp)
            | CGEventMaskBit(kCGEventRightMouseDown)
            | CGEventMaskBit(kCGEventRightMouseUp)
            | CGEventMaskBit(kCGEventOtherMouseDown)
            | CGEventMaskBit(kCGEventOtherMouseUp);
        self.tap = CGEventTapCreate(
            kCGSessionEventTap,
            kCGTailAppendEventTap,
            kCGEventTapOptionListenOnly,
            mask,
            SayItMouseMonitorEventCallback,
            (__bridge void *)self
        );
        if (self.tap == NULL) {
            self.startupError = @"监听全局鼠标移动需要“输入监控”或“辅助功能”权限；授权后请重启说吧!";
            dispatch_semaphore_signal(self.ready);
            return;
        }
        self.runLoop = CFRunLoopGetCurrent();
        CFRetain(self.runLoop);
        CFRunLoopSourceRef source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, self.tap, 0);
        CFRunLoopAddSource(self.runLoop, source, kCFRunLoopCommonModes);
        CFRelease(source);
        CGEventTapEnable(self.tap, true);
        dispatch_semaphore_signal(self.ready);
        CFRunLoopRun();
    }
}
- (void)stop {
    if (self.tap != NULL) {
        CGEventTapEnable(self.tap, false);
        CFMachPortInvalidate(self.tap);
    }
    if (self.runLoop != NULL) CFRunLoopStop(self.runLoop);
}
- (void)dealloc {
    if (_tap != NULL) CFRelease(_tap);
    if (_runLoop != NULL) CFRelease(_runLoop);
}
@end

void *sayit_macos_mouse_monitor_start(
    SayItMouseMonitorCallback callback,
    void *context,
    char **error
) {
    if (callback == NULL) {
        SayItSetError(error, @"macOS 鼠标监听回调无效");
        return NULL;
    }
    if (!AXIsProcessTrusted()) {
        SayItSetError(error, @"鼠标手势需要辅助功能权限；授权后请重启说吧!");
        return NULL;
    }
    SayItMouseMonitor *owner = [[SayItMouseMonitor alloc] init];
    owner.callback = callback;
    owner.context = context;
    owner.ready = dispatch_semaphore_create(0);
    [NSThread detachNewThreadSelector:@selector(startOnThread) toTarget:owner withObject:nil];
    if (dispatch_semaphore_wait(owner.ready, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) {
        SayItSetError(error, @"启动 macOS 鼠标监听超时");
        return NULL;
    }
    if (owner.startupError != nil) {
        SayItSetError(error, owner.startupError);
        return NULL;
    }
    return (void *)CFBridgingRetain(owner);
}

void sayit_macos_mouse_monitor_stop(void *handle) {
    if (handle == NULL) return;
    SayItMouseMonitor *owner = CFBridgingRelease(handle);
    [owner stop];
}

bool sayit_macos_mouse_monitor_ensure_enabled(void *handle) {
    if (handle == NULL) return false;
    SayItMouseMonitor *owner = (__bridge SayItMouseMonitor *)handle;
    if (owner.tap == NULL || !CFMachPortIsValid(owner.tap)) return false;
    if (!CGEventTapIsEnabled(owner.tap)) CGEventTapEnable(owner.tap, true);
    return CGEventTapIsEnabled(owner.tap);
}

API_AVAILABLE(macos(13.0))
@interface SayItSystemAudioCapture : NSObject <SCStreamOutput, SCStreamDelegate>
@property(nonatomic) SayItAudioCallback callback;
@property(nonatomic) SayItAudioErrorCallback errorCallback;
@property(nonatomic) void *context;
@property(nonatomic, strong) SCStream *stream;
@property(nonatomic) dispatch_queue_t sampleQueue;
@end

@implementation SayItSystemAudioCapture
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    (void)stream;
    NSString *message = error.localizedDescription ?: @"未知 ScreenCaptureKit 错误";
    dispatch_async(self.sampleQueue, ^{
        if (self.errorCallback != NULL) {
            self.errorCallback(self.context, message.UTF8String);
        }
    });
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer ofType:(SCStreamOutputType)type {
    (void)stream;
    if (type != SCStreamOutputTypeAudio || !CMSampleBufferIsValid(sampleBuffer) || self.callback == NULL) return;
    CMAudioFormatDescriptionRef description = CMSampleBufferGetFormatDescription(sampleBuffer);
    const AudioStreamBasicDescription *format = description == NULL ? NULL : CMAudioFormatDescriptionGetStreamBasicDescription(description);
    if (format == NULL || format->mFormatID != kAudioFormatLinearPCM || format->mBitsPerChannel == 0) return;
    size_t listSize = 0;
    CMBlockBufferRef blockBuffer = NULL;
    OSStatus status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
        sampleBuffer, &listSize, NULL, 0, NULL, NULL,
        kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment, &blockBuffer
    );
    if (status != noErr || listSize == 0) return;
    if (blockBuffer != NULL) {
        CFRelease(blockBuffer);
        blockBuffer = NULL;
    }
    AudioBufferList *list = malloc(listSize);
    if (list == NULL) {
        if (blockBuffer != NULL) CFRelease(blockBuffer);
        return;
    }
    status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
        sampleBuffer, &listSize, list, listSize, NULL, NULL,
        kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment, &blockBuffer
    );
    if (status != noErr) {
        free(list);
        if (blockBuffer != NULL) CFRelease(blockBuffer);
        return;
    }
    const bool isFloat = (format->mFormatFlags & kAudioFormatFlagIsFloat) != 0;
    const bool isSigned = (format->mFormatFlags & kAudioFormatFlagIsSignedInteger) != 0;
    const bool nonInterleaved = (format->mFormatFlags & kAudioFormatFlagIsNonInterleaved) != 0;
    const size_t bytesPerSample = format->mBitsPerChannel / 8;
    const size_t channels = MAX((size_t)1, format->mChannelsPerFrame);
    const size_t frames = (size_t)CMSampleBufferGetNumSamples(sampleBuffer);
    float *mono = frames == 0 ? NULL : malloc(frames * sizeof(float));
    if (mono != NULL && ((isFloat && bytesPerSample == 4) || (isSigned && bytesPerSample == 2))) {
        for (size_t frame = 0; frame < frames; frame++) {
            double sum = 0;
            size_t seen = 0;
            if (nonInterleaved) {
                for (size_t channel = 0; channel < MIN(channels, list->mNumberBuffers); channel++) {
                    AudioBuffer buffer = list->mBuffers[channel];
                    if (frame * bytesPerSample + bytesPerSample > buffer.mDataByteSize) continue;
                    sum += isFloat ? ((float *)buffer.mData)[frame] : ((int16_t *)buffer.mData)[frame] / 32768.0;
                    seen++;
                }
            } else if (list->mNumberBuffers > 0) {
                AudioBuffer buffer = list->mBuffers[0];
                for (size_t channel = 0; channel < channels; channel++) {
                    size_t index = frame * channels + channel;
                    if (index * bytesPerSample + bytesPerSample > buffer.mDataByteSize) continue;
                    sum += isFloat ? ((float *)buffer.mData)[index] : ((int16_t *)buffer.mData)[index] / 32768.0;
                    seen++;
                }
            }
            mono[frame] = seen == 0 ? 0.0f : (float)(sum / seen);
        }
        self.callback(self.context, mono, frames);
    }
    free(mono);
    free(list);
    if (blockBuffer != NULL) CFRelease(blockBuffer);
}
@end

void *sayit_macos_system_audio_start(SayItAudioCallback callback, SayItAudioErrorCallback errorCallback, void *context, char **error) {
    if (@available(macOS 13.0, *)) {
        if (!SayItScreenCaptureAccess(true)) {
            SayItSetError(error, @"系统音频采集需要屏幕录制权限，请在系统设置 → 隐私与安全性 → 屏幕录制中允许当前运行的说吧!进程；授权后请完全退出并重新启动应用");
            return NULL;
        }
        __block SCShareableContent *content = nil;
        __block NSError *contentError = nil;
        dispatch_semaphore_t contentReady = dispatch_semaphore_create(0);
        [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES completionHandler:^(SCShareableContent *value, NSError *valueError) {
            content = value;
            contentError = valueError;
            dispatch_semaphore_signal(contentReady);
        }];
        if (dispatch_semaphore_wait(contentReady, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC)) != 0) {
            SayItSetError(error, @"等待 macOS 系统音频授权超时");
            return NULL;
        }
        if (content == nil || content.displays.count == 0) {
            SayItSetError(error, [NSString stringWithFormat:@"无法读取可共享屏幕：%@", contentError.localizedDescription ?: @"请检查屏幕与系统音频录制权限"]);
            return NULL;
        }
        pid_t ownPid = NSProcessInfo.processInfo.processIdentifier;
        NSPredicate *ownPredicate = [NSPredicate predicateWithBlock:^BOOL(SCRunningApplication *application, NSDictionary *bindings) {
            (void)bindings;
            return application.processID == ownPid;
        }];
        NSArray<SCRunningApplication *> *excludedApps = [content.applications filteredArrayUsingPredicate:ownPredicate];
        SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:content.displays.firstObject excludingApplications:excludedApps exceptingWindows:@[]];
        SCStreamConfiguration *configuration = [[SCStreamConfiguration alloc] init];
        configuration.capturesAudio = YES;
        configuration.excludesCurrentProcessAudio = YES;
        configuration.sampleRate = 16000;
        configuration.channelCount = 1;
        configuration.width = 2;
        configuration.height = 2;
        configuration.queueDepth = 3;

        SayItSystemAudioCapture *capture = [[SayItSystemAudioCapture alloc] init];
        capture.callback = callback;
        capture.errorCallback = errorCallback;
        capture.context = context;
        capture.sampleQueue = dispatch_queue_create("com.henji.sayit.system-audio", DISPATCH_QUEUE_SERIAL);
        capture.stream = [[SCStream alloc] initWithFilter:filter configuration:configuration delegate:capture];
        NSError *outputError = nil;
        if (![capture.stream addStreamOutput:capture type:SCStreamOutputTypeAudio sampleHandlerQueue:capture.sampleQueue error:&outputError]) {
            SayItSetError(error, [NSString stringWithFormat:@"注册系统音频输出失败：%@", outputError.localizedDescription]);
            return NULL;
        }
        __block NSError *startError = nil;
        dispatch_semaphore_t started = dispatch_semaphore_create(0);
        [capture.stream startCaptureWithCompletionHandler:^(NSError *valueError) {
            startError = valueError;
            dispatch_semaphore_signal(started);
        }];
        if (dispatch_semaphore_wait(started, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC)) != 0) {
            SayItSetError(error, @"启动 macOS 系统音频采集超时");
            return NULL;
        }
        if (startError != nil) {
            SayItSetError(error, [NSString stringWithFormat:@"启动 macOS 系统音频采集失败：%@", startError.localizedDescription]);
            return NULL;
        }
        return (void *)CFBridgingRetain(capture);
    }
    SayItSetError(error, @"系统音频采集需要 macOS 13 或更高版本");
    return NULL;
}

void sayit_macos_system_audio_stop(void *handle) {
    if (handle == NULL) return;
    if (@available(macOS 13.0, *)) {
        SayItSystemAudioCapture *capture = CFBridgingRelease(handle);
        // Rust 会在本函数返回后释放 callback context。先在串行采样队列上做屏障并
        // 断开回调，保证已经入队或正在执行的回调全部结束，后续样本也不会再访问该指针。
        if (capture.sampleQueue != nil) {
            dispatch_sync(capture.sampleQueue, ^{
                capture.callback = NULL;
                capture.errorCallback = NULL;
                capture.context = NULL;
            });
        }
        dispatch_semaphore_t stopped = dispatch_semaphore_create(0);
        [capture.stream stopCaptureWithCompletionHandler:^(NSError *error) {
            (void)error;
            dispatch_semaphore_signal(stopped);
        }];
        dispatch_semaphore_wait(stopped, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
    }
}

// ============================================================================
// macOS 系统设置贴边拖拽授权小窗
// 当用户点击「授予权限 / 打开系统设置」处理辅助功能、输入监控或屏幕录制时：
// 1. 先调用系统 API 尽量把当前进程注册进权限列表；
// 2. 同时在「系统设置」窗口旁贴边浮出此非激活面板，若系统列表里没出现应用，
//    用户可直接把卡片里的 .app 图标拖入列表（底层走原生 NSDraggingSource 文件 URL）。
// ============================================================================

static NSString *SayItResolveAppBundlePath(void) {
    NSString *bundlePath = NSBundle.mainBundle.bundlePath;
    if (bundlePath.length > 0 && [bundlePath.lowercaseString hasSuffix:@".app"]) {
        return bundlePath;
    }
    NSString *execPath = NSProcessInfo.processInfo.arguments.firstObject;
    NSString *cursor = execPath;
    for (int i = 0; i < 6 && cursor.length > 1; i++) {
        if ([cursor.lowercaseString hasSuffix:@".app"]) {
            return cursor;
        }
        cursor = cursor.stringByDeletingLastPathComponent;
    }
    return execPath ?: bundlePath ?: @"";
}

char *sayit_macos_main_bundle_identifier(void) {
    @autoreleasepool {
        NSString *bundlePath = NSBundle.mainBundle.bundlePath;
        if (bundlePath.length == 0 || ![bundlePath.lowercaseString hasSuffix:@".app"]) {
            return NULL;
        }
        NSString *bundleId = NSBundle.mainBundle.bundleIdentifier;
        if (bundleId.length == 0) {
            return NULL;
        }
        return SayItCopyString(bundleId);
    }
}

bool sayit_macos_running_from_translocated_or_volume(void) {
    @autoreleasepool {
        NSString *bundlePath = SayItResolveAppBundlePath();
        if (bundlePath.length == 0) {
            return false;
        }
        return [bundlePath containsString:@"/AppTranslocation/"]
            || [bundlePath hasPrefix:@"/Volumes/"];
    }
}

static NSString *SayItResolveAppDisplayName(NSString *bundlePath) {
    NSDictionary *info = NSBundle.mainBundle.localizedInfoDictionary ?: NSBundle.mainBundle.infoDictionary;
    NSString *displayName = info[@"CFBundleDisplayName"];
    if (displayName.length == 0) displayName = info[@"CFBundleName"];
    if (displayName.length == 0 && bundlePath.length > 0) {
        displayName = bundlePath.lastPathComponent.stringByDeletingPathExtension;
    }
    return displayName.length > 0 ? displayName : @"说吧!";
}

static bool SayItPermissionKindGranted(uint32_t kind) {
    switch (kind) {
        case SayItPermissionHelperKindAccessibility:
            return AXIsProcessTrusted();
        case SayItPermissionHelperKindInputMonitoring:
            return IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) == kIOHIDAccessTypeGranted;
        case SayItPermissionHelperKindScreenRecording:
            return CGPreflightScreenCaptureAccess();
        default:
            return false;
    }
}

static BOOL SayItFindSystemSettingsFrame(NSRect *outAppKitFrame) {
    NSArray<NSRunningApplication *> *apps =
        [NSRunningApplication runningApplicationsWithBundleIdentifier:@"com.apple.systempreferences"];
    if (apps.count == 0) return NO;
    NSMutableSet<NSNumber *> *pids = [NSMutableSet setWithCapacity:apps.count];
    for (NSRunningApplication *app in apps) {
        [pids addObject:@(app.processIdentifier)];
    }

    CFArrayRef windowList = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID
    );
    if (windowList == NULL) return NO;

    NSArray *windows = CFBridgingRelease(windowList);
    CGFloat primaryHeight = NSScreen.screens.firstObject.frame.size.height;
    if (primaryHeight <= 0) primaryHeight = NSScreen.mainScreen.frame.size.height;

    BOOL found = NO;
    CGRect bestQuartz = CGRectZero;
    CGFloat bestArea = 0;
    for (NSDictionary *info in windows) {
        NSNumber *ownerPid = info[(id)kCGWindowOwnerPID];
        if (ownerPid == nil || ![pids containsObject:ownerPid]) continue;
        NSNumber *layer = info[(id)kCGWindowLayer];
        if (layer != nil && layer.integerValue != 0) continue;
        NSDictionary *boundsDict = info[(id)kCGWindowBounds];
        CGRect quartzRect = CGRectZero;
        if (boundsDict == nil || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)boundsDict, &quartzRect)) {
            continue;
        }
        if (quartzRect.size.width < 420.0 || quartzRect.size.height < 320.0) continue;
        CGFloat area = quartzRect.size.width * quartzRect.size.height;
        if (!found || area > bestArea) {
            found = YES;
            bestArea = area;
            bestQuartz = quartzRect;
        }
    }
    if (!found) return NO;

    if (outAppKitFrame != NULL) {
        *outAppKitFrame = NSMakeRect(
            bestQuartz.origin.x,
            primaryHeight - (bestQuartz.origin.y + bestQuartz.size.height),
            bestQuartz.size.width,
            bestQuartz.size.height
        );
    }
    return YES;
}

@interface SayItPermissionDragView : NSView <NSDraggingSource>
@property(nonatomic, copy) NSString *bundlePath;
@property(nonatomic, strong) NSImage *appIcon;
@property(nonatomic, strong) NSImageView *iconView;
@property(nonatomic, strong) NSTextField *nameLabel;
@property(nonatomic, strong) NSTextField *hintLabel;
@property(nonatomic, strong) NSTextField *fileLabel;
@property(nonatomic, assign) BOOL hovered;
@property(nonatomic, assign) BOOL pressing;
@property(nonatomic, assign) BOOL dragging;
@property(nonatomic, assign) NSPoint mouseDownPoint;
@property(nonatomic, strong) NSTrackingArea *hoverTrackingArea;
@end

@implementation SayItPermissionDragView

- (instancetype)initWithFrame:(NSRect)frameRect bundlePath:(NSString *)bundlePath displayName:(NSString *)displayName {
    self = [super initWithFrame:frameRect];
    if (self == nil) return nil;
    _bundlePath = [bundlePath copy];
    _appIcon = bundlePath.length > 0
        ? [[NSWorkspace sharedWorkspace] iconForFile:bundlePath]
        : [NSImage imageNamed:NSImageNameApplicationIcon];
    _appIcon.size = NSMakeSize(52, 52);

    _iconView = [[NSImageView alloc] initWithFrame:NSMakeRect(14, 18, 52, 52)];
    _iconView.image = _appIcon;
    _iconView.imageScaling = NSImageScaleProportionallyUpOrDown;
    [_iconView unregisterDraggedTypes];
    [self addSubview:_iconView];

    CGFloat textX = 76;
    CGFloat textW = frameRect.size.width - textX - 14;

    _nameLabel = [NSTextField labelWithString:displayName];
    _nameLabel.frame = NSMakeRect(textX, 16, textW, 19);
    _nameLabel.font = [NSFont systemFontOfSize:13.5 weight:NSFontWeightSemibold];
    _nameLabel.textColor = NSColor.labelColor;
    _nameLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    [self addSubview:_nameLabel];

    _hintLabel = [NSTextField labelWithString:@""];
    _hintLabel.frame = NSMakeRect(textX, 38, textW, 17);
    _hintLabel.font = [NSFont systemFontOfSize:11.5 weight:NSFontWeightMedium];
    _hintLabel.textColor = NSColor.controlAccentColor;
    _hintLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    [self addSubview:_hintLabel];

    NSString *fileName = bundlePath.lastPathComponent ?: @"";
    _fileLabel = [NSTextField labelWithString:fileName];
    _fileLabel.frame = NSMakeRect(textX, 57, textW, 15);
    _fileLabel.font = [NSFont monospacedSystemFontOfSize:10.5 weight:NSFontWeightRegular];
    _fileLabel.textColor = NSColor.tertiaryLabelColor;
    _fileLabel.lineBreakMode = NSLineBreakByTruncatingMiddle;
    [self addSubview:_fileLabel];

    return self;
}

- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { (void)event; return YES; }
- (BOOL)mouseDownCanMoveWindow { return NO; }

// 让点击卡片内的图标或文字也一律落到拖拽视图本身，避免 NSImageView 吞掉按下/拖拽事件。
- (NSView *)hitTest:(NSPoint)point {
    if (self.hidden || self.superview == nil) return nil;
    NSPoint local = [self convertPoint:point fromView:self.superview];
    return NSPointInRect(local, self.bounds) ? self : nil;
}

- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (self.hoverTrackingArea != nil) {
        [self removeTrackingArea:self.hoverTrackingArea];
    }
    self.hoverTrackingArea = [[NSTrackingArea alloc] initWithRect:self.bounds
                                                          options:(NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways | NSTrackingInVisibleRect)
                                                            owner:self
                                                         userInfo:nil];
    [self addTrackingArea:self.hoverTrackingArea];
}

- (void)resetCursorRects {
    [super resetCursorRects];
    [self addCursorRect:self.bounds cursor:(self.pressing ? NSCursor.closedHandCursor : NSCursor.openHandCursor)];
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    NSRect inset = NSInsetRect(self.bounds, 1.0, 1.0);
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:inset xRadius:10.0 yRadius:10.0];

    BOOL active = self.hovered || self.pressing || self.dragging;
    NSColor *fillColor = active
        ? [NSColor.controlAccentColor colorWithAlphaComponent:0.09]
        : [NSColor.labelColor colorWithAlphaComponent:0.04];
    [fillColor setFill];
    [path fill];

    NSColor *strokeColor = active
        ? [NSColor.controlAccentColor colorWithAlphaComponent:0.75]
        : [NSColor.tertiaryLabelColor colorWithAlphaComponent:0.8];
    [strokeColor setStroke];
    path.lineWidth = 1.25;
    CGFloat dash[2] = {4.5, 3.5};
    [path setLineDash:dash count:2 phase:0.0];
    [path stroke];
}

- (void)mouseEntered:(NSEvent *)event {
    (void)event;
    self.hovered = YES;
    [self setNeedsDisplay:YES];
    [NSCursor.openHandCursor set];
}

- (void)mouseExited:(NSEvent *)event {
    (void)event;
    self.hovered = NO;
    if (!self.pressing && !self.dragging) {
        [NSCursor.arrowCursor set];
    }
    [self setNeedsDisplay:YES];
}

- (void)mouseDown:(NSEvent *)event {
    self.pressing = YES;
    self.dragging = NO;
    self.mouseDownPoint = [self convertPoint:event.locationInWindow fromView:nil];
    [self setNeedsDisplay:YES];
    [NSCursor.closedHandCursor set];
}

- (void)mouseDragged:(NSEvent *)event {
    if (self.dragging || self.bundlePath.length == 0) return;
    NSPoint point = [self convertPoint:event.locationInWindow fromView:nil];
    if (hypot(point.x - self.mouseDownPoint.x, point.y - self.mouseDownPoint.y) < 3.0) return;

    NSURL *fileURL = [NSURL fileURLWithPath:self.bundlePath];
    if (fileURL == nil) return;

    NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:fileURL];
    NSImage *dragImage = [self.appIcon copy];
    dragImage.size = NSMakeSize(56, 56);
    [item setDraggingFrame:NSMakeRect(point.x - 28, point.y - 28, 56, 56) contents:dragImage];

    self.dragging = YES;
    [self setNeedsDisplay:YES];
    [self beginDraggingSessionWithItems:@[item] event:event source:self];
}

- (void)mouseUp:(NSEvent *)event {
    (void)event;
    self.pressing = NO;
    self.dragging = NO;
    [self setNeedsDisplay:YES];
    if (self.hovered) {
        [NSCursor.openHandCursor set];
    } else {
        [NSCursor.arrowCursor set];
    }
}

- (NSDragOperation)draggingSession:(NSDraggingSession *)session
sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
    (void)session;
    (void)context;
    return NSDragOperationCopy | NSDragOperationLink | NSDragOperationGeneric;
}

- (BOOL)ignoreModifierKeysForDraggingSession:(NSDraggingSession *)session {
    (void)session;
    return YES;
}

- (void)draggingSession:(NSDraggingSession *)session
           endedAtPoint:(NSPoint)screenPoint
              operation:(NSDragOperation)operation {
    (void)session;
    (void)screenPoint;
    (void)operation;
    self.pressing = NO;
    self.dragging = NO;
    [self setNeedsDisplay:YES];
}

@end

@interface SayItPermissionHelperHostView : NSView
@end

@implementation SayItPermissionHelperHostView
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    NSRect inset = NSInsetRect(self.bounds, 0.5, 0.5);
    NSBezierPath *border = [NSBezierPath bezierPathWithRoundedRect:inset xRadius:13.5 yRadius:13.5];
    [[NSColor.separatorColor colorWithAlphaComponent:0.8] setStroke];
    border.lineWidth = 1.0;
    [border stroke];
}
@end

@interface SayItPermissionHelperPanel : NSPanel
@end

@implementation SayItPermissionHelperPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@interface SayItPermissionHelperController : NSObject <NSWindowDelegate>
@property(nonatomic, strong) SayItPermissionHelperPanel *panel;
@property(nonatomic, strong) NSTextField *titleLabel;
@property(nonatomic, strong) NSTextField *subtitleLabel;
@property(nonatomic, strong) SayItPermissionDragView *dragView;
@property(nonatomic, strong) NSButton *revealButton;
@property(nonatomic, strong) NSTextField *statusLabel;
@property(nonatomic, strong) NSTimer *pollTimer;
@property(nonatomic, assign) uint32_t kind;
@property(nonatomic, copy) NSString *bundlePath;
@property(nonatomic, copy) NSString *dragLeftHint;
@property(nonatomic, copy) NSString *dragRightHint;
@property(nonatomic, copy) NSString *waitingLabel;
@property(nonatomic, copy) NSString *grantedLabel;
@property(nonatomic, assign) BOOL userMoved;
@property(nonatomic, assign) BOOL repositioning;
@property(nonatomic, assign) BOOL grantedShown;
@property(nonatomic, assign) BOOL sawSettingsWindow;
@property(nonatomic, assign) NSUInteger missingSettingsTicks;
@property(nonatomic, assign) CFAbsoluteTime shownAt;
@property(nonatomic, assign) BOOL observersInstalled;
@property(nonatomic, assign) SayItPermissionGrantedCallback grantedCallback;
@property(nonatomic, assign) void *grantedCallbackContext;
@end

@implementation SayItPermissionHelperController

+ (instancetype)shared {
    static SayItPermissionHelperController *instance = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        instance = [[SayItPermissionHelperController alloc] init];
    });
    return instance;
}

- (void)ensurePanel {
    if (self.panel != nil) return;

    const CGFloat width = 288.0;
    const CGFloat height = 250.0;
    NSRect frame = NSMakeRect(0, 0, width, height);

    SayItPermissionHelperPanel *panel = [[SayItPermissionHelperPanel alloc]
        initWithContentRect:frame
                  styleMask:(NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel)
                    backing:NSBackingStoreBuffered
                      defer:NO];
    panel.floatingPanel = YES;
    panel.becomesKeyOnlyIfNeeded = YES;
    panel.level = NSFloatingWindowLevel;
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = YES;
    panel.movableByWindowBackground = YES;
    panel.hidesOnDeactivate = NO;
    panel.collectionBehavior = NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary;
    panel.delegate = self;

    NSVisualEffectView *effect = [[NSVisualEffectView alloc] initWithFrame:frame];
    effect.material = NSVisualEffectMaterialPopover;
    effect.blendingMode = NSVisualEffectBlendingModeBehindWindow;
    effect.state = NSVisualEffectStateActive;
    effect.wantsLayer = YES;
    effect.layer.cornerRadius = 14.0;
    effect.layer.masksToBounds = YES;

    SayItPermissionHelperHostView *host = [[SayItPermissionHelperHostView alloc] initWithFrame:frame];
    [effect addSubview:host];

    NSTextField *titleLabel = [NSTextField labelWithString:@""];
    titleLabel.frame = NSMakeRect(16, 14, width - 54, 21);
    titleLabel.font = [NSFont systemFontOfSize:13.5 weight:NSFontWeightSemibold];
    titleLabel.textColor = NSColor.labelColor;
    titleLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    [host addSubview:titleLabel];

    NSButton *closeButton = [[NSButton alloc] initWithFrame:NSMakeRect(width - 34, 12, 22, 22)];
    closeButton.bordered = NO;
    closeButton.bezelStyle = NSBezelStyleInline;
    closeButton.target = self;
    closeButton.action = @selector(handleClose:);
    if (@available(macOS 11.0, *)) {
        NSImage *xmark = [NSImage imageWithSystemSymbolName:@"xmark" accessibilityDescription:@"Close"];
        NSImageSymbolConfiguration *cfg = [NSImageSymbolConfiguration configurationWithPointSize:11.0 weight:NSFontWeightMedium];
        closeButton.image = [xmark imageWithSymbolConfiguration:cfg];
        closeButton.contentTintColor = NSColor.secondaryLabelColor;
    } else {
        closeButton.title = @"×";
    }
    [host addSubview:closeButton];

    NSTextField *subtitleLabel = [NSTextField wrappingLabelWithString:@""];
    subtitleLabel.frame = NSMakeRect(16, 41, width - 32, 48);
    subtitleLabel.font = [NSFont systemFontOfSize:11.5 weight:NSFontWeightRegular];
    subtitleLabel.textColor = NSColor.secondaryLabelColor;
    subtitleLabel.maximumNumberOfLines = 3;
    [host addSubview:subtitleLabel];

    self.bundlePath = SayItResolveAppBundlePath();
    NSString *displayName = SayItResolveAppDisplayName(self.bundlePath);
    SayItPermissionDragView *dragView = [[SayItPermissionDragView alloc]
        initWithFrame:NSMakeRect(16, 100, width - 32, 88)
           bundlePath:self.bundlePath
          displayName:displayName];
    [host addSubview:dragView];

    NSButton *revealButton = [[NSButton alloc] initWithFrame:NSMakeRect(14, 204, 136, 26)];
    revealButton.bordered = NO;
    revealButton.alignment = NSTextAlignmentLeft;
    revealButton.font = [NSFont systemFontOfSize:11.5 weight:NSFontWeightRegular];
    revealButton.contentTintColor = NSColor.secondaryLabelColor;
    revealButton.target = self;
    revealButton.action = @selector(handleRevealInFinder:);
    if (@available(macOS 11.0, *)) {
        NSImage *folder = [NSImage imageWithSystemSymbolName:@"folder" accessibilityDescription:nil];
        NSImageSymbolConfiguration *cfg = [NSImageSymbolConfiguration configurationWithPointSize:11.0 weight:NSFontWeightRegular];
        revealButton.image = [folder imageWithSymbolConfiguration:cfg];
        revealButton.imagePosition = NSImageLeft;
    }
    [host addSubview:revealButton];

    NSTextField *statusLabel = [NSTextField labelWithString:@""];
    statusLabel.frame = NSMakeRect(width - 134, 208, 118, 18);
    statusLabel.alignment = NSTextAlignmentRight;
    statusLabel.font = [NSFont systemFontOfSize:11.5 weight:NSFontWeightMedium];
    statusLabel.textColor = NSColor.tertiaryLabelColor;
    [host addSubview:statusLabel];

    panel.contentView = effect;

    self.panel = panel;
    self.titleLabel = titleLabel;
    self.subtitleLabel = subtitleLabel;
    self.dragView = dragView;
    self.revealButton = revealButton;
    self.statusLabel = statusLabel;

    if (!self.observersInstalled) {
        self.observersInstalled = YES;
        [NSNotificationCenter.defaultCenter addObserver:self
                                               selector:@selector(handleAppDidBecomeActive:)
                                                   name:NSApplicationDidBecomeActiveNotification
                                                 object:nil];
        [NSWorkspace.sharedWorkspace.notificationCenter addObserver:self
                                                           selector:@selector(handleWorkspaceAppTerminated:)
                                                               name:NSWorkspaceDidTerminateApplicationNotification
                                                             object:nil];
    }
}

- (void)dockNextToSystemSettingsFallback:(BOOL)allowFallback {
    if (self.panel == nil || self.userMoved) return;
    NSSize panelSize = self.panel.frame.size;
    NSRect settingsFrame = NSZeroRect;
    BOOL dockedRight = YES;
    NSPoint origin = NSZeroPoint;

    if (SayItFindSystemSettingsFrame(&settingsFrame)) {
        self.sawSettingsWindow = YES;
        NSPoint center = NSMakePoint(NSMidX(settingsFrame), NSMidY(settingsFrame));
        NSScreen *screen = NSScreen.mainScreen ?: NSScreen.screens.firstObject;
        for (NSScreen *candidate in NSScreen.screens) {
            if (NSPointInRect(center, candidate.frame)) {
                screen = candidate;
                break;
            }
        }
        NSRect vis = screen.visibleFrame;
        const CGFloat gap = 12.0;
        CGFloat rightX = NSMaxX(settingsFrame) + gap;
        CGFloat leftX = NSMinX(settingsFrame) - gap - panelSize.width;
        if (rightX + panelSize.width <= NSMaxX(vis)) {
            origin.x = rightX;
            dockedRight = YES;
        } else if (leftX >= NSMinX(vis)) {
            origin.x = leftX;
            dockedRight = NO;
        } else {
            origin.x = NSMaxX(vis) - panelSize.width - 16.0;
            dockedRight = YES;
        }
        CGFloat preferredY = NSMaxY(settingsFrame) - panelSize.height - 56.0;
        CGFloat minY = NSMinY(vis) + 16.0;
        CGFloat maxY = NSMaxY(vis) - panelSize.height - 16.0;
        origin.y = MIN(MAX(preferredY, minY), maxY);
    } else if (allowFallback) {
        NSScreen *screen = NSScreen.mainScreen ?: NSScreen.screens.firstObject;
        NSRect vis = screen.visibleFrame;
        origin.x = NSMaxX(vis) - panelSize.width - 36.0;
        origin.y = NSMidY(vis) - panelSize.height * 0.5;
        dockedRight = YES;
    } else {
        return;
    }

    self.dragView.hintLabel.stringValue = dockedRight
        ? (self.dragLeftHint ?: @"")
        : (self.dragRightHint ?: @"");

    NSRect target = NSMakeRect(round(origin.x), round(origin.y), panelSize.width, panelSize.height);
    if (!NSEqualRects(self.panel.frame, target)) {
        self.repositioning = YES;
        [self.panel setFrame:target display:YES];
        self.repositioning = NO;
    }
}

- (void)showWithKind:(uint32_t)kind
               title:(NSString *)title
            subtitle:(NSString *)subtitle
        dragLeftHint:(NSString *)dragLeftHint
       dragRightHint:(NSString *)dragRightHint
         revealLabel:(NSString *)revealLabel
        waitingLabel:(NSString *)waitingLabel
        grantedLabel:(NSString *)grantedLabel {
    [self ensurePanel];
    [self.pollTimer invalidate];
    self.pollTimer = nil;

    self.kind = kind;
    self.dragLeftHint = dragLeftHint;
    self.dragRightHint = dragRightHint;
    self.waitingLabel = waitingLabel;
    self.grantedLabel = grantedLabel;
    self.userMoved = NO;
    self.grantedShown = NO;
    self.sawSettingsWindow = NO;
    self.missingSettingsTicks = 0;
    self.shownAt = CFAbsoluteTimeGetCurrent();

    self.titleLabel.stringValue = title ?: @"";
    self.subtitleLabel.stringValue = subtitle ?: @"";
    self.revealButton.title = revealLabel ?: @"";
    self.statusLabel.stringValue = waitingLabel ?: @"";
    self.statusLabel.textColor = NSColor.tertiaryLabelColor;
    self.dragView.hintLabel.stringValue = dragLeftHint ?: @"";

    [self dockNextToSystemSettingsFallback:YES];
    [self.panel orderFrontRegardless];

    // 系统设置刚通过 URL 拉起时窗口可能需要 ~300ms 才出现，补一次快速贴边并启动低频轮询。
    __weak typeof(self) weakSelf = self;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(300 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
        __strong typeof(self) strongSelf = weakSelf;
        if (strongSelf == nil || !strongSelf.panel.isVisible) return;
        [strongSelf dockNextToSystemSettingsFallback:NO];
    });

    self.pollTimer = [NSTimer scheduledTimerWithTimeInterval:0.5
                                                     repeats:YES
                                                       block:^(NSTimer *timer) {
        (void)timer;
        __strong typeof(self) strongSelf = weakSelf;
        if (strongSelf == nil || !strongSelf.panel.isVisible) return;
        if (!strongSelf.grantedShown && SayItPermissionKindGranted(strongSelf.kind)) {
            strongSelf.grantedShown = YES;
            strongSelf.statusLabel.stringValue = strongSelf.grantedLabel ?: @"✓";
            strongSelf.statusLabel.textColor = NSColor.systemGreenColor;
            [strongSelf.pollTimer invalidate];
            strongSelf.pollTimer = nil;
            if (strongSelf.grantedCallback != NULL) {
                SayItPermissionGrantedCallback cb = strongSelf.grantedCallback;
                void *ctx = strongSelf.grantedCallbackContext;
                uint32_t grantedKind = strongSelf.kind;
                dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                    cb(ctx, grantedKind);
                });
            }
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(850 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
                [strongSelf hide];
            });
            return;
        }
        if (!strongSelf.dragView.dragging) {
            if (SayItFindSystemSettingsFrame(NULL)) {
                strongSelf.missingSettingsTicks = 0;
                [strongSelf dockNextToSystemSettingsFallback:NO];
            } else if (strongSelf.sawSettingsWindow) {
                strongSelf.missingSettingsTicks += 1;
                // 连续多次探测不到系统设置窗口才收起，避免系统设置切换子面板或动画过渡期单帧漏检误关小窗。
                if (strongSelf.missingSettingsTicks >= 4) {
                    [strongSelf hide];
                    return;
                }
            }
        }
    }];
}

- (void)hide {
    [self.pollTimer invalidate];
    self.pollTimer = nil;
    if (self.panel != nil) {
        [self.panel orderOut:nil];
    }
}

- (void)handleClose:(id)sender {
    (void)sender;
    [self hide];
}

- (void)handleRevealInFinder:(id)sender {
    (void)sender;
    if (self.bundlePath.length == 0) return;
    NSURL *url = [NSURL fileURLWithPath:self.bundlePath];
    if (url != nil) {
        [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[url]];
    }
}

- (void)handleAppDidBecomeActive:(NSNotification *)note {
    (void)note;
    if (!self.panel.isVisible || self.dragView.dragging) return;
    // 刚点击按钮后系统设置切到前台或关闭系统询问框期间，主应用可能短暂重获焦点，留出缓冲。
    if (CFAbsoluteTimeGetCurrent() - self.shownAt < 3.0) return;
    // 只要系统设置窗口仍在屏幕上且当前权限尚未完成授权，切回主窗口或并排操作时不自动收起拖拽小窗。
    if (!SayItPermissionKindGranted(self.kind) && SayItFindSystemSettingsFrame(NULL)) {
        return;
    }
    [self hide];
}

- (void)handleWorkspaceAppTerminated:(NSNotification *)note {
    if (!self.panel.isVisible) return;
    NSRunningApplication *app = note.userInfo[NSWorkspaceApplicationKey];
    if ([app.bundleIdentifier isEqualToString:@"com.apple.systempreferences"]) {
        [self hide];
    }
}

- (void)windowDidMove:(NSNotification *)notification {
    (void)notification;
    if (!self.repositioning && self.panel.isVisible) {
        self.userMoved = YES;
    }
}

@end

void sayit_macos_show_permission_helper(
    uint32_t kind,
    const char *title,
    const char *subtitle,
    const char *drag_left_hint,
    const char *drag_right_hint,
    const char *reveal_label,
    const char *waiting_label,
    const char *granted_label
) {
    @autoreleasepool {
        NSString *nsTitle = title ? @(title) : @"";
        NSString *nsSubtitle = subtitle ? @(subtitle) : @"";
        NSString *nsDragLeft = drag_left_hint ? @(drag_left_hint) : @"";
        NSString *nsDragRight = drag_right_hint ? @(drag_right_hint) : @"";
        NSString *nsReveal = reveal_label ? @(reveal_label) : @"";
        NSString *nsWaiting = waiting_label ? @(waiting_label) : @"";
        NSString *nsGranted = granted_label ? @(granted_label) : @"";
        dispatch_async(dispatch_get_main_queue(), ^{
            [[SayItPermissionHelperController shared] showWithKind:kind
                                                             title:nsTitle
                                                          subtitle:nsSubtitle
                                                      dragLeftHint:nsDragLeft
                                                     dragRightHint:nsDragRight
                                                       revealLabel:nsReveal
                                                      waitingLabel:nsWaiting
                                                      grantedLabel:nsGranted];
        });
    }
}

static void SayItNotifyPermissionChanged(uint32_t kind) {
    dispatch_async(dispatch_get_main_queue(), ^{
        SayItPermissionHelperController *controller = [SayItPermissionHelperController shared];
        SayItPermissionGrantedCallback cb = controller.grantedCallback;
        void *ctx = controller.grantedCallbackContext;
        if (cb == NULL) return;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            cb(ctx, kind);
        });
    });
}

void sayit_macos_set_permission_granted_callback(
    SayItPermissionGrantedCallback callback,
    void *context
) {
    dispatch_async(dispatch_get_main_queue(), ^{
        SayItPermissionHelperController *controller = [SayItPermissionHelperController shared];
        controller.grantedCallback = callback;
        controller.grantedCallbackContext = context;
    });
}

void sayit_macos_hide_permission_helper(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [[SayItPermissionHelperController shared] hide];
    });
}

// ============================================================================
// macOS 系统默认输出临时静音与恢复（语音输入防串音）
// ============================================================================

typedef struct {
    uint32_t device_id;
    uint8_t mode;
    uint8_t channel_mask;
    uint16_t reserved;
    float saved_volume;
} SayItMacSavedMute;

enum {
    SayItMacMuteModeNone = 0,
    SayItMacMuteModeMainMute = 1,
    SayItMacMuteModeChannelMute = 2,
    SayItMacMuteModeVirtualVolume = 3,
};

static AudioDeviceID SayItDefaultOutputDevice(void) {
    AudioDeviceID deviceId = kAudioObjectUnknown;
    UInt32 size = sizeof(deviceId);
    AudioObjectPropertyAddress addr = {
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    OSStatus status = AudioObjectGetPropertyData(
        kAudioObjectSystemObject,
        &addr,
        0,
        NULL,
        &size,
        &deviceId
    );
    if (status != noErr) {
        return kAudioObjectUnknown;
    }
    return deviceId;
}

static bool SayItOutputDeviceIsAlive(AudioDeviceID deviceId) {
    if (deviceId == kAudioObjectUnknown) {
        return false;
    }
    AudioObjectPropertyAddress addr = {
        kAudioDevicePropertyDeviceIsAlive,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (!AudioObjectHasProperty(deviceId, &addr)) {
        return false;
    }
    UInt32 alive = 0;
    UInt32 size = sizeof(alive);
    OSStatus status = AudioObjectGetPropertyData(deviceId, &addr, 0, NULL, &size, &alive);
    return status == noErr && alive != 0;
}

static bool SayItHasSettableOutputProperty(
    AudioDeviceID deviceId,
    AudioObjectPropertySelector selector,
    AudioObjectPropertyElement element
) {
    AudioObjectPropertyAddress addr = {
        selector,
        kAudioDevicePropertyScopeOutput,
        element
    };
    if (!AudioObjectHasProperty(deviceId, &addr)) {
        return false;
    }
    Boolean settable = false;
    OSStatus status = AudioObjectIsPropertySettable(deviceId, &addr, &settable);
    return status == noErr && settable;
}

bool sayit_macos_system_mute_acquire(SayItMacSavedMute *out_saved, char **error) {
    @autoreleasepool {
        if (out_saved == NULL) {
            SayItSetError(error, @"缺少静音状态输出参数");
            return false;
        }
        memset(out_saved, 0, sizeof(*out_saved));
        AudioDeviceID deviceId = SayItDefaultOutputDevice();
        if (deviceId == kAudioObjectUnknown) {
            SayItSetError(error, @"未找到默认音频输出设备");
            return false;
        }

        if (SayItHasSettableOutputProperty(deviceId, kAudioDevicePropertyMute, kAudioObjectPropertyElementMain)) {
            AudioObjectPropertyAddress addr = {
                kAudioDevicePropertyMute,
                kAudioDevicePropertyScopeOutput,
                kAudioObjectPropertyElementMain
            };
            UInt32 muted = 0;
            UInt32 size = sizeof(muted);
            OSStatus status = AudioObjectGetPropertyData(deviceId, &addr, 0, NULL, &size, &muted);
            if (status != noErr) {
                SayItSetError(error, [NSString stringWithFormat:@"读取主声道静音状态失败（OSStatus=%d）", (int)status]);
                return false;
            }
            if (muted != 0) {
                return true;
            }
            UInt32 muteOn = 1;
            status = AudioObjectSetPropertyData(deviceId, &addr, 0, NULL, sizeof(muteOn), &muteOn);
            if (status != noErr) {
                SayItSetError(error, [NSString stringWithFormat:@"设置主声道静音失败（OSStatus=%d）", (int)status]);
                return false;
            }
            out_saved->device_id = (uint32_t)deviceId;
            out_saved->mode = SayItMacMuteModeMainMute;
            return true;
        }

        bool ch1Supported = SayItHasSettableOutputProperty(deviceId, kAudioDevicePropertyMute, 1);
        bool ch2Supported = SayItHasSettableOutputProperty(deviceId, kAudioDevicePropertyMute, 2);
        if (ch1Supported || ch2Supported) {
            uint8_t mask = 0;
            AudioObjectPropertyElement channels[2] = { 1, 2 };
            bool supported[2] = { ch1Supported, ch2Supported };
            for (int i = 0; i < 2; i++) {
                if (!supported[i]) continue;
                AudioObjectPropertyAddress addr = {
                    kAudioDevicePropertyMute,
                    kAudioDevicePropertyScopeOutput,
                    channels[i]
                };
                UInt32 muted = 0;
                UInt32 size = sizeof(muted);
                if (AudioObjectGetPropertyData(deviceId, &addr, 0, NULL, &size, &muted) == noErr && muted == 0) {
                    UInt32 muteOn = 1;
                    if (AudioObjectSetPropertyData(deviceId, &addr, 0, NULL, sizeof(muteOn), &muteOn) == noErr) {
                        mask |= (uint8_t)(1u << i);
                    }
                }
            }
            if (mask != 0) {
                out_saved->device_id = (uint32_t)deviceId;
                out_saved->mode = SayItMacMuteModeChannelMute;
                out_saved->channel_mask = mask;
            }
            return true;
        }

        if (SayItHasSettableOutputProperty(
                deviceId,
                kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
                kAudioObjectPropertyElementMain)) {
            AudioObjectPropertyAddress addr = {
                kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
                kAudioDevicePropertyScopeOutput,
                kAudioObjectPropertyElementMain
            };
            Float32 volume = 0.0f;
            UInt32 size = sizeof(volume);
            OSStatus status = AudioObjectGetPropertyData(deviceId, &addr, 0, NULL, &size, &volume);
            if (status != noErr) {
                SayItSetError(error, [NSString stringWithFormat:@"读取输出设备音量失败（OSStatus=%d）", (int)status]);
                return false;
            }
            if (volume <= 0.0001f) {
                return true;
            }
            Float32 zero = 0.0f;
            status = AudioObjectSetPropertyData(deviceId, &addr, 0, NULL, sizeof(zero), &zero);
            if (status != noErr) {
                SayItSetError(error, [NSString stringWithFormat:@"临时调低输出音量失败（OSStatus=%d）", (int)status]);
                return false;
            }
            out_saved->device_id = (uint32_t)deviceId;
            out_saved->mode = SayItMacMuteModeVirtualVolume;
            out_saved->saved_volume = volume;
            return true;
        }

        SayItSetError(error, @"当前默认音频输出设备不支持静音或音量控制");
        return false;
    }
}

bool sayit_macos_system_mute_restore(SayItMacSavedMute saved, char **error) {
    @autoreleasepool {
        if (saved.mode == SayItMacMuteModeNone) {
            return true;
        }
        AudioDeviceID deviceId = (AudioDeviceID)saved.device_id;
        if (!SayItOutputDeviceIsAlive(deviceId)) {
            deviceId = SayItDefaultOutputDevice();
        }
        if (deviceId == kAudioObjectUnknown) {
            SayItSetError(error, @"未找到可恢复静音状态的音频输出设备");
            return false;
        }

        if (saved.mode == SayItMacMuteModeMainMute) {
            AudioObjectPropertyAddress addr = {
                kAudioDevicePropertyMute,
                kAudioDevicePropertyScopeOutput,
                kAudioObjectPropertyElementMain
            };
            UInt32 muteOff = 0;
            OSStatus status = AudioObjectSetPropertyData(deviceId, &addr, 0, NULL, sizeof(muteOff), &muteOff);
            if (status != noErr) {
                SayItSetError(error, [NSString stringWithFormat:@"恢复主声道静音失败（OSStatus=%d）", (int)status]);
                return false;
            }
            return true;
        }

        if (saved.mode == SayItMacMuteModeChannelMute) {
            AudioObjectPropertyElement channels[2] = { 1, 2 };
            OSStatus lastErr = noErr;
            for (int i = 0; i < 2; i++) {
                if ((saved.channel_mask & (uint8_t)(1u << i)) == 0) continue;
                AudioObjectPropertyAddress addr = {
                    kAudioDevicePropertyMute,
                    kAudioDevicePropertyScopeOutput,
                    channels[i]
                };
                UInt32 muteOff = 0;
                OSStatus status = AudioObjectSetPropertyData(deviceId, &addr, 0, NULL, sizeof(muteOff), &muteOff);
                if (status != noErr) {
                    lastErr = status;
                }
            }
            if (lastErr != noErr) {
                SayItSetError(error, [NSString stringWithFormat:@"恢复声道静音失败（OSStatus=%d）", (int)lastErr]);
                return false;
            }
            return true;
        }

        if (saved.mode == SayItMacMuteModeVirtualVolume) {
            AudioObjectPropertyAddress addr = {
                kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
                kAudioDevicePropertyScopeOutput,
                kAudioObjectPropertyElementMain
            };
            Float32 volume = saved.saved_volume;
            OSStatus status = AudioObjectSetPropertyData(deviceId, &addr, 0, NULL, sizeof(volume), &volume);
            if (status != noErr) {
                SayItSetError(error, [NSString stringWithFormat:@"恢复输出设备音量失败（OSStatus=%d）", (int)status]);
                return false;
            }
            return true;
        }

        return true;
    }
}

@interface SayItWebKitClearState : NSObject
@property (atomic, assign) BOOL cleared;
@end

@implementation SayItWebKitClearState
@end

static BOOL sayit_host_matches_record_name(NSString *host, NSString *displayName) {
    NSString *h = [[host stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
    NSString *d = [[displayName stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
    if (h.length == 0 || d.length == 0) {
        return NO;
    }
    if ([h isEqualToString:d]) {
        return YES;
    }
    NSString *dotSuffix = [@"." stringByAppendingString:d];
    if ([h hasSuffix:dotSuffix]) {
        return YES;
    }
    NSString *dotHost = [@"." stringByAppendingString:h];
    return [d hasSuffix:dotHost];
}

bool sayit_macos_clear_webkit_browsing_data_for_hosts(const char *hosts_csv) {
    @autoreleasepool {
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            dlopen("/System/Library/Frameworks/WebKit.framework/WebKit", RTLD_LAZY);
        });
        Class storeClass = NSClassFromString(@"WKWebsiteDataStore");
        if (storeClass == nil) {
            return false;
        }
        SEL defaultSel = NSSelectorFromString(@"defaultDataStore");
        SEL allTypesSel = NSSelectorFromString(@"allWebsiteDataTypes");
        SEL fetchSel = NSSelectorFromString(@"fetchDataRecordsOfTypes:completionHandler:");
        SEL removeForRecordsSel = NSSelectorFromString(@"removeDataOfTypes:forDataRecords:completionHandler:");
        SEL removeSinceSel = NSSelectorFromString(@"removeDataOfTypes:modifiedSince:completionHandler:");
        if (![storeClass respondsToSelector:defaultSel] || ![storeClass respondsToSelector:allTypesSel]) {
            return false;
        }
        NSMutableArray<NSString *> *targetHosts = [NSMutableArray array];
        if (hosts_csv != NULL && hosts_csv[0] != '\0') {
            NSString *raw = [NSString stringWithUTF8String:hosts_csv];
            if (raw != nil) {
                for (NSString *part in [raw componentsSeparatedByString:@"\n"]) {
                    NSString *trimmed = [[part stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
                    if (trimmed.length > 0) {
                        [targetHosts addObject:trimmed];
                    }
                }
            }
        }
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        SayItWebKitClearState *state = [[SayItWebKitClearState alloc] init];
        void (^work)(void) = ^{
            id store = ((id (*)(id, SEL))(void *)objc_msgSend)(storeClass, defaultSel);
            NSSet *types = ((NSSet * (*)(id, SEL))(void *)objc_msgSend)(storeClass, allTypesSel);
            if (store == nil || types == nil) {
                dispatch_semaphore_signal(sem);
                return;
            }
            void (^done)(void) = ^{
                state.cleared = YES;
                dispatch_semaphore_signal(sem);
            };
            if (targetHosts.count > 0 && [store respondsToSelector:fetchSel] && [store respondsToSelector:removeForRecordsSel]) {
                SEL displayNameSel = NSSelectorFromString(@"displayName");
                void (^onRecords)(NSArray *) = ^(NSArray *records) {
                    NSMutableArray *matched = [NSMutableArray array];
                    for (id rec in records) {
                        if (![rec respondsToSelector:displayNameSel]) {
                            continue;
                        }
                        NSString *name = ((NSString * (*)(id, SEL))(void *)objc_msgSend)(rec, displayNameSel);
                        if (name == nil) {
                            continue;
                        }
                        for (NSString *host in targetHosts) {
                            if (sayit_host_matches_record_name(host, name)) {
                                [matched addObject:rec];
                                break;
                            }
                        }
                    }
                    if (matched.count == 0) {
                        done();
                        return;
                    }
                    ((void (*)(id, SEL, id, id, id))(void *)objc_msgSend)(
                        store,
                        removeForRecordsSel,
                        types,
                        matched,
                        done
                    );
                };
                ((void (*)(id, SEL, id, id))(void *)objc_msgSend)(store, fetchSel, types, onRecords);
                return;
            }
            if (![store respondsToSelector:removeSinceSel]) {
                dispatch_semaphore_signal(sem);
                return;
            }
            ((void (*)(id, SEL, id, id, id))(void *)objc_msgSend)(
                store,
                removeSinceSel,
                types,
                [NSDate distantPast],
                done
            );
        };
        if ([NSThread isMainThread]) {
            work();
            NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:3.0];
            while (!state.cleared && [[NSDate date] compare:deadline] == NSOrderedAscending) {
                if (dispatch_semaphore_wait(sem, DISPATCH_TIME_NOW) == 0) {
                    break;
                }
                [[NSRunLoop currentRunLoop] runMode:NSDefaultRunLoopMode
                                         beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
            }
        } else {
            dispatch_async(dispatch_get_main_queue(), work);
            dispatch_semaphore_wait(
                sem,
                dispatch_time(DISPATCH_TIME_NOW, (int64_t)(3 * NSEC_PER_SEC))
            );
        }
        return state.cleared ? true : false;
    }
}
