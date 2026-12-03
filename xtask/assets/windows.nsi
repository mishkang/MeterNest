Unicode true
!include "MUI2.nsh"
!include "x64.nsh"

Name "MeterNest"
OutFile "${INSTALLER}"
InstallDir "$LOCALAPPDATA\MeterNest"
InstallDirRegKey HKCU "Software\MeterNest\MeterNest" ""
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${PRODUCT_VERSION}.0"
VIAddVersionKey "ProductName" "MeterNest"
VIAddVersionKey "FileDescription" "MeterNest Setup"
VIAddVersionKey "LegalCopyright" "MeterNest"
VIAddVersionKey "ProductVersion" "${PRODUCT_VERSION}"
VIAddVersionKey "FileVersion" "${PRODUCT_VERSION}"

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\MeterNest"
!define WEBVIEW2_KEY "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\MeterNest.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
LangString WrongArch ${LANG_ENGLISH} "MeterNest requires 64-bit Windows."
LangString WrongArch ${LANG_SIMPCHINESE} "MeterNest 需要 64 位 Windows。"
LangString CloseApp ${LANG_ENGLISH} "Quit MeterNest from the notification area, then click Retry."
LangString CloseApp ${LANG_SIMPCHINESE} "请先从托盘退出 MeterNest，再点击重试。"
LangString WebViewError ${LANG_ENGLISH} "Microsoft Edge WebView2 could not be installed."
LangString WebViewError ${LANG_SIMPCHINESE} "无法安装 Microsoft Edge WebView2 运行时。"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(WrongArch)" /SD IDOK
    Abort
  ${EndIf}
  SetShellVarContext current
  SetRegView 32
FunctionEnd

Function un.onInit
  SetShellVarContext current
  SetRegView 32
FunctionEnd

!macro RequireAppClosed PREFIX
Function ${PREFIX}RequireAppClosed
  IfFileExists "$INSTDIR\MeterNest.exe" TryOpen Done
TryOpen:
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\MeterNest.exe", i 0x40000000, i 1, p 0, i 3, i 0, p 0) p .r0'
  IntCmp $0 -1 Retry
  System::Call 'kernel32::CloseHandle(p r0)'
  Goto Done
Retry:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(CloseApp)" /SD IDCANCEL IDRETRY TryOpen
  Abort
Done:
FunctionEnd
!macroend

!insertmacro RequireAppClosed ""
!insertmacro RequireAppClosed "un."

Function InstallWebView
  ReadRegStr $0 HKLM "${WEBVIEW2_KEY}" "pv"
  StrCmp $0 "" 0 Found
  ReadRegStr $0 HKCU "${WEBVIEW2_KEY}" "pv"
Found:
  StrCmp $0 "" Download
  StrCmp $0 "0.0.0.0" Download Done
Download:
  InitPluginsDir
  NSISdl::download "https://go.microsoft.com/fwlink/p/?LinkId=2124703" "$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe"
  Pop $0
  StrCmp $0 "success" 0 Failed
  ExecWait '"$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" /silent /install' $0
  StrCmp $0 "0" Done
Failed:
  MessageBox MB_OK|MB_ICONSTOP "$(WebViewError)" /SD IDOK
  SetErrorLevel 1
  Abort
Done:
FunctionEnd

Section "MeterNest"
  Call RequireAppClosed
  Call InstallWebView
  SetOutPath "$INSTDIR"
  File "/oname=MeterNest.exe" "${APP_BINARY}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortCut "$SMPROGRAMS\MeterNest.lnk" "$INSTDIR\MeterNest.exe"
  ExecWait '"$INSTDIR\MeterNest.exe" --register-shortcut "$SMPROGRAMS\MeterNest.lnk"' $0
  ${If} $0 != 0
    DetailPrint "Could not register the Start Menu shortcut for Windows notifications."
  ${EndIf}
  WriteRegStr HKCU "Software\MeterNest\MeterNest" "" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "MeterNest"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${PRODUCT_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "MeterNest"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\MeterNest.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Call un.RequireAppClosed
  Delete "$INSTDIR\MeterNest.exe"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\MeterNest.lnk"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "MeterNest"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "Software\MeterNest\MeterNest"
  RMDir "$INSTDIR"
SectionEnd
