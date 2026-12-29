; Fixture and local application builds share path and deletion safety checks.
!ifndef TOWAVUE_SETUP_FIXTURE
  !ifndef TOWAVUE_SETUP_APPLICATION
    !error "Select an explicit fixture or local application build."
  !endif
!else
  !ifdef TOWAVUE_SETUP_APPLICATION
    !error "Fixture and application modes are mutually exclusive."
  !endif
!endif
!ifndef TRIAL_ROOT
  !error "A compiler-generated trial root is required."
!endif
Unicode true
RequestExecutionLevel user
SetCompressor /FINAL zlib
SetOverwrite off
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!ifdef TOWAVUE_SETUP_APPLICATION
!include "x64.nsh"
!include "WinVer.nsh"
!include "${TRIAL_ROOT}\payload.nsh"
!ifdef TOWAVUE_SETUP_RELEASE
!ifndef PRODUCT_VERSION
!error "Production Setup requires PRODUCT_VERSION."
!endif
Name "towavue"
OutFile "${TRIAL_ROOT}\towavue-${PRODUCT_VERSION}-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\towavue"
BrandingText "towavue"
VIProductVersion "${PRODUCT_VERSION}.0"
VIAddVersionKey /LANG=1033 "ProductName" "towavue"
VIAddVersionKey /LANG=1033 "CompanyName" "sheeta"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright (c) 2026 sheetau"
VIAddVersionKey /LANG=1033 "FileDescription" "towavue Setup"
VIAddVersionKey /LANG=1033 "FileVersion" "${PRODUCT_VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${PRODUCT_VERSION}"
!define VERSION_ARGUMENT '-ProductVersion "${PRODUCT_VERSION}"'
!define APPLICATION_LABEL "towavue"
!else
Name "towavue (local evaluation)"
OutFile "${TRIAL_ROOT}\Setup-local.exe"
InstallDir "$LOCALAPPDATA\Programs\towavue-evaluation"
BrandingText "Local evaluation - not a published release"
!define VERSION_ARGUMENT ""
!define APPLICATION_LABEL "towavue (local evaluation)"
!endif
!define MARKER_FILE "towavue-install.ini"
!define MARKER_SECTION "installation"
!define UNINSTALL_FILE "Uninstall.exe"
Var CompletionTitle
Var CompletionText
!define MUI_FINISHPAGE_TITLE "$CompletionTitle"
!define MUI_FINISHPAGE_TEXT "$CompletionText"
!define MUI_WELCOMEPAGE_TITLE "${APPLICATION_LABEL} Setup"
!ifdef TOWAVUE_SETUP_RELEASE
!define MUI_WELCOMEPAGE_TEXT "Install towavue for the current user on Windows 11 x64.$\r$\n$\r$\nChoose an empty folder or this user's registered production installation to update. Close towavue before continuing. Evaluation installations are separate.$\r$\n$\r$\nSetup installs the Microsoft Visual C++ runtime if needed, with administrator approval. Microsoft license terms apply. Licenses and matching source links are installed with the app. Setup will not restart Windows."
!else
!define MUI_WELCOMEPAGE_TEXT "This installs towavue and its adjacent media runtime, with a Start menu shortcut and uninstall entry for the current user.$\r$\n$\r$\nChoose an empty folder or this user's registered installation to update. Interrupted updates must be restored first. Close towavue and any uninstallers before continuing.$\r$\n$\r$\nSetup installs the Microsoft Visual C++ runtime if needed, with administrator approval. Microsoft license terms apply. No automatic restart or application launch follows. This is a local evaluation; source archives are supplied separately."
!endif
; Never let the Finish page request a system restart.
!define MUI_FINISHPAGE_NOREBOOTSUPPORT
!else
!ifdef TOWAVUE_SETUP_RELEASE
!error "Production mode requires an application payload."
!endif
Name "towavue Setup fixture (not the application)"
OutFile "${TRIAL_ROOT}\Setup-fixture.exe"
InstallDir "${TRIAL_ROOT}\manual-trial"
BrandingText "Local lifecycle test - no application or shared runtime"
!define MARKER_FILE "towavue-fixture.ini"
!define MARKER_SECTION "fixture"
!define OWNERSHIP_ID "towavue-nsis-lifecycle-v1"
!define UNINSTALL_FILE "Uninstall-fixture.exe"
!define MUI_WELCOMEPAGE_TITLE "towavue installer lifecycle test"
!define MUI_WELCOMEPAGE_TEXT "This installs harmless test documents only.$\r$\n$\r$\nIt does not install towavue, FFmpeg or the Visual C++ runtime, create shortcuts or change file associations.$\r$\n$\r$\nChoose an empty test folder. Existing installations cannot be updated by this fixture."
!endif
ShowInstDetails show
ShowUninstDetails show
!define MUI_ABORTWARNING
!ifdef TOWAVUE_SETUP_RELEASE
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipAutomaticUpdatePage
!endif
!insertmacro MUI_PAGE_WELCOME
!ifdef TOWAVUE_SETUP_RELEASE
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipAutomaticUpdatePage
!endif
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE CheckDirectoryPage
!insertmacro MUI_PAGE_DIRECTORY
!ifdef TOWAVUE_SETUP_RELEASE
Page custom AppLanguagePage StoreAppLanguageChoice
!endif
!insertmacro MUI_PAGE_INSTFILES
!ifdef TOWAVUE_SETUP_RELEASE
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchTowavue
!define MUI_FINISHPAGE_RUN_TEXT "Launch towavue"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipAutomaticUpdatePage
!define MUI_PAGE_CUSTOMFUNCTION_SHOW ShowProductionFinish
!endif
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var PathError
Var DirectoryOccupied
Var OperationHandle
!ifdef TOWAVUE_SETUP_APPLICATION
Var PrerequisiteResult
Var RegistrationMode
Var RegistrationResult
Var UpdateMode
Var UpdateResult
Var UpdateDestination
Var AutomaticUpdate
!ifdef TOWAVUE_SETUP_RELEASE
Var StagedUpdate
!endif
!endif

