; VibeFlow installer for Windows 10/11 (x64). Built by scripts/build.ps1:
;   makensis /DVERSION=2.0.0 /DSTAGE=<folder> /DOUTFILE=<file> installer.nsi
; It installs for the current user only: no administrator rights are asked.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

!define APP "VibeFlow"
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"
!define WEBVIEW "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "Software\${APP}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "${APP} ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "${APP} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Apache-2.0"

!define MUI_ICON "${STAGE}\vibeflow.ico"
!define MUI_UNICON "${STAGE}\vibeflow.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\vibeflow-desktop.exe"
!insertmacro MUI_PAGE_LICENSE "${STAGE}\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "French"

LangString RUNNING ${LANG_ENGLISH} "VibeFlow is running. Quit it from its icon in the notification area, then try again."
LangString RUNNING ${LANG_FRENCH} "VibeFlow est ouvert. Quittez-le depuis son icône de la zone de notification, puis réessayez."
LangString NOWEBVIEW ${LANG_ENGLISH} "The Microsoft Edge WebView2 runtime was not found. The VibeFlow window needs it: install it from https://developer.microsoft.com/microsoft-edge/webview2. The vibeflow.exe server works without it."
LangString NOWEBVIEW ${LANG_FRENCH} "Le composant Microsoft Edge WebView2 est introuvable. La fenêtre de VibeFlow en a besoin : installez-le depuis https://developer.microsoft.com/microsoft-edge/webview2. Le serveur vibeflow.exe fonctionne sans lui."
LangString KEPT ${LANG_ENGLISH} "Your data was kept in $APPDATA\VibeFlow."
LangString KEPT ${LANG_FRENCH} "Vos données ont été conservées dans $APPDATA\VibeFlow."

; A program that runs cannot be opened for writing.
!macro CheckFree UN
Function ${UN}CheckFree
  retry:
  ${If} ${FileExists} "$INSTDIR\vibeflow-desktop.exe"
    ClearErrors
    FileOpen $0 "$INSTDIR\vibeflow-desktop.exe" a
    ${If} ${Errors}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(RUNNING)" /SD IDCANCEL IDRETRY retry
      SetErrorLevel 2
      Abort
    ${EndIf}
    FileClose $0
  ${EndIf}
FunctionEnd
!macroend
!insertmacro CheckFree ""
!insertmacro CheckFree "un."

Section "Install"
  Call CheckFree
  SetOutPath "$INSTDIR"
  File "${STAGE}\vibeflow-desktop.exe"
  File "${STAGE}\vibeflow.exe"
  File "${STAGE}\vibeflow.ico"
  File "${STAGE}\LICENSE"
  File "${STAGE}\NOTICE"
  File "${STAGE}\README.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APP}"
  CreateShortcut "$SMPROGRAMS\${APP}\${APP}.lnk" "$INSTDIR\vibeflow-desktop.exe"
  CreateShortcut "$SMPROGRAMS\${APP}\${APP} (web server).lnk" "$INSTDIR\vibeflow.exe" "start --open"
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\vibeflow-desktop.exe"

  WriteRegStr HKCU "Software\${APP}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "VibeFlow contributors"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\vibeflow.ico"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" $0

  SetRegView 32
  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW}" "pv"
  SetRegView default
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\${WEBVIEW}" "pv"
  ${EndIf}
  ${If} $0 == ""
    MessageBox MB_OK|MB_ICONINFORMATION "$(NOWEBVIEW)" /SD IDOK
  ${EndIf}
SectionEnd

Section "Uninstall"
  Call un.CheckFree
  Delete "$INSTDIR\vibeflow-desktop.exe"
  Delete "$INSTDIR\vibeflow.exe"
  Delete "$INSTDIR\vibeflow.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}\${APP}.lnk"
  Delete "$SMPROGRAMS\${APP}\${APP} (web server).lnk"
  RMDir "$SMPROGRAMS\${APP}"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegKey HKCU "${UNINST}"
  DeleteRegKey HKCU "Software\${APP}"
  ; Flows, credentials and notes are never removed.
  ${If} ${FileExists} "$APPDATA\VibeFlow\*.*"
    MessageBox MB_OK|MB_ICONINFORMATION "$(KEPT)" /SD IDOK
  ${EndIf}
SectionEnd
