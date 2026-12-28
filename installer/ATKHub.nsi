Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"

!define APP "ATK Hub Rust"
!define EXE "atk-hub-rs.exe"
!define VERSION "0.6.1"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ATKHubRust"

Name "${APP}"
OutFile "..\dist\ATK-Hub-Rust-${VERSION}-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\ATK Hub Rust"
InstallDirRegKey HKCU "${KEY}" "InstallLocation"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "ATK Hub Rust Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "ATK Hub Rust contributors"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

Function .onInit
  SetRegView 32
  SetShellVarContext current
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "Для ATK Hub Rust нужна Windows 10 или новее." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
FunctionEnd

Section "ATK Hub Rust"
  SetOutPath "$INSTDIR"
  ClearErrors
  ${If} ${IsNativeAMD64}
    File /oname=${EXE} "..\target\x86_64-pc-windows-msvc\release\${EXE}"
  ${Else}
    File /oname=${EXE} "..\target\i686-pc-windows-msvc\release\${EXE}"
  ${EndIf}
  IfErrors failed
  File /oname=LICENSE "..\LICENSE"
  IfErrors failed
  File /oname=LICENSE-APACHE "..\LICENSE-APACHE"
  IfErrors failed
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfErrors failed
  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${KEY}" "UninstallString" "$\"$INSTDIR\Uninstall.exe$\""
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  IfErrors failed done
failed:
  MessageBox MB_OK|MB_ICONSTOP "Установка прервана. Если ATK Hub Rust открыт, закройте его и повторите установку." /SD IDOK
  SetErrorLevel 1
  Abort
done:
SectionEnd

Function un.onInit
  SetRegView 32
  SetShellVarContext current
FunctionEnd

Section "Uninstall"
  ClearErrors
  Delete "$INSTDIR\${EXE}"
  IfErrors busy
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\LICENSE-APACHE"
  Delete "$SMPROGRAMS\${APP}.lnk"
  DeleteRegKey HKCU "${KEY}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Goto done
busy:
  MessageBox MB_OK|MB_ICONSTOP "Закройте ATK Hub Rust и снова запустите удаление." /SD IDOK
  SetErrorLevel 1
  Abort
done:
SectionEnd
