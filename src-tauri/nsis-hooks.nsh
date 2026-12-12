; 本文件是 Windows 安装器**唯一**的钩子入口。
;
; NSIS 的宏名全局唯一，同名宏不能定义两次，因此所有 NSIS_HOOK_* 必须集中在这里。
; 曾经还有一份 src-tauri/windows/nsis-hooks.nsh 由 tauri.conf.json 声明，但
; tauri.windows.conf.json 的 installerHooks 是整体替换而非合并，Windows 构建（唯一的
; 打包目标）只会加载本文件，那一份里的 .sayit 图标注册与 UPDATEFILEASSOC 从未执行过。
; 新增钩子请直接加进下面对应的宏，不要另建文件。

; 产品名 PRODUCTNAME（中文）用于开始菜单/桌面快捷方式/卸载信息等展示文本。
; 若用户在安装向导中直接采用了默认路径（由 PRODUCTNAME 拼出，含中文），
; 这里把安装目录名替换成固定英文目录 say-it，避免路径出现中文字符；
; 若用户手动改过安装路径，则尊重用户选择、不做替换。
!macro NSIS_HOOK_PREINSTALL
  Delete "$INSTDIR\onnxruntime.dll"
  Delete "$INSTDIR\onnxruntime_providers_shared.dll"
  Delete "$INSTDIR\sherpa-onnx-c-api.dll"
  Delete "$INSTDIR\sherpa-onnx-cxx-api.dll"
  Delete "$INSTDIR\transcribe.dll"
  Delete "$INSTDIR\ggml*.dll"
  !if "${INSTALLMODE}" == "currentUser"
    ${If} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
    ${OrIf} $INSTDIR == "$LOCALAPPDATA\${MAINBINARYNAME}"
      StrCpy $INSTDIR "$LOCALAPPDATA\say-it"
      SetOutPath $INSTDIR
    ${EndIf}
  !endif
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; 运行库随打包资源落在 target\release，主程序只在自己所在目录找 DLL。
  CopyFiles /SILENT "$INSTDIR\target\release\*.dll" "$INSTDIR"
  Delete "$INSTDIR\target\release\*.dll"
  RMDir "$INSTDIR\target\release"
  RMDir "$INSTDIR\target"

  ; Tauri 的 fileAssociations 只写了 .sayit 的 ProgID，没写 DefaultIcon，
  ; 于是资源管理器里 .sayit 显示为白板图标。补上并通知外壳刷新关联缓存，
  ; 否则新装/升级后要等系统自己过期才生效。
  ReadRegStr $R0 SHCTX "Software\Classes\.sayit" ""
  ${If} $R0 != ""
    WriteRegStr SHCTX "Software\Classes\$R0\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  ${EndIf}

  ; 清理旧全角产品名「说吧！」遗留的卸载项、文件关联、自启项与快捷方式，确保旧版升级无需用户手动处理。
  DeleteRegKey SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\说吧！"
  DeleteRegKey SHCTX "${MANUKEY}\说吧！"
  DeleteRegKey SHCTX "Software\Classes\说吧！扩展包"

  ClearErrors
  ReadRegStr $R1 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "说吧！"
  ${IfNot} ${Errors}
    ${If} $R1 != ""
      ReadRegStr $R2 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
      ${If} $R2 == ""
        WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" $R1
      ${EndIf}
    ${EndIf}
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "说吧！"
  ${EndIf}

  !insertmacro IsShortcutTarget "$DESKTOP\说吧！.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $R1
  ${If} $R1 = 1
    !insertmacro UnpinShortcut "$DESKTOP\说吧！.lnk"
    Delete "$DESKTOP\说吧！.lnk"
    ${IfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
      CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}

  !insertmacro IsShortcutTarget "$SMPROGRAMS\说吧！.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $R1
  ${If} $R1 = 1
    !insertmacro UnpinShortcut "$SMPROGRAMS\说吧！.lnk"
    Delete "$SMPROGRAMS\说吧！.lnk"
    ${IfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}

  !insertmacro UPDATEFILEASSOC
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; 仅在真正卸载（非覆盖升级）时检测说吧系统输入法（TSF）注册痕迹；
  ; NSIS 卸载器本身为 32 位进程，需分别检查 64 位视图（CLSID 与 CTF TIP）及 32 位 WOW6432Node 视图。
  ${If} $UpdateMode <> 1
    StrCpy $R1 ""
    SetRegView 64
    ReadRegStr $R2 HKLM "SOFTWARE\Classes\CLSID\{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}\InprocServer32" ""
    ${If} $R2 != ""
      StrCpy $R1 "1"
    ${EndIf}
    EnumRegKey $R3 HKLM "SOFTWARE\Microsoft\CTF\TIP\{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}" 0
    ${If} $R3 != ""
      StrCpy $R1 "1"
    ${EndIf}
    SetRegView 32
    ReadRegStr $R4 HKLM "SOFTWARE\Classes\CLSID\{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}\InprocServer32" ""
    ${If} $R4 != ""
      StrCpy $R1 "1"
    ${EndIf}
    SetRegView lastused

    ${If} $R1 != ""
      IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 +2
        ExecShellWait "runas" "$INSTDIR\${MAINBINARYNAME}.exe" "--ime-unregister" SW_HIDE
    ${EndIf}
  ${EndIf}

  Delete "$INSTDIR\onnxruntime.dll"
  Delete "$INSTDIR\onnxruntime_providers_shared.dll"
  Delete "$INSTDIR\sherpa-onnx-c-api.dll"
  Delete "$INSTDIR\sherpa-onnx-cxx-api.dll"
  Delete "$INSTDIR\transcribe.dll"
  Delete "$INSTDIR\ggml*.dll"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; 关联已被卸载器移除，通知外壳刷新，避免残留的旧图标与打开方式。
  !insertmacro UPDATEFILEASSOC
!macroend
