; lamzuctl per-user installer (SPEC §15 M6).
;
; A cargo-packager NSIS template: cargo-packager fills the double-brace
; fields (handlebars) and runs its own downloaded makensis. scripts/package.ps1 is
; the only supported way to build it; it sets LAMZUCTL_PACKAGING to this
; folder (so the helper script can be embedded) and LAMZUCTL_FILE_VERSION to
; the version as four numbers (VIProductVersion rejects "0.3.0-beta.1").
;
; - Per-user, no UAC: %LOCALAPPDATA%\Programs\lamzuctl (where the Stream Deck
;   plugin looks for lamzud.exe). Metadata under HKCU.
; - Before installing over an existing copy, and before uninstalling, the
;   agent and app running from the install folder are stopped
;   (installer-helper.ps1 -Action Stop: "lamzuctl agent stop", then by
;   process ID for processes whose executable is in the folder).
; - Optional sections: start at login (HKCU Run value "lamzuctl", what the
;   tray's "Start at login" toggles) and adding the folder to the user PATH.
; - After installing, lamzud is started.
; - Uninstall removes the files, the shortcut, the Run value, the PATH entry
;   and the uninstall key. Logs in %LOCALAPPDATA%\lamzuctl are kept.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include MUI2.nsh
!include LogicLib.nsh
!include WinMessages.nsh
!include Sections.nsh

!define PRODUCTNAME "{{product_name}}"
!define VERSION "{{version}}"
!define PUBLISHER "{{manufacturer}}"
!define IDENTIFIER "{{identifier}}"
!define DESCRIPTION "{{short_description}}"
!define APPEXE "{{main_binary_name}}.exe"
!define APPSRC "{{main_binary_path}}"
!define ICON "{{installer_icon}}"
!define LICENSEFILE "{{license}}"
!define ESTIMATEDSIZE "{{estimated_size}}"
!define HOMEPAGE "https://github.com/DenzoNL/lamzuctl"
!define AGENTEXE "lamzud.exe"
!define CLIEXE "lamzuctl.exe"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCTNAME}"
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUNVALUE "lamzuctl"
!define PACKAGING "$%LAMZUCTL_PACKAGING%"

Name "${PRODUCTNAME}"
BrandingText "${PRODUCTNAME} ${VERSION}"
OutFile "{{out_file}}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCTNAME}"
ShowInstDetails show
ShowUninstDetails show

VIProductVersion "$%LAMZUCTL_FILE_VERSION%"
VIAddVersionKey "ProductName" "${PRODUCTNAME}"
VIAddVersionKey "FileDescription" "${PRODUCTNAME} installer"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "MIT License"
VIAddVersionKey "FileVersion" "$%LAMZUCTL_FILE_VERSION%"
VIAddVersionKey "ProductVersion" "${VERSION}"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC

!define MUI_WELCOMEPAGE_TEXT "This installs ${PRODUCTNAME} ${VERSION} for your user account: the background agent (tray icon), the app and the lamzuctl command-line tool.$\r$\n$\r$\nlamzuctl is unofficial and not affiliated with Lamzu.$\r$\n$\r$\nA running ${PRODUCTNAME} from an earlier install is stopped first."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${LICENSEFILE}"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APPEXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Open ${PRODUCTNAME}"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Run installer-helper.ps1 (extracted to $PLUGINSDIR) with an action; the
; output goes to the details log. Failures are logged, not fatal.
!macro Helper ACTION DIR
  InitPluginsDir
  File "/oname=$PLUGINSDIR\installer-helper.ps1" "${PACKAGING}\installer-helper.ps1"
  DetailPrint "installer-helper ${ACTION}"
  nsExec::ExecToLog 'powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\installer-helper.ps1" -Action ${ACTION} -Dir "${DIR}"'
  Pop $0
  ${If} $0 != 0
    DetailPrint "installer-helper ${ACTION} exited with $0"
  ${EndIf}
!macroend

Section "${PRODUCTNAME} (agent, app and CLI)" SecMain
  SectionIn RO
  SetShellVarContext current

  ; Stop the agent and app of an earlier install in this folder.
  ${If} ${FileExists} "$INSTDIR\*.exe"
    !insertmacro Helper Stop "$INSTDIR"
  ${EndIf}

  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "/oname=${APPEXE}" "${APPSRC}"
  {{#each resources}}
  File "/oname={{this}}" "{{@key}}"
  {{/each}}
  File "/oname=LICENSE.txt" "${LICENSEFILE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Start Menu: the app, with its embedded icon.
  CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${APPEXE}" "" "$INSTDIR\${APPEXE}" 0

  ; Apps & features (per user).
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${APPEXE}$\",0"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTKEY}" "URLInfoAbout" "${HOMEPAGE}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" ${ESTIMATEDSIZE}
SectionEnd

Section "Start the agent at login (tray icon)" SecAutostart
  WriteRegStr HKCU "${RUNKEY}" "${RUNVALUE}" "$\"$INSTDIR\${AGENTEXE}$\""
SectionEnd

Section "Add the lamzuctl command to PATH" SecPath
  !insertmacro Helper PathAdd "$INSTDIR"
  ; Tell Explorer, so new terminals see it.
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
SectionEnd

; Runs last: undo what unticked sections would have left from an earlier
; install, then start the agent.
Section "-Finish"
  ${IfNot} ${SectionIsSelected} ${SecAutostart}
    DeleteRegValue HKCU "${RUNKEY}" "${RUNVALUE}"
  ${EndIf}
  ${IfNot} ${SectionIsSelected} ${SecPath}
    !insertmacro Helper PathRemove "$INSTDIR"
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
  ${EndIf}
  DetailPrint "Starting ${AGENTEXE}"
  Exec '"$INSTDIR\${AGENTEXE}"'
SectionEnd

Function .onInit
  SetShellVarContext current
  ; Upgrading: keep "start at login" off if it was turned off since.
  ReadRegStr $0 HKCU "${UNINSTKEY}" "DisplayVersion"
  ${If} $0 != ""
    ReadRegStr $1 HKCU "${RUNKEY}" "${RUNVALUE}"
    ${If} $1 == ""
      !insertmacro UnselectSection ${SecAutostart}
    ${EndIf}
  ${EndIf}
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  !insertmacro Helper Stop "$INSTDIR"

  DeleteRegValue HKCU "${RUNKEY}" "${RUNVALUE}"
  !insertmacro Helper PathRemove "$INSTDIR"
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000

  Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  Delete "$INSTDIR\${APPEXE}"
  ; Two backslashes before the braces: one would escape them (handlebars).
  {{#each resources}}
  Delete "$INSTDIR\\{{this}}"
  {{/each}}
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINSTKEY}"
  DetailPrint "Logs in $LOCALAPPDATA\${PRODUCTNAME}\logs are kept."
SectionEnd
