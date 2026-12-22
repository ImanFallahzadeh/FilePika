Unicode true
AllowSkipFiles off
RequestExecutionLevel user
!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

Name "FilePika"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\FilePika"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\FilePika"
!define MUI_ICON "..\..\crates\filepika\assets\filepika.ico"
!define MUI_UNICON "${MUI_ICON}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "FilePika"
VIAddVersionKey "FileDescription" "FilePika Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "FilePika contributors"

Var DesktopBox
Var StartBox
Var DefaultHandler
Var Menu
Var Mode
Var WantDesktop
Var WantStart

Page custom Options SaveOptions
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\filepika.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "FilePika requires 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  StrCpy $WantStart ${BST_CHECKED}
FunctionEnd

Function Options
  !insertmacro MUI_HEADER_TEXT "Install FilePika for your account" "Close FilePika before installing or updating."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateCheckbox} 0 0 100% 12u "Create a Start menu shortcut"
  Pop $StartBox
  ${NSD_Check} $StartBox
  ${NSD_CreateCheckbox} 0 16u 100% 12u "Create a desktop shortcut"
  Pop $DesktopBox
  ${NSD_CreateGroupBox} 0 37u 100% 73u "Windows integration"
  Pop $0
  ${NSD_CreateRadioButton} 8u 51u 94% 13u "Keep my current settings"
  Pop $0
  ${NSD_Check} $0
  ${NSD_CreateRadioButton} 8u 69u 94% 13u "Add Open in FilePika to the right-click menu only"
  Pop $Menu
  ${NSD_CreateRadioButton} 8u 87u 94% 13u "Make FilePika the default for folders and drives and add the menu"
  Pop $DefaultHandler
  ${NSD_CreateLabel} 0 117u 100% 24u "Change this later in Settings > Windows. Explorer still handles Win+E and system folders."
  Pop $0
  nsDialogs::Show
FunctionEnd

Function SaveOptions
  ${NSD_GetState} $DesktopBox $WantDesktop
  ${NSD_GetState} $StartBox $WantStart
  ${NSD_GetState} $Menu $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Mode "--shell-menu"
  ${EndIf}
  ${NSD_GetState} $DefaultHandler $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Mode "--shell-default"
  ${EndIf}
FunctionEnd

Section
  SetRegView 64
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\FilePika"
  SetOutPath "$INSTDIR"
  File /oname=filepika.exe "${BINARY}"
  ClearErrors
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "FilePika"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\filepika.exe"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${If} ${Errors}
    Abort "Could not register the FilePika uninstaller."
  ${EndIf}
  ${If} $WantDesktop == ${BST_CHECKED}
    CreateShortcut "$DESKTOP\FilePika.lnk" "$INSTDIR\filepika.exe"
    WriteRegDWORD HKCU "${KEY}" "Desktop" 1
  ${EndIf}
  ${If} $WantStart == ${BST_CHECKED}
    CreateShortcut "$SMPROGRAMS\FilePika.lnk" "$INSTDIR\filepika.exe"
    WriteRegDWORD HKCU "${KEY}" "Start" 1
  ${EndIf}
  ${If} $Mode != ""
    StrCpy $0 1
    ExecWait '"$INSTDIR\filepika.exe" $Mode' $0
    ${If} $0 != 0
      MessageBox MB_OK|MB_ICONEXCLAMATION "Installed FilePika, but Windows integration failed. Try Settings > Windows." /SD IDOK
      SetErrorLevel 1
    ${EndIf}
  ${EndIf}
SectionEnd

Section "Uninstall"
  SetRegView 64
  ${If} $INSTDIR != "$LOCALAPPDATA\Programs\FilePika"
    Abort "Run the installed uninstaller from the FilePika directory."
  ${EndIf}
  StrCpy $0 1
  ExecWait '"$INSTDIR\filepika.exe" --shell-remove' $0
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONSTOP "Could not restore Windows integration. Repair FilePika by reinstalling it, then try again." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  ClearErrors
  Delete "$INSTDIR\filepika.exe"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONSTOP "Close FilePika and try again." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  ReadRegDWORD $0 HKCU "${KEY}" "Desktop"
  ${If} $0 == 1
    Delete "$DESKTOP\FilePika.lnk"
  ${EndIf}
  ReadRegDWORD $0 HKCU "${KEY}" "Start"
  ${If} $0 == 1
    Delete "$SMPROGRAMS\FilePika.lnk"
  ${EndIf}
  DeleteRegKey HKCU "${KEY}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