!ifdef TOWAVUE_SETUP_RELEASE
!include "nsDialogs.nsh"
Var LanguageList
Var AppLanguage

; The application preference is independent of Setup's English UI.
Function AppLanguagePage
  ${If} $AutomaticUpdate == 1
  ${OrIf} $UpdateMode != ""
  ${OrIf} ${Silent}
    Abort
  ${EndIf}
  IfFileExists "$APPDATA\towavue\language.conf" 0 +2
    Abort
  !insertmacro MUI_HEADER_TEXT "App language" "Choose the language for towavue."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 20u "Setup stays in English. You can change the app language later in View > Language."
  Pop $0
  ${NSD_CreateDropList} 0 24u 100% 85u ""
  Pop $LanguageList
  ${NSD_CB_AddString} $LanguageList "English"
  ${NSD_CB_AddString} $LanguageList "${U+65E5}${U+672C}${U+8A9E}"
  ${NSD_CB_AddString} $LanguageList "${U+420}${U+443}${U+441}${U+441}${U+43A}${U+438}${U+439}"
  ${NSD_CB_AddString} $LanguageList "Espa${U+F1}ol"
  ${If} $AppLanguage == ""
    System::Call 'kernel32::GetUserDefaultUILanguage() i .r0'
    IntOp $0 $0 & 0x3ff
    StrCpy $AppLanguage "en"
    ${If} $0 == 17
      StrCpy $AppLanguage "ja"
    ${ElseIf} $0 == 25
      StrCpy $AppLanguage "ru"
    ${ElseIf} $0 == 10
      StrCpy $AppLanguage "es"
    ${EndIf}
  ${EndIf}
  ${If} $AppLanguage == "ja"
    ${NSD_CB_SelectString} $LanguageList "${U+65E5}${U+672C}${U+8A9E}"
  ${ElseIf} $AppLanguage == "ru"
    ${NSD_CB_SelectString} $LanguageList "${U+420}${U+443}${U+441}${U+441}${U+43A}${U+438}${U+439}"
  ${ElseIf} $AppLanguage == "es"
    ${NSD_CB_SelectString} $LanguageList "Espa${U+F1}ol"
  ${Else}
    ${NSD_CB_SelectString} $LanguageList "English"
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function StoreAppLanguageChoice
  ${NSD_GetText} $LanguageList $0
  StrCpy $AppLanguage "en"
  ${If} $0 == "${U+65E5}${U+672C}${U+8A9E}"
    StrCpy $AppLanguage "ja"
  ${ElseIf} $0 == "${U+420}${U+443}${U+441}${U+441}${U+43A}${U+438}${U+439}"
    StrCpy $AppLanguage "ru"
  ${ElseIf} $0 == "Espa${U+F1}ol"
    StrCpy $AppLanguage "es"
  ${EndIf}
FunctionEnd

