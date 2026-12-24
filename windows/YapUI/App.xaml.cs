using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace YapUI;

public partial class App : Application
{
    public IpcClient Ipc { get; } = new();

    private MainWindow? _mainWindow;
    private OnboardingWindow? _onboardingWindow;
    private DispatcherQueue? _dispatcher;
    private bool _exiting;
    private bool _mainWarmed;
    private bool _pendingShowAfterWarmup;
    private string _pendingTab = "history";

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        _dispatcher = DispatcherQueue.GetForCurrentThread();

        var cli = Environment.GetCommandLineArgs().Skip(1).ToArray();
        bool wantsOnboarding = cli.Any(a => a.Equals("--onboarding", StringComparison.OrdinalIgnoreCase));
        bool wantsHidden = cli.Any(a => a.Equals("--hidden", StringComparison.OrdinalIgnoreCase));
        string initialTab = "history";
        for (int i = 0; i < cli.Length - 1; i++)
        {
            if (cli[i].Equals("--tab", StringComparison.OrdinalIgnoreCase))
            {
                initialTab = cli[i + 1].ToLowerInvariant();
            }
        }

        Ipc.StateReceived += snap =>
        {
            _dispatcher?.TryEnqueue(() =>
            {
                _mainWindow?.ApplyState(snap);
                _onboardingWindow?.ApplyState(snap);
            });
        };

        Ipc.NavigateReceived += target =>
        {
            _dispatcher?.TryEnqueue(() => NavigateTo(target));
        };

        Ipc.CloseReceived += () =>
        {
            _dispatcher?.TryEnqueue(ForceExit);
        };

        Ipc.DaemonDisconnected += () =>
        {
            // If yap.exe exited/crashed while we are running hidden in the background,
            // exit cleanly instead of leaving an orphaned YapUI.exe behind.
            _dispatcher?.TryEnqueue(ExitIfNothingVisible);
        };

        Ipc.Start();

