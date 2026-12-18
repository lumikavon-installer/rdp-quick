!include "x64.nsh"
!define MUI_LANGDLL_ALWAYSSHOW
!define MUI_LANGDLL_ALLLANGUAGES
!define MUI_UNICON "${__FILEDIR__}\..\icons\icon.ico"
!define RDP_QUICK_LANGUAGE_FILE "install-language.txt"
!define RDP_QUICK_CHINESE_LANGID 2052
!define RDP_QUICK_CLI_SOURCE "$%RDP_QUICK_CLI_SOURCE%"
!define RDP_QUICK_CLI_KEY "SOFTWARE\RdpQuick\CLI"
Var RdpQuickCliWasOwned
Var RdpQuickPreviousCliOwner
Var RdpQuickSystemStage
Var RdpQuickAppStage
Var RdpQuickShortcutName
Var RdpQuickOtherShortcutName
Var RdpQuickShortcutTarget

!macro RdpQuickLocalizeShortcut folder
  !insertmacro IsShortcutTarget "${folder}\$RdpQuickOtherShortcutName.lnk" "$RdpQuickShortcutTarget"
  Pop $0
  ${If} $0 = 1
    ${IfNot} ${FileExists} "${folder}\$RdpQuickShortcutName.lnk"
      Rename "${folder}\$RdpQuickOtherShortcutName.lnk" "${folder}\$RdpQuickShortcutName.lnk"
    ${Else}
      !insertmacro IsShortcutTarget "${folder}\$RdpQuickShortcutName.lnk" "$RdpQuickShortcutTarget"
      Pop $0
      ${If} $0 = 1
        Delete "${folder}\$RdpQuickOtherShortcutName.lnk"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro RdpQuickMoveStartMenuShortcut source
  !insertmacro IsShortcutTarget "${source}" "$RdpQuickShortcutTarget"
  Pop $0
  ${If} $0 = 1
    CreateDirectory "$SMPROGRAMS\$RdpQuickShortcutName"
    ${IfNot} ${FileExists} "$SMPROGRAMS\$RdpQuickShortcutName\$RdpQuickShortcutName.lnk"
      Rename "${source}" "$SMPROGRAMS\$RdpQuickShortcutName\$RdpQuickShortcutName.lnk"
    ${Else}
      !insertmacro IsShortcutTarget "$SMPROGRAMS\$RdpQuickShortcutName\$RdpQuickShortcutName.lnk" "$RdpQuickShortcutTarget"
      Pop $0
      ${If} $0 = 1
        Delete "${source}"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

Function .onGUIEnd
  ; The interactive finish page creates its optional desktop shortcut after POSTINSTALL.
  ${If} $RdpQuickShortcutTarget != ""
    !insertmacro RdpQuickLocalizeShortcut "$DESKTOP"
  ${EndIf}
FunctionEnd

