; agent-plugins.exe is the headless CLI that ships beside the desktop app
; (agent-plugins-app.exe). Claude Desktop and other AI apps start it by
; absolute path for `mcp-bridge`, so it lives in the install folder itself.
; The bundled uv and uvx live in tools\, which the CLI and the app put on the
; user PATH.

; The app puts its folders on the user PATH. Take them off while the CLI is
; still here to do it, unless an update is replacing this copy. Should the
; uninstall stop short, the app puts them back the next time it starts.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\agent-plugins.exe" remove-from-path'
  ${EndIf}
!macroend

; The uninstaller removes only the files it knows, then the folder if empty.
!macro NSIS_HOOK_POSTUNINSTALL
  RMDir "$INSTDIR\tools"
  RMDir "$INSTDIR"
!macroend
