# Windows invariants

- The installer must work offline on a supported clean Windows installation. Keep the WinUI and .NET runtimes app-local unless the install and upgrade flows change deliberately.
- A pipe connection gets the full history on its first state and whenever history changes. Omitted history preserves the previous list, while an empty array clears it. After skipping buffered updates, the pipe must send a full history again.
- The clipboard must stay open from snapshot through replacement. Verify ownership after reopening it for restoration so a copy from another application wins.
