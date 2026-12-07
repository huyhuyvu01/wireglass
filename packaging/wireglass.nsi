Unicode true
Name "Wireglass ${VERSION}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Wireglass"
RequestExecutionLevel user
SetCompressor /SOLID lzma

Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "Wireglass"
  SetOutPath "$INSTDIR"
  RMDir /r "$INSTDIR\python-packages"
  RMDir /r "$INSTDIR\python"
  RMDir /r "$INSTDIR\rust-notices"
  File /r "${STAGE}\*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Wireglass.lnk" "$INSTDIR\wireglass.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wireglass" "DisplayName" "Wireglass"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wireglass" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wireglass" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Wireglass.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wireglass"
  Delete "$INSTDIR\wireglass.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\requirements.txt"
  Delete "$INSTDIR\SOURCES.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir /r "$INSTDIR\sidecar"
  RMDir /r "$INSTDIR\fixtures"
  RMDir /r "$INSTDIR\python-packages"
  RMDir /r "$INSTDIR\python"
  RMDir /r "$INSTDIR\rust-notices"
  RMDir "$INSTDIR"
SectionEnd