        if (wantsOnboarding)
        {
            ShowOnboarding();
        }
        else if (wantsHidden)
        {
            PrewarmMainHidden(initialTab);
        }
        else
        {
            ShowMain(initialTab);
        }
    }

    public void NavigateTo(string target)
    {
        if (_exiting) return;

        if (target.Equals("onboarding", StringComparison.OrdinalIgnoreCase))
        {
            ShowOnboarding();
        }
        else
        {
            ShowMain(target.ToLowerInvariant());
        }
    }

    private MainWindow EnsureMainWindow(string initialTab)
    {
        if (_mainWindow is not null)
        {
            return _mainWindow;
        }

        var win = new MainWindow(Ipc, initialTab);
        var appWin = WindowHelpers.GetAppWindow(win);
        appWin.Closing += (sender, e) =>
        {
            // Release the keyboard hook and resume global shortcuts while the pipe is still open.
            win.PrepareForClose();
        };
        win.Closed += (_, _) =>
        {
            _mainWindow = null;
            _mainWarmed = false;
            _pendingShowAfterWarmup = false;
            // Exit rather than hide: a resident CLR + WinUI 3 + Mica process costs ~80-150 MB
            // while nobody is looking at it. yap.exe relaunches us on demand.
            ExitIfNothingVisible();
        };

        _mainWindow = win;
        return win;
    }

    private void PrewarmMainHidden(string initialTab)
    {
        var win = EnsureMainWindow(initialTab);
        var appWin = WindowHelpers.GetAppWindow(win);
        appWin.IsShownInSwitchers = false;
        WindowHelpers.SetCloaked(win, true);

        if (Ipc.HasReceivedState)
        {
            win.ApplyState(Ipc.LatestState);
        }

        // Activate while cloaked so WinUI 3 initializes DirectComposition + Mica + XAML layout
        // off-screen with zero visible flash, then hide and trim working set.
        win.Activate();
        WaitForCompositionFrames(5, () =>
        {
            if (!ReferenceEquals(_mainWindow, win)) return;
            _mainWarmed = true;
            if (_pendingShowAfterWarmup)
            {
                _pendingShowAfterWarmup = false;
                win.SelectTab(_pendingTab);
                if (Ipc.HasReceivedState)
                {
                    win.ApplyState(Ipc.LatestState);
                }
                WindowHelpers.BringToFront(win);
            }
            else
            {
                appWin.Hide();
                appWin.IsShownInSwitchers = true;
                WindowHelpers.SetCloaked(win, false);
                WindowHelpers.TrimWorkingSet();
            }
        });
    }

    public void ShowMain(string tab)
    {
        if (_mainWindow is not null && !_mainWarmed)
        {
            // Still composing its first frames while cloaked (~50 ms); the warmup callback
            // applies this tab and reveals the window.
            _pendingTab = tab;
            _pendingShowAfterWarmup = true;
            return;
        }

        bool isCold = _mainWindow is null;
        var win = EnsureMainWindow(tab);
        if (!isCold)
        {
            win.SelectTab(tab);
        }
        if (Ipc.HasReceivedState)
        {
            win.ApplyState(Ipc.LatestState);
        }

        if (isCold)
        {
            // Cloak until the first DirectComposition/Mica frames finish painting so even a
            // cold launch never flashes an uncomposed black rectangle.
            WindowHelpers.SetCloaked(win, true);
            win.Activate();
            WaitForCompositionFrames(5, () =>
            {
                if (!ReferenceEquals(_mainWindow, win)) return;
                _mainWarmed = true;
                if (_pendingShowAfterWarmup)
                {
                    _pendingShowAfterWarmup = false;
                    win.SelectTab(_pendingTab);
                }
                if (Ipc.HasReceivedState)
                {
                    win.ApplyState(Ipc.LatestState);
                }
                WindowHelpers.BringToFront(win);
            });
        }
        else
        {
            WindowHelpers.BringToFront(win);
        }
    }

    public void ShowOnboarding()
    {
        bool isCold = _onboardingWindow is null;
        if (_onboardingWindow is null)
        {
            _onboardingWindow = new OnboardingWindow(this, Ipc);
            _onboardingWindow.Closed += (_, _) =>
            {
                _onboardingWindow = null;
                // "Open Settings" shows the main window before closing this one, so it stays alive.
                ExitIfNothingVisible();
            };
        }
        if (Ipc.HasReceivedState)
        {
            _onboardingWindow.ApplyState(Ipc.LatestState);
        }

        if (isCold)
        {
            var win = _onboardingWindow;
            WindowHelpers.SetCloaked(win, true);
            win.Activate();
            WaitForCompositionFrames(5, () =>
            {
                if (_onboardingWindow is not null)
                {
                    if (Ipc.HasReceivedState)
                    {
                        _onboardingWindow.ApplyState(Ipc.LatestState);
                    }
                    WindowHelpers.BringToFront(_onboardingWindow);
                }
            });
        }
        else
        {
            WindowHelpers.BringToFront(_onboardingWindow);
        }
    }

    private static void WaitForCompositionFrames(int frameCount, Action onReady)
    {
        int remaining = Math.Max(1, frameCount);
        EventHandler<object>? handler = null;
        handler = (_, _) =>
        {
            remaining--;
            if (remaining <= 0)
            {
                CompositionTarget.Rendering -= handler;
                onReady();
            }
        };
        CompositionTarget.Rendering += handler;
    }

    /// Exits once no window is on screen. A cloaked window that is still composing counts as
    /// visible; a prewarmed (`--hidden`) main window that was never shown does not.
    private void ExitIfNothingVisible()
    {
        if (_exiting) return;
        if (!IsOnScreen(_mainWindow) && !IsOnScreen(_onboardingWindow))
        {
            ForceExit();
        }
    }

    private static bool IsOnScreen(Window? window) =>
        window is not null && WindowHelpers.GetAppWindow(window).IsVisible;

    private void ForceExit()
    {
        // Exit() can close remaining windows, whose Closed handlers lead back here.
        if (_exiting) return;
        _exiting = true;
        Ipc.Dispose();
        Exit();
    }
}
