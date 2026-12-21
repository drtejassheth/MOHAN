; MOHAN installer for Windows (NSIS 3, Unicode).
;
;   makensis /DVERSION=0.4.0 /DSRC=C:\path\to\target\release /DOUT=C:\path\MOHAN-0.4.0-windows-setup.exe installer.nsi
;
; Installs for the current person only (no administrator prompt) into %LOCALAPPDATA%\Programs\MOHAN, so the
; app can update itself quietly later. The "Updates" page asks whether MOHAN should update automatically; the
; answer is the one-word file %LOCALAPPDATA%\MOHAN\auto-update ("on" or "off"), which the app reads and which
; IT and audit > Updates changes later.
;
; Switches:
;   /S                   install without showing windows
;   /AUTOUPDATE=on|off   set the update choice (left as it is when not given)
;   /UPDATE              used by the app when it updates itself: open MOHAN again when done
;   /D=C:\folder         install folder (must be the last switch, no quotes)

Unicode true
!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef SRC
  !define SRC "..\..\target\release"
!endif
!ifndef OUT
  !define OUT "MOHAN-${VERSION}-windows-setup.exe"
!endif

!define EXE "MOHAN.exe"
!define SERVER "mohan-server.exe"
!define REG_APP "Software\MOHAN"
!define REG_UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\MOHAN"
!define WEBVIEW2 "Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "MOHAN"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\MOHAN"
InstallDirRegKey HKCU "${REG_APP}" "InstallDir"
SetCompressor /SOLID lzma
ManifestDPIAware true
BrandingText "MOHAN ${VERSION} - test version, not for patient care"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "MOHAN"
VIAddVersionKey "FileDescription" "MOHAN installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Test version. Synthetic data only. Not for patient care."

Var AutoUpdate      ; "on", "off", or "" = leave the existing choice alone
Var IsUpdate        ; "1" when the app is updating itself
Var UpdateCheckbox

; ---------------- pages ----------------
!define MUI_ICON "mohan.ico"
!define MUI_UNICON "mohan.ico"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TEXT "This installs MOHAN ${VERSION} for you on this computer.$\r$\n$\r$\nThis is a test version with made-up patients. It is not for patient care.$\r$\n$\r$\nThe first time MOHAN starts it prepares its database. That takes a minute and needs the internet once."
!insertmacro MUI_PAGE_WELCOME
Page custom UpdatesPage UpdatesPageLeave
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Open MOHAN"
!insertmacro MUI_PAGE_FINISH

!define MUI_UNCONFIRMPAGE_TEXT_TOP "MOHAN will be removed from this computer. The hospital data it stored here ($LOCALAPPDATA\MOHAN) is kept."
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; ---------------- the update choice ----------------
; $0 = the choice already saved on this computer: "on", "off" or "".
Function ReadSavedChoice
  StrCpy $0 ""
  IfFileExists "$LOCALAPPDATA\MOHAN\auto-update" 0 done
  ClearErrors
  FileOpen $1 "$LOCALAPPDATA\MOHAN\auto-update" r
  IfErrors done
  FileRead $1 $2
  FileClose $1
  StrCpy $2 $2 2
  StrCmp $2 "on" 0 +2
    StrCpy $0 "on"
  StrCmp $2 "of" 0 +2
    StrCpy $0 "off"
  done:
  ClearErrors
FunctionEnd

Function .onInit
  StrCpy $AutoUpdate ""
  StrCpy $IsUpdate "0"
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate "1"
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/AUTOUPDATE=" $R1
  ${IfNot} ${Errors}
    ${If} $R1 == "on"
    ${OrIf} $R1 == "off"
      StrCpy $AutoUpdate $R1
    ${EndIf}
  ${EndIf}
  ClearErrors
FunctionEnd

Function UpdatesPage
  !insertmacro MUI_HEADER_TEXT "Updates" "Choose how MOHAN gets new versions."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}

  ${NSD_CreateLabel} 0 0 100% 26u "New versions of MOHAN are published on its GitHub page. MOHAN can download and install them for you, so this computer always has the latest version."
  Pop $0
  ${NSD_CreateCheckbox} 0 36u 100% 12u "&Update MOHAN automatically (recommended)"
  Pop $UpdateCheckbox
  ${NSD_CreateLabel} 12u 52u 96% 56u "A new version is downloaded in the background and installed the next time MOHAN starts. MOHAN never restarts while you are working.$\r$\n$\r$\nYou can change this later inside MOHAN: IT and audit > Updates."
  Pop $0

  ; Ticked unless this computer already said no (or /AUTOUPDATE=off was given).
  StrCpy $3 "on"
  ${If} $AutoUpdate != ""
    StrCpy $3 $AutoUpdate
  ${Else}
    Call ReadSavedChoice
    ${If} $0 == "off"
      StrCpy $3 "off"
    ${EndIf}
  ${EndIf}
  ${If} $3 == "on"
    ${NSD_Check} $UpdateCheckbox
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function UpdatesPageLeave
  ${NSD_GetState} $UpdateCheckbox $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $AutoUpdate "on"
  ${Else}
    StrCpy $AutoUpdate "off"
  ${EndIf}
