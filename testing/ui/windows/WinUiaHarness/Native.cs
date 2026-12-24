using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace WinUiaHarness;

public static class Native
{
    private delegate bool EnumProc(nint window, nint parameter);

    [StructLayout(LayoutKind.Sequential)]
    private struct KeyInput { public ushort Vk; public ushort Scan; public uint Flags; public uint Time; public nint Extra; }

    [StructLayout(LayoutKind.Sequential)]
    private struct MouseInput { public int X; public int Y; public uint Data; public uint Flags; public uint Time; public nint Extra; }

    [StructLayout(LayoutKind.Explicit)]
    private struct Union { [FieldOffset(0)] public KeyInput Key; [FieldOffset(0)] public MouseInput Mouse; }

    [StructLayout(LayoutKind.Sequential)]
    private struct Input { public uint Type; public Union Data; }

    [StructLayout(LayoutKind.Sequential)]
    private struct BasicInformation { public nint Status, Peb, Affinity, Priority, Pid, ParentPid; }

    [DllImport("user32.dll", SetLastError = true)] private static extern uint SendInput(uint count, Input[] inputs, int size);
    [DllImport("user32.dll")] private static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] private static extern bool EnumChildWindows(nint parent, EnumProc visit, nint parameter);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(nint window);
    [DllImport("user32.dll")] public static extern nint GetForegroundWindow();
    [DllImport("user32.dll", SetLastError = true)] public static extern bool OpenClipboard(nint window);
    [DllImport("user32.dll")] public static extern bool CloseClipboard();
    [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
    [DllImport("ntdll.dll")] private static extern int NtQueryInformationProcess(nint process, int kind, ref BasicInformation info, int size, out int length);

    public static List<nint> ChildWindows(nint parent)
    {
        var found = new List<nint>();
        EnumChildWindows(parent, (window, _) => { found.Add(window); return true; }, 0);
        return found;
    }

    public static int ParentOf(int pid)
    {
        try
        {
            using var process = Process.GetProcessById(pid);
            var info = new BasicInformation();
            return NtQueryInformationProcess(process.Handle, 0, ref info, Marshal.SizeOf(info), out _) == 0 ? (int)info.ParentPid : 0;
        }
        catch (Exception e) when (e is ArgumentException or InvalidOperationException or Win32Exception)
        {
            return 0;
        }
    }

    private static void Send(params Input[] inputs)
    {
        if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Input>()) != inputs.Length)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "SendInput was blocked; is this an interactive desktop?");
    }

    private static Input Key(ushort vk, ushort scan, uint flags) =>
        new() { Type = 1, Data = new Union { Key = new KeyInput { Vk = vk, Scan = scan, Flags = flags } } };

    /// Presses keys together. Yap's keyboard hook ignores injected keys, so this never dictates.
    public static void Press(params Keys[] keys)
    {
        foreach (var key in keys) Send(Key((ushort)key, 0, 0));
        foreach (var key in keys.Reverse()) Send(Key((ushort)key, 0, 2));
    }

    public static void Type(string text)
    {
        foreach (char c in text) Send(Key(0, c, 4), Key(0, c, 4 | 2));
    }

    public static void Click(Point point)
    {
        SetCursorPos(point.X, point.Y);
        Send(new Input { Data = new Union { Mouse = new MouseInput { Flags = 2 } } },
             new Input { Data = new Union { Mouse = new MouseInput { Flags = 4 } } });
    }
}