!macro RdpQuickLockInstaller
  System::Call 'kernel32::CreateMutexW(p 0, i 1, w "Global\RdpQuickInstaller") p.r0 ?e'
  Pop $1
  ${If} $0 P= 0
  ${OrIf} $1 = 183 ; ERROR_ALREADY_EXISTS
    MessageBox MB_ICONSTOP|MB_OK "Another RdpQuick installation is in progress." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  ; Keep the handle until the installer or uninstaller exits.
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro RdpQuickLockInstaller
  StrCpy $RdpQuickCliWasOwned 0
  ${DisableX64FSRedirection}
  SetRegView 64
  ReadRegStr $RdpQuickPreviousCliOwner HKLM "${RDP_QUICK_CLI_KEY}" "InstallDir"
  IfFileExists "$SYSDIR\rdp-quick-cli.exe" 0 rdp-quick_preinstall_done
  StrCmp $RdpQuickPreviousCliOwner "$INSTDIR" 0 rdp-quick_preinstall_conflict
  IfFileExists "$INSTDIR\rdp-quick-cli.exe" 0 rdp-quick_preinstall_recover
  nsExec::ExecToStack '"$SYSDIR\fc.exe" /b "$SYSDIR\rdp-quick-cli.exe" "$INSTDIR\rdp-quick-cli.exe"'
  Pop $0
  Pop $1
  StrCmp $0 0 rdp-quick_preinstall_owned
 rdp-quick_preinstall_recover:
  IfFileExists "$INSTDIR\rdp-quick-cli.previous.exe" 0 rdp-quick_preinstall_conflict
  nsExec::ExecToStack '"$SYSDIR\fc.exe" /b "$SYSDIR\rdp-quick-cli.exe" "$INSTDIR\rdp-quick-cli.previous.exe"'
  Pop $0
  Pop $1
  StrCmp $0 0 0 rdp-quick_preinstall_conflict
  System::Call 'kernel32::MoveFileExW(w "$INSTDIR\rdp-quick-cli.previous.exe", w "$INSTDIR\rdp-quick-cli.exe", i 9) i.r0'
  StrCmp $0 0 rdp-quick_preinstall_conflict
 rdp-quick_preinstall_owned:
  Delete "$INSTDIR\rdp-quick-cli.previous.exe"
  StrCpy $RdpQuickCliWasOwned 1
rdp-quick_preinstall_done:
  SetRegView lastused
  ${EnableX64FSRedirection}
  Goto rdp-quick_preinstall_end
rdp-quick_preinstall_conflict:
  SetRegView lastused
  ${EnableX64FSRedirection}
  MessageBox MB_ICONSTOP|MB_OK "System32 rdp-quick-cli.exe is already in use by a different installation." /SD IDOK
  SetErrorLevel 1
  Abort