FunctionEnd

; ---------------- install ----------------
Section "MOHAN" SecMain
  SectionIn RO
  SetShellVarContext current
  SetOutPath "$INSTDIR"

  ; A running MOHAN keeps its files locked. When the app updates itself it closes right after starting this
  ; installer and its server follows a few seconds later, so wait for the files to come free.
  StrCpy $R7 180                    ; without windows: wait up to 90 seconds
  ${IfNot} ${Silent}
    StrCpy $R7 8                    ; with windows: ask after 4 seconds
  ${EndIf}
  StrCpy $R8 0
  ${Do}
    ClearErrors
    Delete "$INSTDIR\${EXE}"
    Delete "$INSTDIR\${SERVER}"
    ${IfNot} ${Errors}
      ${ExitDo}
    ${EndIf}
    IntOp $R8 $R8 + 1
    ${If} $R8 >= $R7
      ${If} ${Silent}
        SetErrorLevel 2
        Abort "MOHAN is still running."
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "MOHAN is still open.$\r$\n$\r$\nClose it, then choose Retry." IDRETRY +2
      Abort "MOHAN is still open. Close it and run the installer again."
      StrCpy $R8 0
    ${EndIf}
    Sleep 500
  ${Loop}
  ClearErrors

  File "/oname=${EXE}" "${SRC}\mohan-desktop.exe"
  File "/oname=${SERVER}" "${SRC}\mohan-api.exe"
  File "mohan.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateShortcut "$SMPROGRAMS\MOHAN.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\mohan.ico"
  ${If} $IsUpdate != "1"
    CreateShortcut "$DESKTOP\MOHAN.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\mohan.ico"
  ${EndIf}

  WriteRegStr HKCU "${REG_APP}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${REG_APP}" "Version" "${VERSION}"
  WriteRegStr HKCU "${REG_UNINSTALL}" "DisplayName" "MOHAN"
  WriteRegStr HKCU "${REG_UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${REG_UNINSTALL}" "Publisher" "MOHAN (test version)"
  WriteRegStr HKCU "${REG_UNINSTALL}" "DisplayIcon" "$INSTDIR\mohan.ico"
  WriteRegStr HKCU "${REG_UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${REG_UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${REG_UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${REG_UNINSTALL}" "URLInfoAbout" "https://github.com/drtejassheth/MOHAN"
  WriteRegDWORD HKCU "${REG_UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${REG_UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${REG_UNINSTALL}" "EstimatedSize" "$0"

  ; The update choice, when one was made (the Updates page, or /AUTOUPDATE=).
  ${If} $AutoUpdate != ""
    CreateDirectory "$LOCALAPPDATA\MOHAN"
    FileOpen $0 "$LOCALAPPDATA\MOHAN\auto-update" w
    FileWrite $0 "$AutoUpdate"
    FileClose $0
  ${EndIf}

  ; MOHAN draws its screens with Microsoft Edge WebView2 (part of Windows 11 and of up-to-date Windows 10).
  ${IfNot} ${Silent}
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\${WEBVIEW2}" "pv"
    ${If} $0 == ""
      ReadRegStr $0 HKLM "SOFTWARE\${WEBVIEW2}" "pv"
    ${EndIf}
    ${If} $0 == ""
      ReadRegStr $0 HKCU "Software\${WEBVIEW2}" "pv"
    ${EndIf}
    ${If} $0 == ""
      MessageBox MB_YESNO|MB_ICONINFORMATION "MOHAN draws its screens with Microsoft Edge WebView2, which was not found on this computer.$\r$\n$\r$\nOpen Microsoft's download page now?" IDNO +2
      ExecShell "open" "https://developer.microsoft.com/microsoft-edge/webview2/"
    ${EndIf}
  ${EndIf}
  ClearErrors
SectionEnd

Function .onInstSuccess
  ${If} $IsUpdate == "1"
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
FunctionEnd

; ---------------- uninstall ----------------
Section "Uninstall"
  SetShellVarContext current
  ClearErrors
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\${SERVER}"
  ${If} ${Errors}
    SetErrorLevel 2
    Abort "MOHAN is still open. Close it and try again."
  ${EndIf}
  Delete "$INSTDIR\mohan.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\MOHAN.lnk"
  Delete "$DESKTOP\MOHAN.lnk"
  DeleteRegKey HKCU "${REG_UNINSTALL}"
  DeleteRegKey HKCU "${REG_APP}"
  ; The hospital data in %LOCALAPPDATA%\MOHAN is left in place.
SectionEnd