Function SeedAppLanguage
  ${If} $AppLanguage == ""
  ${OrIf} $AutomaticUpdate == 1
  ${OrIf} $UpdateMode != ""
    Return
  ${EndIf}
  IfFileExists "$APPDATA\towavue\language.conf" language_done
  ClearErrors
  CreateDirectory "$APPDATA\towavue"
  IfErrors language_failed
  GetTempFileName $0 "$APPDATA\towavue"
  IfErrors language_failed
  FileOpen $1 "$0" w
  IfErrors language_cleanup
  ; The header and all four codes are ASCII, hence also UTF-8.
  FileWrite $1 "towavue language v1$\r$\n$AppLanguage$\r$\n"
  FileClose $1
  IfErrors language_cleanup
  ; Publish without replacing a preference created while the wizard was open.
  System::Call 'kernel32::MoveFileW(w r0, w "$APPDATA\towavue\language.conf") i .r2'
  ${If} $2 != 0
    Return
  ${EndIf}
  language_cleanup:
    Delete "$0"
    IfFileExists "$APPDATA\towavue\language.conf" language_done
  language_failed:
    DetailPrint "Could not save the initial app language. Choose View > Language in towavue."
    ClearErrors
  language_done:
FunctionEnd

Function SkipAutomaticUpdatePage
  ${If} $AutomaticUpdate == 1
    Abort
  ${EndIf}
FunctionEnd

Function ShowProductionFinish
  ${If} $PrerequisiteResult == 3010
  ${OrIf} $UpdateMode == "Rollback"
    SendMessage $mui.FinishPage.Run ${BM_SETCHECK} ${BST_UNCHECKED} 0
    ShowWindow $mui.FinishPage.Run ${SW_HIDE}
  ${EndIf}
FunctionEnd

Function LaunchTowavue
  ; The updater owns restart after silent Setup. Never launch on recovery or
  ; before a prerequisite-requested restart, even if called without the page.
  ${If} ${Silent}
  ${OrIf} $AutomaticUpdate == 1
  ${OrIf} $PrerequisiteResult == 3010
  ${OrIf} $UpdateMode == "Rollback"
    Return
  ${EndIf}
  SetOutPath "$INSTDIR"
  ClearErrors
  Exec '"$INSTDIR\towavue.exe"'
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONEXCLAMATION "towavue could not be started. Open it from the Start menu."
  ${EndIf}
FunctionEnd
!endif

; Both paths use the same checks. Inspect all existing ancestors, not only the leaf.
; This is a safety guard, not protection against concurrent hostile filesystem changes.
!macro CheckPath Prefix
Function ${Prefix}CheckPath
  StrCpy $PathError ""
  StrCpy $0 $INSTDIR 2
  ${If} $0 == "\\"
    StrCpy $PathError "Choose a local drive, not a network or device path."
    Return
  ${EndIf}
  ; NSIS strips the trailing separator when assigning a drive root to $INSTDIR.
  ; Reject C: and drive-relative paths before Windows resolves them against cwd.
  ${GetRoot} "$INSTDIR" $0
  StrCpy $1 $INSTDIR 3
  ${If} $0 == ""
  ${OrIf} $INSTDIR == $0
  ${OrIf} $1 != "$0\"
    StrCpy $PathError "Choose an absolute dedicated folder, not a drive root or relative path."
    Return
  ${EndIf}
  ; NSIS GetFullPathName can return empty for a not-yet-created directory.
  StrCpy $0 $INSTDIR
  System::Call 'kernel32::GetFullPathNameW(w r0, i ${NSIS_MAX_STRLEN}, w .r1, p 0) i .r2'
  ${If} $2 <= 0
  ${OrIf} $2 >= ${NSIS_MAX_STRLEN}
    StrCpy $PathError "The installation path cannot be resolved."
    Return
  ${EndIf}
  StrCpy $INSTDIR $1
  ${GetRoot} "$INSTDIR" $0
  ${If} $INSTDIR == $0
  ${OrIf} $INSTDIR == "$0\"
  ${OrIf} $0 == ""
    StrCpy $PathError "Choose a dedicated folder, not a drive root."
    Return
  ${EndIf}
  StrCpy $0 $INSTDIR 1 -1
  ${If} $0 == "\"
    StrCpy $INSTDIR $INSTDIR -1
  ${EndIf}
  StrCpy $0 $INSTDIR
  loop_${Prefix}:
    System::Call 'kernel32::GetFileAttributesW(w r0) i .r1'
    ${If} $1 != -1
      IntOp $2 $1 & 0x400
      ${If} $2 != 0
        StrCpy $PathError "The installation path must not contain a reparse point."
        Return
      ${EndIf}
      IntOp $2 $1 & 0x10
      ${If} $2 == 0
        StrCpy $PathError "The installation path contains a file instead of a folder."
        Return
      ${EndIf}
    ${EndIf}
    ${GetParent} "$0" $1
    ${If} $1 == ""
    ${OrIf} $1 == $0
      Return
    ${EndIf}
    StrCpy $0 $1
    Goto loop_${Prefix}
FunctionEnd
!macroend
!insertmacro CheckPath ""
!insertmacro CheckPath "un."

