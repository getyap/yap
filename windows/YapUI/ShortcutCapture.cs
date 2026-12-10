using System.Numerics;
using System.Runtime.InteropServices;

namespace YapUI;

/// Captures physical keyboard events via WH_KEYBOARD_LL while the Settings window is focused.
/// Avoids WinUI's PreviewKeyDown/Up swallowing Alt system keys, distinguishes Left/Right
/// modifiers accurately, filters AltGr's synthetic Left Ctrl, and commits on full key release.
internal sealed class ShortcutCapture(IntPtr window, bool allowModifierOnly) : IDisposable
{
    private const int WhKeyboardLl = 13;
    private const uint InjectedMask = 0x12; // LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED

    private readonly HashSet<ushort> _pressed = [];
    private readonly HashSet<ushort> _seenModifiers = [];
    private HookProc? _callback;
    private IntPtr _hook;
    private ShortcutBinding? _candidate;
    private uint _peakModifiers;
    private bool _cancelled;
    private bool _finished;

    internal uint Modifiers => _peakModifiers;
    internal bool Finished => _finished;
    internal ShortcutBinding? Binding => _cancelled ? null : _candidate;

    internal bool Start(Action changed)
    {
        _callback = (code, message, data) =>
        {
            if (code != 0 || _finished || GetForegroundWindow() != window)
                return CallNextHookEx(IntPtr.Zero, code, message, data);

            bool? down = message.ToInt64() switch
            {
                0x100 or 0x104 => true,  // WM_KEYDOWN / WM_SYSKEYDOWN
                0x101 or 0x105 => false, // WM_KEYUP / WM_SYSKEYUP
                _ => null
            };
            if (down is not bool isDown)
                return CallNextHookEx(IntPtr.Zero, code, message, data);

            var key = Marshal.PtrToStructure<KeyboardEvent>(data);
            var vk = PhysicalVk((ushort)key.Vk, key.Scan, (key.Flags & 1) != 0);
            if (vk is null) return new IntPtr(1); // Swallow AltGr's synthetic Left Ctrl during capture.
            if ((key.Flags & InjectedMask) != 0)
                return CallNextHookEx(IntPtr.Zero, code, message, data);
            if (!isDown && !_pressed.Contains(vk.Value))
                return CallNextHookEx(IntPtr.Zero, code, message, data);

            if (HandleKey(vk.Value, isDown)) changed();
            return new IntPtr(1);
        };
        _hook = SetWindowsHookExW(WhKeyboardLl, _callback, GetModuleHandleW(null), 0);
        return _hook != IntPtr.Zero;
    }

    internal static ushort? PhysicalVk(ushort vk, uint scan, bool extended) => vk switch
    {
        (0x11 or 0xA2) when scan == 0x21D => null,
        0x11 => extended ? (ushort)0xA3 : (ushort)0xA2,
        0x12 => extended ? (ushort)0xA5 : (ushort)0xA4,
        0x10 => scan == 0x36 ? (ushort)0xA1 : (ushort)0xA0,
        _ => vk
    };

    /// Processes a physical key press/release. Returns true if preview or finished state changed.
    internal bool HandleKey(ushort vk, bool down)
    {
        if (_finished) return false;
        if (down ? !_pressed.Add(vk) : !_pressed.Remove(vk)) return false;

        uint previousPreview = _peakModifiers;
        uint currentModifiers = 0;
        foreach (ushort key in _pressed)
            currentModifiers |= ShortcutBinding.ModifierFlagForVk(key);

        if (down)
        {
            if (vk == 0x1B && currentModifiers == 0)
            {
                _cancelled = true;
            }
            else if (_candidate is null || _candidate.IsModifierOnly)
            {
                if (!ShortcutBinding.IsModifierVk(vk))
                {
                    _candidate = new ShortcutBinding
                    {
                        VkCode = vk,
                        Modifiers = currentModifiers,
                        IsModifierOnly = false
                    };
                    _peakModifiers = currentModifiers;
                }
                else
                {
                    _seenModifiers.Add(vk);
                    _peakModifiers |= currentModifiers | ShortcutBinding.ModifierFlagForVk(vk);
                    if (allowModifierOnly)
                    {
                        if (BitOperations.PopCount(_peakModifiers) >= 2)
                        {
                            _candidate = new ShortcutBinding
                            {
                                VkCode = 0,
                                Modifiers = _peakModifiers,
                                IsModifierOnly = true
                            };
                        }
                        else if (_seenModifiers.Count == 1)
                        {
                            _candidate = new ShortcutBinding
                            {
                                VkCode = vk,
                                Modifiers = 0,
                                IsModifierOnly = true
                            };
                        }
                        else
                        {
                            // Both Left and Right of the same modifier (e.g. LShift + RShift).
                            _candidate = null;
                        }
                    }
                }
            }
        }

        if (_pressed.Count == 0)
        {
            if (_candidate is not null || _cancelled)
            {
                _finished = true;
            }
            else
            {
                // Ignored modifier-only gesture (e.g. on PasteLast or LShift+RShift): reset preview.
                _peakModifiers = 0;
                _seenModifiers.Clear();
            }
        }

        return _finished || previousPreview != _peakModifiers;
    }

    public void Dispose()
    {
        if (_hook != IntPtr.Zero)
        {
            UnhookWindowsHookEx(_hook);
            _hook = IntPtr.Zero;
        }
        _callback = null;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct KeyboardEvent
    {
        public uint Vk, Scan, Flags, Time;
        public UIntPtr ExtraInfo;
    }

    private delegate IntPtr HookProc(int code, IntPtr message, IntPtr data);

    [DllImport("user32.dll")]
    private static extern IntPtr SetWindowsHookExW(int id, HookProc proc, IntPtr module, uint threadId);

    [DllImport("user32.dll")]
    private static extern bool UnhookWindowsHookEx(IntPtr hook);

    [DllImport("user32.dll")]
    private static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr message, IntPtr data);

    [DllImport("user32.dll")]
    private static extern IntPtr GetForegroundWindow();

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern IntPtr GetModuleHandleW(string? moduleName);
}
