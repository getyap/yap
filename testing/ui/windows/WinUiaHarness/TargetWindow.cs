using System.Windows.Automation;

namespace WinUiaHarness;

/// The window that gets the paste: a real rich-edit control on its own UI thread, like any app Yap
/// is used with. Its methods may be called from any thread.
public sealed class TargetWindow : IDisposable
{
    private readonly Form _form = new()
    {
        Text = "Yap paste target",
        StartPosition = FormStartPosition.Manual,
        Location = new Point(20, 20),
        Size = new Size(460, 220),
        // Yap's own windows open in the centre and must not cover it.
        TopMost = true,
    };
    private readonly RichTextBox _box = new() { Dock = DockStyle.Fill, Name = "PasteTarget", AccessibleName = "Paste target" };

    public TargetWindow()
    {
        using var shown = new ManualResetEventSlim();
        _form.Controls.Add(_box);
        _form.Shown += (_, _) => shown.Set();
        var thread = new Thread(() => Application.Run(_form)) { IsBackground = true, Name = "paste target" };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        if (!shown.Wait(TimeSpan.FromSeconds(20))) throw new TimeoutException("the paste target didn't open");
    }

    private T On<T>(Func<T> read) => (T)_form.Invoke(read);

    public string Text => On(() => _box.Text);

    public nint EditHandle => On(() => _box.Handle);

    /// Replaces the text and puts the cursor at the end.
    public void SetText(string text) => On(() =>
    {
        _box.Text = text;
        _box.Select(text.Length, 0);
        return true;
    });

    public void Focus()
    {
        On(() => { _form.Activate(); return _box.Focus(); });
        if (!Wait.Until(HasKeyboard, 1))
        {
            // Windows may refuse a programmatic switch, but never a click. Below the text.
            var point = On(() => _box.PointToScreen(new Point(_box.Width / 2, _box.Height - 12)));
            Native.Click(point);
            On(() => { _box.Select(_box.TextLength, 0); return true; });
        }
        if (!Wait.Until(HasKeyboard, 5)) throw new InvalidOperationException("the paste target can't get the keyboard");
    }

    private bool HasKeyboard() => On(() => _box.Focused && Native.GetForegroundWindow() == _form.Handle);

    /// The text before the cursor as a UI Automation client sees it, or null if there is no TextPattern.
    public string? UiaText()
    {
        var element = AutomationElement.FromHandle(EditHandle);
        return element.TryGetCurrentPattern(TextPattern.Pattern, out var pattern)
            ? ((TextPattern)pattern).DocumentRange.GetText(-1).TrimEnd('\r', '\n')
            : null;
    }

    public string? Clipboard
    {
        get => On(() => System.Windows.Forms.Clipboard.ContainsText() ? System.Windows.Forms.Clipboard.GetText() : null);
        set => On(() =>
        {
            System.Windows.Forms.Clipboard.SetDataObject(value!, copy: true, retryTimes: 20, retryDelay: 50);
            return true;
        });
    }

    public void Dispose() => _form.Invoke(_form.Close);
}

/// Another program that opens the clipboard on and off until Yap has put its text there, lets the
/// document read it, and grabs it again right when Yap wants to restore the old content.
public sealed class ClipboardContender : IDisposable
{
    private readonly ManualResetEventSlim _ready = new();
    private readonly Thread _thread;
    private volatile bool _stop;

    public int TimesHeld { get; private set; }

    public ClipboardContender(Func<bool> pasted)
    {
        _thread = new Thread(() =>
        {
            // Without a window of its own, the lock may not keep other programs out.
            var window = new NativeWindow();
            window.CreateHandle(new CreateParams { Parent = -3 });
            uint before = Native.GetClipboardSequenceNumber();
            _ready.Set();
            while (!_stop && Hold(window.Handle, 50, before)) Thread.Sleep(20);
            while (!_stop && !pasted()) Thread.Sleep(2);
            for (int i = 0; i < 4; i++)
            {
                Hold(window.Handle, 60, null);
                Thread.Sleep(20);
            }
            window.DestroyHandle();
        }) { IsBackground = true };
        _thread.SetApartmentState(ApartmentState.STA);
        _thread.Start();
        _ready.Wait(TimeSpan.FromSeconds(10));
    }

    /// Returns false if Yap got there first, in which case holding on would only lock out the document.
    private bool Hold(nint window, int milliseconds, uint? unchangedFrom)
    {
        if (!Native.OpenClipboard(window)) return true;
        try
        {
            if (unchangedFrom is { } sequence && Native.GetClipboardSequenceNumber() != sequence) return false;
            Thread.Sleep(milliseconds);
            TimesHeld++;
            return true;
        }
        finally
        {
            Native.CloseClipboard();
        }
    }

    public void Dispose()
    {
        _thread.Join(3_000);
        _stop = true;
        _thread.Join(3_000);
    }
}