!macro OperationFunctions Prefix
Function ${Prefix}AcquireOperation
  InitPluginsDir
  ClearErrors
  SetOutPath "$PLUGINSDIR"
  File "${TRIAL_ROOT}\operation-lock.ps1"
  ${If} ${Errors}
    SetErrorLevel 4
    Abort "Could not prepare installation coordination. No application files were changed."
  ${EndIf}
  ; Helpers use Windows PowerShell, even when Setup was launched from PowerShell
  ; 7. Let that child initialize its own modules; only this process is changed.
  System::Call 'kernel32::SetEnvironmentVariableW(w "PSModulePath", p 0)'
!ifdef TOWAVUE_SETUP_FIXTURE
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\operation-lock.ps1" -EmitName -RegistrySubKey "towavue-setup-fixture-v1"'
!else
!ifdef TOWAVUE_SETUP_RELEASE
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\operation-lock.ps1" -EmitName -RegistrySubKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\towavue"'
!else
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\operation-lock.ps1" -EmitName'
!endif
!endif
  Pop $1
  Pop $0
  ${If} $1 != 0
  ${OrIf} $0 == ""
    SetErrorLevel 4
    Abort "Could not resolve installation coordination. No application files were changed."
  ${EndIf}
  ; Object existence is the lease. Do not acquire thread ownership: the section
  ; worker and GUI cleanup may run on different threads. Never inherit the handle.
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w r0) p .r1 ?e'
  Pop $2
  ${If} $1 == 0
    SetErrorLevel 4
    Abort "Could not acquire installation coordination. No application files were changed."
  ${EndIf}
  ${If} $2 == 183
    System::Call 'kernel32::CloseHandle(p r1)'
    SetErrorLevel 4
    Abort "Another installation, update or removal is active. Close it and retry. No application files were changed."
  ${EndIf}
  StrCpy $OperationHandle $1
FunctionEnd

Function ${Prefix}ReleaseOperation
  ${If} $OperationHandle != ""
  ${AndIf} $OperationHandle != 0
    System::Call 'kernel32::CloseHandle(p $OperationHandle)'
    StrCpy $OperationHandle ""
  ${EndIf}
FunctionEnd

!macroend
!insertmacro OperationFunctions ""
!insertmacro OperationFunctions "un."

; Abort/cancel also release; silent process exit closes any remaining handle.
Function .onGUIEnd
  Call ReleaseOperation
FunctionEnd
Function un.onGUIEnd
  Call un.ReleaseOperation
FunctionEnd

Function CheckEmptyDirectory
  StrCpy $DirectoryOccupied 0
  Call CheckPath
  ${If} $PathError != ""
    Return
  ${EndIf}
!ifdef TOWAVUE_SETUP_APPLICATION
  StrLen $0 $INSTDIR
  IntOp $0 $0 + ${PAYLOAD_MAX_PATH}
  ${If} $0 >= 260
    StrCpy $PathError "Choose a shorter folder path so all installed files fit Windows path limits."
    Return
  ${EndIf}
!endif
  FindFirst $0 $1 "$INSTDIR\*"
  loop_empty:
    ${If} $1 == ""
      Goto done_empty
    ${EndIf}
    ${If} $1 != "."
    ${AndIf} $1 != ".."
      StrCpy $DirectoryOccupied 1
!ifdef TOWAVUE_SETUP_APPLICATION
      StrCpy $PathError "Choose an empty dedicated folder or this user's registered towavue installation. Other occupied folders cannot be updated."
!else
      StrCpy $PathError "Choose an empty folder. This Setup cannot overwrite or update an existing installation."
!endif
      Goto done_empty
    ${EndIf}
    FindNext $0 $1
    Goto loop_empty
  done_empty:
  FindClose $0
FunctionEnd

Function CheckDirectoryPage
  Call CheckDestination
  ${If} $PathError != ""
    MessageBox MB_OK|MB_ICONEXCLAMATION "$PathError"
    Abort
  ${EndIf}
FunctionEnd

Function .onInit
!ifdef TOWAVUE_SETUP_APPLICATION
  StrCpy $AutomaticUpdate 0
!endif
!ifdef TOWAVUE_SETUP_APPLICATION
  StrCpy $CompletionTitle "Installation completed"
!ifdef TOWAVUE_SETUP_RELEASE
  StrCpy $CompletionText "towavue is installed.$\r$\n$\r$\nClick Finish to close Setup."
!else
  StrCpy $CompletionText "${APPLICATION_LABEL} is installed.$\r$\n$\r$\nNo application was launched. Click Finish to close Setup."
