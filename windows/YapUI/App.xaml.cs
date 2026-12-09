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
    private bool _allowExit;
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
            _dispatcher?.TryEnqueue(() =>
            {
                // If yap.exe exited/crashed while we are running hidden in the background,
                // exit cleanly instead of leaving an orphaned YapUI.exe behind.
                bool anyVisible = (_mainWindow is not null && WindowHelpers.GetAppWindow(_mainWindow).IsVisible)
                    || (_onboardingWindow is not null && WindowHelpers.GetAppWindow(_onboardingWindow).IsVisible);
                if (!anyVisible)
                {
                    ForceExit();
                }
            });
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
            if (_allowExit) return;
            // Keep the WinUI 3 + Mica surface warm in memory so subsequent opens are instant
            // (< 30 ms, zero black flash), while trimming unused working set pages.
            e.Cancel = true;
            win.PrepareForHide();
            WindowHelpers.HideAndTrim(win);
        };
        win.Closed += (_, _) =>
        {
            _mainWindow = null;
            _mainWarmed = false;
            if (_allowExit)
            {
                ForceExit();
            }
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
            // Still finishing hidden warmup (~50 ms); reveal immediately once composed.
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
            // Cloak until the first 2 DirectComposition/Mica frames finish painting so even a
            // cold launch never flashes an uncomposed black rectangle.
            WindowHelpers.SetCloaked(win, true);
            win.Activate();
            WaitForCompositionFrames(5, () =>
            {
                _mainWarmed = true;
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
                if (_allowExit)
                {
                    ForceExit();
                }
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

    private void ForceExit()
    {
        _allowExit = true;
        Ipc.Dispose();
        Exit();
    }
}
