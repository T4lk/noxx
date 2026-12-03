; noxx Windows installer (NSIS 3, built by scripts/package.ps1).
;
; It installs over the Tauri noxx (0.1.x) and is what that app's updater runs, so it keeps
; everything Tauri's NSIS template used for a per-user install with productName/publisher "noxx":
;   install dir      %LOCALAPPDATA%\noxx (or the folder saved in HKCU\Software\noxx\noxx)
;   uninstall entry  HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\noxx
;   shortcuts        <Start menu>\Programs\noxx.lnk, <Desktop>\noxx.lnk
;   binaries         noxx.exe, uninstall.exe
; and the command line tauri-plugin-updater passes (`/P /UPDATE /R /ARGS ...`):
;   /P       passive: progress only, no questions, closes itself
;   /S       silent (NSIS)
;   /UPDATE  updating: passive, keep the user's shortcuts as they are (don't re-create deleted ones)
;   /NS      no shortcuts
;   /R       start noxx when done (passive / silent only), with the arguments after /ARGS
;   /D=dir   install folder (NSIS, must come last)
; The uninstaller takes /P, /S, /UPDATE and /DELETEAPPDATA like Tauri's.
;
; Defines from package.ps1: VERSION (0.2.0), VIVERSION (0.2.0.0), SRCEXE (noxx.exe to pack),
; ICON (noxx.ico), OUTFILE.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "pass /DVERSION=x.y.z"
!endif
!ifndef VIVERSION
  !define VIVERSION "${VERSION}.0"
!endif

!define PRODUCTNAME "noxx"
!define MANUFACTURER "noxx"
!define BUNDLEID "dev.noxx.player"
!define MAINBINARYNAME "noxx"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCTNAME}"
!define MANUKEY "Software\${MANUFACTURER}"
!define MANUPRODUCTKEY "${MANUKEY}\${PRODUCTNAME}"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

Name "${PRODUCTNAME}"
BrandingText "${PRODUCTNAME} ${VERSION}"
OutFile "${OUTFILE}"
RequestExecutionLevel user
; Tauri's per-user default; a folder chosen earlier (Tauri saved it under MANUPRODUCTKEY) wins,
; and /D= wins over both.
InstallDir "$LOCALAPPDATA\${PRODUCTNAME}"
InstallDirRegKey HKCU "${MANUPRODUCTKEY}" ""

VIProductVersion "${VIVERSION}"
VIAddVersionKey "ProductName" "${PRODUCTNAME}"
VIAddVersionKey "FileDescription" "${PRODUCTNAME} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "${MANUFACTURER}"
VIAddVersionKey "LegalCopyright" "${MANUFACTURER}"

Var PassiveMode    ; /P (or /UPDATE)
Var UpdateMode     ; /UPDATE
Var NoShortcutMode ; /NS
Var DeleteAppData  ; uninstaller: /DELETEAPPDATA or the question
Var LaunchArgs

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
; Finish: "Create desktop shortcut" (checked) and "Run noxx", like Tauri's.
!define MUI_FINISHPAGE_NOAUTOCLOSE
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateDesktopShortcut
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_FINISH

!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; ------------------------------------------------------------------ running copy