rdp-quick_preinstall_end:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File /oname=rdp-quick-cli.exe "${RDP_QUICK_CLI_SOURCE}"
  SetOutPath "$INSTDIR"
  ${DisableX64FSRedirection}
  SetRegView 64
  GetTempFileName $RdpQuickSystemStage "$SYSDIR"
  GetTempFileName $RdpQuickAppStage "$INSTDIR"
  ${If} $RdpQuickSystemStage == ""
  ${OrIf} $RdpQuickAppStage == ""
    Goto rdp-quick_cli_error
  ${EndIf}
  System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\rdp-quick-cli.exe", w "$RdpQuickSystemStage", i 0) i.r0'
  StrCmp $0 0 rdp-quick_cli_error
  System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\rdp-quick-cli.exe", w "$RdpQuickAppStage", i 0) i.r0'
  StrCmp $0 0 rdp-quick_cli_error
  ${If} ${FileExists} "$INSTDIR\rdp-quick-cli.exe"
    ClearErrors
    Rename "$INSTDIR\rdp-quick-cli.exe" "$INSTDIR\rdp-quick-cli.previous.exe"
    IfErrors rdp-quick_cli_error
  ${EndIf}
  ClearErrors
  Rename "$RdpQuickAppStage" "$INSTDIR\rdp-quick-cli.exe"
  IfErrors rdp-quick_restore_app_cli
  ClearErrors
  WriteRegStr HKLM "${RDP_QUICK_CLI_KEY}" "InstallDir" "$INSTDIR"
  IfErrors rdp-quick_remove_app_cli
  ; MOVEFILE_WRITE_THROUGH, with replacement only for a verified existing copy.
  IntOp $1 8 | $RdpQuickCliWasOwned
  System::Call 'kernel32::MoveFileExW(w "$RdpQuickSystemStage", w "$SYSDIR\rdp-quick-cli.exe", i r1) i.r0'
  StrCmp $0 0 rdp-quick_restore_cli_owner
  Delete "$INSTDIR\rdp-quick-cli.previous.exe"
  SetRegView lastused
  ${EnableX64FSRedirection}
  Goto rdp-quick_install_done
 rdp-quick_restore_cli_owner:
  ${If} $RdpQuickPreviousCliOwner == ""
    DeleteRegKey HKLM "${RDP_QUICK_CLI_KEY}"
  ${Else}
    WriteRegStr HKLM "${RDP_QUICK_CLI_KEY}" "InstallDir" "$RdpQuickPreviousCliOwner"
  ${EndIf}
 rdp-quick_remove_app_cli:
  Delete "$INSTDIR\rdp-quick-cli.exe"
 rdp-quick_restore_app_cli:
  Rename "$INSTDIR\rdp-quick-cli.previous.exe" "$INSTDIR\rdp-quick-cli.exe"
 rdp-quick_cli_error:
  ${If} $RdpQuickAppStage != ""
    Delete "$RdpQuickAppStage"
  ${EndIf}
  ${If} $RdpQuickSystemStage != ""
    Delete "$RdpQuickSystemStage"
  ${EndIf}
  SetRegView lastused
  ${EnableX64FSRedirection}
  MessageBox MB_ICONSTOP|MB_OK "Could not install rdp-quick-cli.exe. Close any running CLI commands and retry." /SD IDOK
  SetErrorLevel 1
  Abort
 rdp-quick_install_done:
  StrCpy $0 "en"
  ${If} $LANGUAGE = ${RDP_QUICK_CHINESE_LANGID}
    StrCpy $0 "zh"
  ${EndIf}
  ${If} ${Silent}
    ClearErrors
    FileOpen $1 "$INSTDIR\${RDP_QUICK_LANGUAGE_FILE}" r
    ${IfNot} ${Errors}
      FileRead $1 $2
      FileClose $1
      ${If} $2 == "zh"
      ${OrIf} $2 == "en"
        StrCpy $0 $2
      ${EndIf}
    ${EndIf}
  ${EndIf}
  StrCpy $RdpQuickShortcutName "rdp-quick"
  StrCpy $RdpQuickOtherShortcutName "RDP快速连接"
  ${If} $0 == "zh"
    StrCpy $RdpQuickShortcutName "RDP快速连接"
    StrCpy $RdpQuickOtherShortcutName "rdp-quick"
  ${EndIf}
  ClearErrors
  FileOpen $1 "$INSTDIR\${RDP_QUICK_LANGUAGE_FILE}" w
  IfErrors rdp-quick_language_error
  FileWrite $1 $0
  FileClose $1
  IfErrors rdp-quick_language_error
  ${IfNot} ${Silent}
    !insertmacro MUI_LANGDLL_SAVELANGUAGE
  ${EndIf}

  SetOutPath "$INSTDIR"
  StrCpy $RdpQuickShortcutTarget "$INSTDIR\${MAINBINARYNAME}.exe"
  !if "${STARTMENUFOLDER}" != ""
    !insertmacro RdpQuickLocalizeShortcut "$SMPROGRAMS\$AppStartMenuFolder"
    ${If} $AppStartMenuFolder != $RdpQuickShortcutName
      !insertmacro RdpQuickMoveStartMenuShortcut "$SMPROGRAMS\$AppStartMenuFolder\$RdpQuickShortcutName.lnk"
      RMDir "$SMPROGRAMS\$AppStartMenuFolder"
    ${EndIf}
    !insertmacro RdpQuickMoveStartMenuShortcut "$SMPROGRAMS\$RdpQuickOtherShortcutName\$RdpQuickOtherShortcutName.lnk"
    RMDir "$SMPROGRAMS\$RdpQuickOtherShortcutName"
  !endif
  !insertmacro RdpQuickLocalizeShortcut "$SMPROGRAMS"
  !insertmacro RdpQuickLocalizeShortcut "$DESKTOP"
  Goto rdp-quick_language_done
 rdp-quick_language_error:
  DetailPrint "Could not save the RdpQuick installation language."
  SetErrorLevel 1
  Abort
 rdp-quick_language_done:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro RdpQuickLockInstaller
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${DisableX64FSRedirection}
  SetRegView 64
  ReadRegStr $2 HKLM "${RDP_QUICK_CLI_KEY}" "InstallDir"
  StrCmp $2 "$INSTDIR" 0 rdp-quick_uninstall_done
  IfFileExists "$SYSDIR\rdp-quick-cli.exe" 0 rdp-quick_uninstall_owner
  IfFileExists "$INSTDIR\rdp-quick-cli.exe" 0 rdp-quick_uninstall_preserve
  nsExec::ExecToStack '"$SYSDIR\fc.exe" /b "$SYSDIR\rdp-quick-cli.exe" "$INSTDIR\rdp-quick-cli.exe"'
  Pop $0
  Pop $1
  StrCmp $0 0 rdp-quick_uninstall_delete_system rdp-quick_uninstall_preserve
