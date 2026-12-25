# Windows invariants

- The installer must work offline on a supported clean Windows installation. `YapUI.exe` is native Rust/Win32/Direct2D with zero external UI runtime prerequisite. ONNX Runtime (`onnxruntime.dll`) is downloaded on demand with SHA-256 pinning only when a user installs a local model or cleanup; keep the app-local VC++ CRT DLLs (`vcruntime140*.dll`, `msvcp140*.dll`, `concrt140.dll`) bundled beside `yap.exe` so downloaded `onnxruntime.dll` loads on clean Windows 10/11 without VC Redist.
- A pipe connection gets the full history on its first state and whenever history changes. Omitted history preserves the previous list, while an empty array clears it. After skipping buffered updates, the pipe must send a full history again.
- The clipboard must stay open from snapshot through replacement. Verify ownership after reopening it for restoration so a copy from another application wins.
