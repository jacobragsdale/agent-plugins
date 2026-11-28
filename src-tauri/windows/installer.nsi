; The per-user installer: Agent Plugins_<version>_x64-setup.exe. It needs no
; admin rights and installs into %LOCALAPPDATA%\Agent Plugins.
;
; Built by scripts/package-windows.ps1, which passes:
;   /DVERSION=<x.y.z>  /DSOURCE=<folder with the built executables>
;   /DOUTFILE=<installer to write>
;
; The install folder, the registry keys, and the shortcut names are the ones
; the 0.2 installers used, so this one upgrades those installs in place and
; their uninstall entry stays the single one.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!define PRODUCT "Agent Plugins"
!define PUBLISHER "jacobragsdale"
!define EXE "agent-plugins.exe"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define PRODUCTKEY "Software\${PUBLISHER}\${PRODUCT}"

Name "${PRODUCT}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\${PRODUCT}"
InstallDirRegKey HKCU "${PRODUCTKEY}" ""
BrandingText "${PRODUCT} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "${PRODUCT} Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Jacob Ragsdale"

!define MUI_ICON "..\icons\icon.ico"
!define MUI_UNICON "..\icons\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Open ${PRODUCT}"

; One page of progress and one to finish: there is nothing to choose.
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; An update passes /UPDATE: the files are being replaced, not removed, so the
; app's own settings (its PATH entry, Launch at Login) stay as they are.
Var UpdateMode

!macro ReadUpdateFlag
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${If} ${Errors}
    StrCpy $UpdateMode 0
  ${Else}
    StrCpy $UpdateMode 1
  ${EndIf}
!macroend

; The running app holds its executable open, and it hides in the tray rather
; than closing. Ends this person's copy; other people signed in to the same
; computer keep theirs.
!macro CloseRunningApp
  nsExec::Exec 'cmd.exe /c taskkill /F /IM ${EXE} /FI "USERNAME eq %USERNAME%"'
  Pop $0
  Sleep 1000
!macroend

Function .onInit
  !insertmacro ReadUpdateFlag
FunctionEnd

Function un.onInit
  !insertmacro ReadUpdateFlag
FunctionEnd

Section "Install"
  !insertmacro CloseRunningApp
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "/oname=${EXE}" "${SOURCE}\${EXE}"
  ; agent-plugins.com is the console twin of agent-plugins.exe. For a bare
  ; `agent-plugins`, shells run .com before .exe and wait for it, so commands
  ; print their output and return their exit code.
  File "/oname=agent-plugins.com" "${SOURCE}\agent-plugins-console.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\${EXE}"
  CreateShortcut "$DESKTOP\${PRODUCT}.lnk" "$INSTDIR\${EXE}"

  WriteRegStr HKCU "${PRODUCTKEY}" "" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${EXE}$\""
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "$0"
SectionEnd

Section "Uninstall"
  ; The app puts its folder on the user PATH and registers itself for
  ; agent-plugins:// links and Launch at Login. Take those away while the app
  ; is still here to do it. Should the uninstall stop short, the app puts
  ; them back the next time it starts.
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${EXE}" remove-from-path'
  ${EndIf}
  !insertmacro CloseRunningApp

  ; The uninstaller removes only the files it knows, then the folder if empty.
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\agent-plugins.com"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ${If} $UpdateMode <> 1
    Delete "$SMPROGRAMS\${PRODUCT}.lnk"
    Delete "$DESKTOP\${PRODUCT}.lnk"
    DeleteRegKey HKCU "${UNINSTKEY}"
    DeleteRegKey HKCU "${PRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "Software\${PUBLISHER}"
  ${EndIf}
SectionEnd
