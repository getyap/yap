using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace YapUI;

public partial class App : Application
{
    public IpcClient Ipc { get; } = new();

    private MainWindow? _mainWindow;
    private OnboardingWindow? _onboardingWindow;
    private DispatcherQueue? _dispatcher;

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        _dispatcher = DispatcherQueue.GetForCurrentThread();

        var cli = Environment.GetCommandLineArgs().Skip(1).ToArray();
        bool wantsOnboarding = cli.Any(a => a.Equals("--onboarding", StringComparison.OrdinalIgnoreCase));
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
            _dispatcher?.TryEnqueue(() =>
            {
                Ipc.Dispose();
                Exit();
            });
        };

        Ipc.Start();

        if (wantsOnboarding)
        {
            ShowOnboarding();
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

    public void ShowMain(string tab)
    {
        if (_mainWindow is null)
        {
            _mainWindow = new MainWindow(Ipc, tab);
            _mainWindow.Closed += (_, _) =>
            {
                _mainWindow = null;
                ExitIfNoWindows();
            };
        }
        else
        {
            _mainWindow.SelectTab(tab);
        }
        _mainWindow.ApplyState(Ipc.LatestState);
        WindowHelpers.BringToFront(_mainWindow);
    }

    public void ShowOnboarding()
    {
        if (_onboardingWindow is null)
        {
            _onboardingWindow = new OnboardingWindow(this, Ipc);
            _onboardingWindow.Closed += (_, _) =>
            {
                _onboardingWindow = null;
                ExitIfNoWindows();
            };
        }
        _onboardingWindow.ApplyState(Ipc.LatestState);
        WindowHelpers.BringToFront(_onboardingWindow);
    }

    private void ExitIfNoWindows()
    {
        if (_mainWindow is null && _onboardingWindow is null)
        {
            Ipc.Dispose();
            Exit();
        }
    }
}
