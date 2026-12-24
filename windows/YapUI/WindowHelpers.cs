using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics;
using WinRT.Interop;

namespace YapUI;

internal static class WindowHelpers
{
    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    private static extern bool IsIconic(IntPtr hWnd);

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int dwAttribute, ref int pvAttribute, int cbAttribute);

    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    [DllImport("kernel32.dll")]
    private static extern bool SetProcessWorkingSetSize(IntPtr hProcess, IntPtr dwMinimumWorkingSetSize, IntPtr dwMaximumWorkingSetSize);

    private const int DwmwaCloak = 13;
    private const int SwRestore = 9;

    public static AppWindow GetAppWindow(Window window)
    {
        var hwnd = WindowNative.GetWindowHandle(window);
        var windowId = Win32Interop.GetWindowIdFromWindow(hwnd);
        return AppWindow.GetFromWindowId(windowId);
    }

    public static void SetCloaked(Window window, bool cloaked)
    {
        try
        {
            var hwnd = WindowNative.GetWindowHandle(window);
            int val = cloaked ? 1 : 0;
            _ = DwmSetWindowAttribute(hwnd, DwmwaCloak, ref val, sizeof(int));
        }
        catch { }
    }

    public static void TrimWorkingSet()
    {
        try
        {
            GC.Collect(2, GCCollectionMode.Optimized, blocking: false);
            _ = SetProcessWorkingSetSize(GetCurrentProcess(), new IntPtr(-1), new IntPtr(-1));
        }
        catch { }
    }

    public static void ConfigureWindow(Window window, int logicalWidth, int logicalHeight, bool resizable, bool maximizable)
    {
        var hwnd = WindowNative.GetWindowHandle(window);
        var windowId = Win32Interop.GetWindowIdFromWindow(hwnd);
        var appWindow = AppWindow.GetFromWindowId(windowId);

        var icoPath = Path.Combine(AppContext.BaseDirectory, "Assets", "favicon.ico");
        if (File.Exists(icoPath))
        {
            appWindow.SetIcon(icoPath);
        }

        if (appWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.IsResizable = resizable;
            presenter.IsMaximizable = maximizable;
        }

        var displayArea = DisplayArea.GetFromWindowId(windowId, DisplayAreaFallback.Primary);
        var workArea = displayArea.WorkArea;
        // Scale logical dimensions by monitor DPI so sizing looks crisp on 100%/125%/150%/200% screens.
        double scale = GetDpiScale(hwnd);
        int pxW = (int)Math.Round(logicalWidth * scale);
        // Never taller than the screen, so footer buttons stay reachable; the content scrolls.
        int pxH = Math.Min((int)Math.Round(logicalHeight * scale), workArea.Height);
        int x = workArea.X + Math.Max(0, (workArea.Width - pxW) / 2);
        int y = workArea.Y + Math.Max(0, (workArea.Height - pxH) / 2);

        appWindow.MoveAndResize(new RectInt32(x, y, pxW, pxH));
    }

    public static void BringToFront(Window window)
    {
        var hwnd = WindowNative.GetWindowHandle(window);
        var appWindow = GetAppWindow(window);
        appWindow.IsShownInSwitchers = true;
        SetCloaked(window, false);
        if (!appWindow.IsVisible)
        {
            appWindow.Show();
        }
        if (IsIconic(hwnd))
        {
            ShowWindow(hwnd, SwRestore);
        }
        SetForegroundWindow(hwnd);
        window.Activate();
    }

    /// Opens a web page or an `ms-settings:` page with its default app.
    public static void OpenUrl(string url)
    {
        try
        {
            Process.Start(new ProcessStartInfo { FileName = url, UseShellExecute = true });
        }
        catch { }
    }

    public static BitmapImage? LoadAppLogo()
    {
        var pngPath = Path.Combine(AppContext.BaseDirectory, "Assets", "icon.png");
        if (!File.Exists(pngPath)) return null;
        return new BitmapImage(new Uri(pngPath));
    }

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr hWnd);

    private static double GetDpiScale(IntPtr hwnd)
    {
        try
        {
            uint dpi = GetDpiForWindow(hwnd);
            if (dpi >= 96) return dpi / 96.0;
        }
        catch { }
        return 1.0;
    }
}