rdp-quick_uninstall_delete_system:
  ClearErrors
  Delete "$SYSDIR\rdp-quick-cli.exe"
  IfErrors rdp-quick_uninstall_error
rdp-quick_uninstall_owner:
  DeleteRegKey HKLM "${RDP_QUICK_CLI_KEY}"
  Goto rdp-quick_uninstall_done
rdp-quick_uninstall_preserve:
  DeleteRegKey HKLM "${RDP_QUICK_CLI_KEY}"
  DetailPrint "System32 rdp-quick-cli.exe changed; preserving it and clearing the stale ownership record."
rdp-quick_uninstall_done:
  SetRegView lastused
  ${EnableX64FSRedirection}
  Goto rdp-quick_uninstall_cli_done
 rdp-quick_uninstall_error:
  SetRegView lastused
  ${EnableX64FSRedirection}
  MessageBox MB_ICONSTOP|MB_OK "Could not remove rdp-quick-cli.exe. Close any running CLI commands and retry." /SD IDOK
  SetErrorLevel 1
  Abort
 rdp-quick_uninstall_cli_done:
!macroend

!macro RdpQuickRemoveChineseShortcut folder
  !insertmacro IsShortcutTarget "${folder}\RDP快速连接.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $0
  ${If} $0 = 1
    !insertmacro UnpinShortcut "${folder}\RDP快速连接.lnk"
    Delete "${folder}\RDP快速连接.lnk"
  ${EndIf}
!macroend

!macro RdpQuickRemoveEnglishShortcut folder
  !insertmacro IsShortcutTarget "${folder}\rdp-quick.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $0
  ${If} $0 = 1
    !insertmacro UnpinShortcut "${folder}\rdp-quick.lnk"
    Delete "${folder}\rdp-quick.lnk"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$INSTDIR\rdp-quick-cli.exe"
  ${If} $UpdateMode <> 1
    ; Tauri can switch to the current user's shell context when removing application data.
    !insertmacro SetContext
    !if "${STARTMENUFOLDER}" != ""
      !insertmacro RdpQuickRemoveChineseShortcut "$SMPROGRAMS\$AppStartMenuFolder"
      RMDir "$SMPROGRAMS\$AppStartMenuFolder"
    !endif
    !insertmacro RdpQuickRemoveChineseShortcut "$SMPROGRAMS"
    !insertmacro RdpQuickRemoveChineseShortcut "$DESKTOP"
    !insertmacro RdpQuickRemoveChineseShortcut "$SMPROGRAMS\RDP快速连接"
    RMDir "$SMPROGRAMS\RDP快速连接"
    !insertmacro RdpQuickRemoveEnglishShortcut "$SMPROGRAMS\rdp-quick"
    RMDir "$SMPROGRAMS\rdp-quick"
    Delete "$INSTDIR\${RDP_QUICK_LANGUAGE_FILE}"
  ${EndIf}
  RMDir "$INSTDIR"
!macroend