!endif
!endif
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/CHECKONLY" $1
  ${IfNot} ${Errors}
    ; Read-only probe for paths that must never be used by a destructive test.
    ; NSIS may replace an invalid /D path with InstallDir before .onInit.
    ${GetOptions} $0 "/CHECKPATH=" $INSTDIR
    ${If} ${Errors}
      SetErrorLevel 2
      Quit
    ${EndIf}
    Call CheckEmptyDirectory
    ${If} $PathError == ""
      SetErrorLevel 0
    ${Else}
      SetErrorLevel 2
    ${EndIf}
    Quit
  ${EndIf}
  ; Preserve an explicit destination even when NSIS's initial validation rejects it.
  ; Otherwise silent installation can unexpectedly use the default directory.
  System::Call 'kernel32::GetCommandLineW() w .r0'
  ClearErrors
  ${GetOptions} $0 "/D=" $1
  ${IfNot} ${Errors}
    StrCpy $INSTDIR $1
  ${EndIf}
!ifdef TOWAVUE_SETUP_APPLICATION
!ifdef TOWAVUE_SETUP_RELEASE
  ${If} ${Silent}
    ClearErrors
    ${GetOptions} $0 "/TOWAVUEUPDATE=" $1
    ${If} ${Errors}
      SetErrorLevel 2
      Quit
    ${ElseIf} $1 == "2"
      StrCpy $StagedUpdate 1
    ${ElseIf} $1 != "1"
      SetErrorLevel 2
      Quit
    ${EndIf}
    StrCpy $AutomaticUpdate 1
    ClearErrors
    ${GetOptions} $0 "/TOWAVUEPROGRESS=" $1
    ${IfNot} ${Errors}
    ${AndIf} $1 == "1"
      ; Unattended safety rules still apply while the native progress page is
      ; visible. Welcome/directory/Finish are excluded; required elevation remains interactive.
      SetSilent normal
    ${EndIf}
  ${EndIf}
!else
  ${If} ${Silent}
    SetErrorLevel 2
    Quit
  ${EndIf}
!endif
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_OK|MB_ICONSTOP "Native Windows 11 x64 is required." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  GetWinVer $0 Build
  ${If} $0 < 22000
  ${OrIf} ${IsServerOS}
    MessageBox MB_OK|MB_ICONSTOP "Windows 11 is required." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
!endif
FunctionEnd

!ifdef TOWAVUE_SETUP_APPLICATION
Function PrepareUpdateHelpers
  InitPluginsDir
  ClearErrors
  SetOutPath "$PLUGINSDIR\update\scripts"
  File "${TRIAL_ROOT}\update\scripts\get-setup-update-plan.ps1"
  File "${TRIAL_ROOT}\update\scripts\setup-update-paths.ps1"
  File "${TRIAL_ROOT}\update\scripts\setup-update-native.cs"
  File "${TRIAL_ROOT}\update\scripts\setup-update-registration.ps1"
  File "${TRIAL_ROOT}\update\scripts\setup-update-transaction.ps1"
  File "${TRIAL_ROOT}\update\scripts\setup-registered-update.ps1"
  SetOutPath "$PLUGINSDIR\update\packaging\windows"
  File "${TRIAL_ROOT}\update\packaging\windows\registration-state.ps1"
  File "${TRIAL_ROOT}\update\packaging\windows\operation-lock.ps1"
  File "${TRIAL_ROOT}\update\packaging\windows\update.ps1"
  ${If} ${Errors}
    SetErrorLevel 5
    Abort "Could not extract update tools. No application files were changed."
  ${EndIf}
FunctionEnd

Function CallUpdate
  ; NSIS's native System.dll lives at $PLUGINSDIR. Do not let it shadow the
  ; framework reference when Windows PowerShell compiles the native bridge.
  SetOutPath "$PLUGINSDIR\update\scripts"
  System::Call 'kernel32::SetEnvironmentVariableW(w "PSModulePath", p 0)'
  StrCpy $1 $UpdateMode
!ifdef TOWAVUE_SETUP_RELEASE
  ${If} $StagedUpdate == 1
  ${AndIf} $UpdateMode == "Apply"
    StrCpy $1 "Stage"
  ${EndIf}
!endif
  StrCpy $0 '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\update\packaging\windows\update.ps1" -Mode $1 -InstallDirectory "$INSTDIR" -IncomingPayloadDirectory "$PLUGINSDIR\update\payload" -IncomingOwnershipId "${OWNERSHIP_ID}" -NewUninstaller "$PLUGINSDIR\update\New-Uninstall.exe" ${VERSION_ARGUMENT}'
  ${If} $UpdateMode == "Inspect"
    nsExec::ExecToStack $0
    Pop $UpdateResult
    Pop $0
  ${Else}
    ; Stream phase messages while the child runs; do not truncate to stack size.
    nsExec::ExecToLog $0
    Pop $UpdateResult
  ${EndIf}
FunctionEnd