; Waits (up to ~5 s) for $INSTDIR\noxx.exe to be free: the old app quits right after it starts
; the updater. Then closes it (passive / silent / update) or asks first.
!macro CLOSE_RUNNING_APP un
Function ${un}CloseRunningApp
  StrCpy $R1 0
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
      Return
    ${EndIf}
    ClearErrors
    FileOpen $R0 "$INSTDIR\${MAINBINARYNAME}.exe" a
    ${IfNot} ${Errors}
      FileClose $R0
      Return
    ${EndIf}
    IntOp $R1 $R1 + 1
    ${If} $R1 > 20
      ${ExitDo}
    ${EndIf}
    Sleep 250
  ${Loop}

  ${If} $PassiveMode <> 1
  ${AndIfNot} ${Silent}
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "noxx is running. Press OK to close it and continue." /SD IDOK IDOK +2
    Abort
  ${EndIf}
  ; Only the copy in this folder, not a portable one somewhere else.
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "Get-Process -Name '${MAINBINARYNAME}' -ErrorAction SilentlyContinue | Where-Object { $$_.Path -eq $$env:NOXX_TARGET } | Stop-Process -Force"`
  Pop $R0
  StrCpy $R1 0
  ${Do}
    Sleep 250
    ClearErrors
    FileOpen $R0 "$INSTDIR\${MAINBINARYNAME}.exe" a
    ${IfNot} ${Errors}
      FileClose $R0
      Return
    ${EndIf}
    IntOp $R1 $R1 + 1
  ${LoopUntil} $R1 > 20
  MessageBox MB_ICONSTOP "Couldn't close noxx. Quit it (also from the tray) and run the installer again." /SD IDOK
  Abort
FunctionEnd
!macroend
!insertmacro CLOSE_RUNNING_APP ""
!insertmacro CLOSE_RUNNING_APP "un."

; Sets NOXX_TARGET (read by the PowerShell above) to the exe in $INSTDIR.
!macro SET_TARGET_ENV
  System::Call 'kernel32::SetEnvironmentVariable(t "NOXX_TARGET", t "$INSTDIR\${MAINBINARYNAME}.exe") i'
!macroend

; ------------------------------------------------------------------ install

Function .onInit
  ${If} ${RunningX64}
    SetRegView 64
  ${Else}
    MessageBox MB_ICONSTOP "noxx needs 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  SetShellVarContext current

  StrCpy $PassiveMode 0
  StrCpy $UpdateMode 0
  StrCpy $NoShortcutMode 0
  ${GetOptions} $CMDLINE "/P" $R0
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ${GetOptions} $CMDLINE "/NS" $R0
  ${IfNot} ${Errors}
    StrCpy $NoShortcutMode 1
  ${EndIf}
  ${GetOptions} $CMDLINE "/UPDATE" $R0
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
    StrCpy $PassiveMode 1
  ${EndIf}
FunctionEnd

Function SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd

Function RunMainBinary
  Exec '"$INSTDIR\${MAINBINARYNAME}.exe"'
FunctionEnd

Function CreateStartMenuShortcut
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}
  CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
FunctionEnd

Function CreateDesktopShortcut
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}
  CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
FunctionEnd

Section Install
  SetOutPath $INSTDIR
  !insertmacro SET_TARGET_ENV
  Call CloseRunningApp

  File "/oname=${MAINBINARYNAME}.exe" "${SRCEXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Same values Tauri's installer wrote, so there is one "noxx" in Installed apps and the next
  ; installer finds this folder.
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "" $INSTDIR
  WriteRegStr HKCU "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/M=${MAINBINARYNAME}.exe /S=0K /G=0" $R0 $R1 $R2
  IntFmt $R0 "0x%08X" $R0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" $R0

  Call CreateStartMenuShortcut
  ; The finish page offers the desktop shortcut; passive and silent installs skip that page.
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    Call CreateDesktopShortcut
  ${EndIf}

  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

Function .onInstSuccess
  ; /R (from the updater): start noxx again, passing what came after /ARGS.
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${GetOptions} $CMDLINE "/R" $R0
    ${IfNot} ${Errors}
      ${GetOptions} $CMDLINE "/ARGS" $LaunchArgs
      Exec '"$INSTDIR\${MAINBINARYNAME}.exe" $LaunchArgs'
    ${EndIf}
  ${EndIf}
FunctionEnd

; ------------------------------------------------------------------ uninstall

Function un.onInit
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
  SetShellVarContext current

  StrCpy $PassiveMode 0
  StrCpy $UpdateMode 0
  StrCpy $DeleteAppData 0
  ${GetOptions} $CMDLINE "/P" $R0
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ${GetOptions} $CMDLINE "/UPDATE" $R0
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
    StrCpy $PassiveMode 1
  ${EndIf}
  ${GetOptions} $CMDLINE "/DELETEAPPDATA" $R0
  ${IfNot} ${Errors}
    StrCpy $DeleteAppData 1
  ${EndIf}
FunctionEnd

Function un.SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd

Section Uninstall
  !insertmacro SET_TARGET_ENV
  Call un.CloseRunningApp

  ${If} $PassiveMode <> 1
  ${AndIfNot} ${Silent}
  ${AndIf} $DeleteAppData <> 1
    MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONQUESTION "Also delete your noxx library, login, settings and cache?$\r$\n$\r$\nDownloaded songs in your music folder are kept." IDNO +2
    StrCpy $DeleteAppData 1
  ${EndIf}

  Delete "$INSTDIR\${MAINBINARYNAME}.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ${If} $UpdateMode <> 1
    Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${EndIf}

  DeleteRegKey HKCU "${UNINSTKEY}"

  ${If} $DeleteAppData = 1
  ${AndIf} $UpdateMode <> 1
    DeleteRegKey HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
    RMDir /r "$APPDATA\${BUNDLEID}"
    RMDir /r "$LOCALAPPDATA\${BUNDLEID}"
  ${EndIf}

  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd
