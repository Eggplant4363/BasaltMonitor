; Basalt Monitor — Windows installer (NSIS 3)
;
; 构建(在项目根目录执行):
;   pwsh packaging\make-installer.ps1        ; 版本号自动取自 Cargo.toml
;   makensis packaging\nsis-installer.nsi    ; 手动构建,使用下方默认版本
; 产物: dist\BasaltMonitor-<版本>-setup.exe
;
; 按用户安装($LOCALAPPDATA\Programs\BasaltMonitor),免管理员权限。
; 卸载时保留用户配置(%APPDATA%\basalt-monitor.json),不清除窗口位置等设置。

!ifndef APP_VERSION
!define APP_VERSION "2.1.24"
!endif
!define APP_NAME  "Basalt Monitor"
!define APP_EXE   "basalt-monitor.exe"
!define APP_PUB   "orris"
!define REG_KEY   "Software\BasaltMonitor"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\BasaltMonitor"

Unicode true
Name "${APP_NAME}"
OutFile "..\dist\BasaltMonitor-${APP_VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\BasaltMonitor"
InstallDirRegKey HKCU "${REG_KEY}" "InstallLocation"

VIProductVersion "${APP_VERSION}.0"
VIFileVersion    "${APP_VERSION}.0"
VIAddVersionKey "ProductName"     "${APP_NAME}"
VIAddVersionKey "ProductVersion"  "${APP_VERSION}"
VIAddVersionKey "FileVersion"     "${APP_VERSION}"
VIAddVersionKey "CompanyName"     "${APP_PUB}"
VIAddVersionKey "FileDescription" "Basalt prefill/decode throughput HUD"
VIAddVersionKey "LegalCopyright"  "MIT License"

!define MUI_ICON   "..\icon.ico"
!define MUI_UNICON "..\icon.ico"
Icon "..\icon.ico"
UninstallIcon "..\icon.ico"

!include MUI2.nsh
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "立即运行 ${APP_NAME}"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

; ------------------------------------------------------------- 主安装段
Section "${APP_NAME} ${APP_VERSION}" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"
  ; 升级体验：先静默结束正在运行的实例，避免安装文件被占用
  nsExec::Exec 'taskkill /F /IM basalt-monitor.exe'
  Sleep 600
  File "..\target\release\${APP_EXE}"
  File "..\LICENSE"

  ; 开始菜单快捷方式
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\卸载.lnk" "$INSTDIR\Uninstall.exe"

  ; 卸载信息(控制面板"程序和功能"可见)
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName"     "${APP_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion"  "${APP_VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher"       "${APP_PUB}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon"     "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  WriteRegStr HKCU "${REG_KEY}" "InstallLocation" "$INSTDIR"

  WriteUninstaller "$INSTDIR\Uninstall.exe"
SectionEnd

Section "桌面快捷方式" SecDesktop
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

; ------------------------------------------------------------- 卸载段
; 只删安装目录与快捷方式/注册表项;用户配置(%APPDATA% 下的
; basalt-monitor.json / basalt-monitor.lock)保留不动。
Section "Uninstall"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\卸载.lnk"
  RMDir  "$SMPROGRAMS\${APP_NAME}"

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir  "$INSTDIR"

  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "${REG_KEY}"
SectionEnd