Function UpdateInstallation
  ${IfNot} ${Silent}
  ${AndIf} $AutomaticUpdate != 1
    ${If} $UpdateMode == "Rollback"
      MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Restore the previous installation using its retained update record? Close towavue and all uninstallers first. After recovery, run Setup again to retry the update." IDOK update_confirmed
    ${Else}
      MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Update the registered installation in this folder? Close towavue and all uninstallers first. Modified owned files will stop the update; unrelated files are preserved." IDOK update_confirmed
    ${EndIf}
    SetErrorLevel 2
    Abort "Update or recovery cancelled. No application files were changed."
  ${EndIf}
  update_confirmed:
  ${If} $UpdateMode == "Apply"
    Call CheckPrerequisite
    DetailPrint "Staging the update before changing installed files..."
    StrCpy $UpdateDestination $INSTDIR
    StrCpy $INSTDIR "$PLUGINSDIR\update\payload"
    ClearErrors
    !insertmacro InstallApplicationFiles
    StrCpy $INSTDIR $UpdateDestination
    WriteUninstaller "$PLUGINSDIR\update\New-Uninstall.exe"
    ${If} ${Errors}
      SetErrorLevel 5
      Abort "Could not stage the update. No application files were changed."
    ${EndIf}
  ${EndIf}
  ; No installed state has changed. The child acquires the ordinary lease and
  ; revalidates everything. An active competitor causes safe refusal; a completed
  ; operation is checked as current state, not as the parent's earlier snapshot.
  Call ReleaseOperation
  DetailPrint "Verifying files and performing $UpdateMode. Keep Setup open; recovery data will be retained."
  Call CallUpdate
  ${If} $UpdateResult != 0
    SetErrorLevel 5
    DetailPrint "Keep the installation folder and recovery files."
    DetailPrint "Close programs using these files."
    DetailPrint "Click Cancel to close Setup, then run Setup again."
    DetailPrint "Restore a pending update before trying a new update."
    Abort "Update or recovery stopped. See the steps below."
  ${EndIf}
  ${If} $UpdateMode == "Rollback"
    DetailPrint "Previous installation restored. Run Setup again to retry the update."
    StrCpy $CompletionTitle "Previous version restored"
    StrCpy $CompletionText "The previous installation has been restored. The new version has not been installed.$\r$\n$\r$\nClick Finish, then run Setup again to retry the update.$\r$\n$\r$\nRecovery files are retained beside the installation folder. No application was launched."
  ${Else}
    StrCpy $CompletionTitle "Update completed"
!ifdef TOWAVUE_SETUP_RELEASE
    StrCpy $CompletionText "towavue has been updated.$\r$\n$\r$\nRecovery files are retained beside the installation folder. Click Finish to close Setup."
!else
    StrCpy $CompletionText "${APPLICATION_LABEL} has been updated.$\r$\n$\r$\nRecovery files are retained beside the installation folder. No application was launched. Click Finish to close Setup."
!endif
  ${EndIf}
  SetErrorLevel 0
  ${If} $PrerequisiteResult == 3010
    StrCpy $CompletionText "$CompletionText$\r$\n$\r$\nWindows reports that a restart is required. Restart manually when convenient; Setup will not restart this PC."
    SetErrorLevel 3010
  ${EndIf}
FunctionEnd

!macro RegistrationFunction Prefix
Function ${Prefix}Registration
  InitPluginsDir
  ClearErrors
  SetOutPath "$PLUGINSDIR\registration"
  File "${TRIAL_ROOT}\registration\registration.ps1"
  File "${TRIAL_ROOT}\registration\registration-state.ps1"
  File "${TRIAL_ROOT}\registration\UnicodeShellLink.cs"
  ${If} ${Errors}
    StrCpy $RegistrationResult 20
    Return
  ${EndIf}
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -STA -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\registration\registration.ps1" -Mode $RegistrationMode -InstallDirectory "$INSTDIR" -OwnershipId "${OWNERSHIP_ID}" -SizeKiB ${PAYLOAD_SIZE_KIB} ${VERSION_ARGUMENT}'
  Pop $RegistrationResult
  Pop $0
  DetailPrint "$0"
FunctionEnd
!macroend
!insertmacro RegistrationFunction ""
!insertmacro RegistrationFunction "un."

Function CheckPrerequisite
  InitPluginsDir
  ClearErrors
  SetOutPath "$PLUGINSDIR\scripts"
  File "${TRIAL_ROOT}\prerequisite\scripts\prerequisite.ps1"
  File "${TRIAL_ROOT}\prerequisite\scripts\get-vc-redist-status.ps1"
  File "${TRIAL_ROOT}\prerequisite\scripts\vc-redist-state.ps1"
  SetOutPath "$PLUGINSDIR\docs"
  File "${TRIAL_ROOT}\prerequisite\docs\vc-redist-inputs.json"
  SetOutPath "$PLUGINSDIR"
  File "${TRIAL_ROOT}\prerequisite\vc_redist.x64.exe"
  ${If} ${Errors}
    SetErrorLevel 3
    Abort "Could not extract the prerequisite checker. No application files were installed."
  ${EndIf}
  ; Absolute Windows PowerShell path; process policy only. The reader uses Registry64
  ; even under the 32-bit NSIS process. No host policy or shared runtime is removed.
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\scripts\prerequisite.ps1" -Mode Inspect -PackagePath "$PLUGINSDIR\vc_redist.x64.exe"'
  Pop $PrerequisiteResult
  Pop $0
  DetailPrint "$0"
  ${If} $PrerequisiteResult == 10
!ifdef TOWAVUE_SETUP_RELEASE
    ; Only the ordinary post-exit run may install a shared prerequisite.
    ${If} $StagedUpdate == 1
      SetErrorLevel 10
      Quit
    ${EndIf}
!endif
    DetailPrint "Installing the Microsoft Visual C++ runtime. Approve Windows administrator access if prompted, then wait for Setup to continue."
    nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\scripts\prerequisite.ps1" -Mode Install -PackagePath "$PLUGINSDIR\vc_redist.x64.exe"'
    Pop $PrerequisiteResult
    Pop $0
    DetailPrint "$0"
  ${EndIf}
  ${If} $PrerequisiteResult == 3010
    DetailPrint "The prerequisite requests a restart. Restart manually before launching towavue. Setup will not restart Windows."
  ${ElseIf} $PrerequisiteResult != 0
    SetErrorLevel 3
    Abort "Prerequisite did not pass (checker result $PrerequisiteResult). See the details. No application files were installed."
  ${EndIf}
FunctionEnd
!endif

Function CheckDestination
  Call CheckEmptyDirectory
!ifdef TOWAVUE_SETUP_APPLICATION
  StrCpy $UpdateMode ""
  ${If} $PathError != ""
  ${AndIf} $DirectoryOccupied == 0
    Return
  ${EndIf}
  Call PrepareUpdateHelpers
  StrCpy $UpdateMode "Inspect"
  Call CallUpdate
  ${If} $UpdateResult == 10
    StrCpy $UpdateMode "Apply"
    StrCpy $PathError ""
  ${ElseIf} $UpdateResult == 11
    StrCpy $UpdateMode "Rollback"
    StrCpy $PathError ""
  ${Else}
    StrCpy $UpdateMode ""
  ${EndIf}
!endif
FunctionEnd

Section "Files"
  ; Repeat after the page so silent mode and late directory changes cannot bypass it.
  Call CheckDestination
!ifdef TOWAVUE_SETUP_RELEASE
  ${If} $AutomaticUpdate == 1
  ${AndIf} $UpdateMode != "Apply"
    SetErrorLevel 2
    Abort "Automatic updates require an existing production installation with no pending recovery. Run Setup interactively."
  ${EndIf}
!endif
  ${If} $PathError != ""
    DetailPrint "$PathError"
    SetErrorLevel 2
    Abort "$PathError"
  ${EndIf}
  Call AcquireOperation
!ifdef TOWAVUE_SETUP_APPLICATION
  ${If} $UpdateMode != ""
    Call UpdateInstallation
    Goto files_complete
  ${EndIf}
  StrCpy $RegistrationMode "Inspect"
  Call Registration
  ${If} $RegistrationResult != 0
    SetErrorLevel 3
    Abort "Application registration is unavailable. No application files were installed. See details."
  ${EndIf}
  Call CheckPrerequisite
  ; Prerequisite installation may take time. Recheck before target writes.
  Call CheckEmptyDirectory
  ${If} $PathError != ""
    SetErrorLevel 2
    Abort "$PathError"
  ${EndIf}
!endif
  ClearErrors
!ifdef TOWAVUE_SETUP_APPLICATION
  !insertmacro InstallApplicationFiles
!else
  SetOutPath "$INSTDIR"
  File "${TRIAL_ROOT}\payload\fixture.txt"
  SetOutPath "$INSTDIR\licenses"
  File "${TRIAL_ROOT}\payload\licenses\START-HERE.html"
  File "${TRIAL_ROOT}\payload\licenses\NSIS-COPYING.txt"
!endif
  WriteUninstaller "$INSTDIR\${UNINSTALL_FILE}"
  ${If} ${Errors}
    SetErrorLevel 3
    Abort "The installation is incomplete. No completion marker was written. Retain the folder for inspection."
  ${EndIf}
  ; After payload, before registration: a failed registration can still be uninstalled.
  ; Absence or mismatch prevents the uninstaller from deleting anything.
  ; A new Windows INI otherwise uses the ANSI code page and loses Japanese paths.
  FileOpen $0 "$INSTDIR\${MARKER_FILE}" w
  FileWriteUTF16LE /BOM $0 ""
  FileClose $0
  WriteINIStr "$INSTDIR\${MARKER_FILE}" "${MARKER_SECTION}" "id" "${OWNERSHIP_ID}"
  WriteINIStr "$INSTDIR\${MARKER_FILE}" "${MARKER_SECTION}" "directory" "$INSTDIR"
  ${If} ${Errors}
    SetErrorLevel 3
    Abort "Could not record the installation directory. Retain the folder for inspection."
  ${EndIf}
  SetErrorLevel 0
!ifdef TOWAVUE_SETUP_APPLICATION
  StrCpy $RegistrationMode "Install"
  Call Registration
  ${If} $RegistrationResult != 0
    SetErrorLevel 3
    Abort "Files were installed but registration failed. See details; retain the folder or use its Uninstall.exe."
  ${EndIf}
!ifdef TOWAVUE_SETUP_RELEASE
  Call SeedAppLanguage
!endif
  ${If} $PrerequisiteResult == 3010
    StrCpy $CompletionText "$CompletionText$\r$\n$\r$\nWindows reports that a restart is required. Restart manually when convenient; Setup will not restart this PC."
    SetErrorLevel 3010
  ${EndIf}
!endif
!ifdef TOWAVUE_SETUP_APPLICATION
  files_complete:
!endif
  Call ReleaseOperation
SectionEnd

Section "Uninstall"
  Call un.CheckPath
  ${If} $PathError != ""
    SetErrorLevel 2
    Abort "$PathError"
  ${EndIf}
  Call un.AcquireOperation
  ; Check every owned directory before any deletion.
  StrCpy $3 $INSTDIR
!ifdef TOWAVUE_SETUP_APPLICATION
  !insertmacro CheckApplicationDirectories
!else
  StrCpy $INSTDIR "$INSTDIR\licenses"
  Call un.CheckPath
!endif
  StrCpy $INSTDIR $3
  ReadINIStr $0 "$INSTDIR\${MARKER_FILE}" "${MARKER_SECTION}" "id"
  ReadINIStr $1 "$INSTDIR\${MARKER_FILE}" "${MARKER_SECTION}" "directory"
  ${If} $PathError != ""
  ${OrIf} $0 != "${OWNERSHIP_ID}"
  ${OrIf} $1 != $INSTDIR
    SetErrorLevel 2
    Abort "The ownership marker or directory is invalid. No files were removed."
  ${EndIf}
!ifdef TOWAVUE_SETUP_APPLICATION
  StrCpy $RegistrationMode "VerifyRemoval"
  Call un.Registration
  ${If} $RegistrationResult != 0
    SetErrorLevel 3
    Abort "Registration ownership could not be verified. No application files were removed. See details."
  ${EndIf}
!endif
  ClearErrors
!ifdef TOWAVUE_SETUP_APPLICATION
  !insertmacro RemoveApplicationFiles
!else
  Delete "$INSTDIR\fixture.txt"
  Delete "$INSTDIR\licenses\START-HERE.html"
  Delete "$INSTDIR\licenses\NSIS-COPYING.txt"
!endif
  ${If} ${Errors}
    SetErrorLevel 3
    Abort "Some files could not be removed. Close users of those files and retry; no reboot is scheduled."
  ${EndIf}
!ifdef TOWAVUE_SETUP_APPLICATION
  StrCpy $RegistrationMode "Remove"
  Call un.Registration
  ${If} $RegistrationResult != 0
    SetErrorLevel 3
    Abort "Some application registration could not be removed. Retain the uninstaller and marker to retry; see details."
  ${EndIf}
!endif
  Delete "$INSTDIR\${UNINSTALL_FILE}"
  ${If} ${Errors}
    SetErrorLevel 3
    Abort "The uninstaller could not be removed. Retain the ownership marker and retry."
  ${EndIf}
  Delete "$INSTDIR\${MARKER_FILE}"
  ${If} ${Errors}
    SetErrorLevel 3
    Abort "The files were removed, but the ownership record could not be deleted. No reboot is scheduled."
  ${EndIf}
  ; Empty-only removal preserves extra user files, even below licenses.
  SetOutPath "$TEMP"
!ifdef TOWAVUE_SETUP_APPLICATION
  !insertmacro RemoveApplicationDirectories
!else
  RMDir "$INSTDIR\licenses"
!endif
  RMDir "$INSTDIR"
  SetErrorLevel 0
  Call un.ReleaseOperation
SectionEnd
