using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace YapUI;

public sealed partial class OnboardingWindow : Window
{
    private readonly App _app;
    private readonly IpcClient _ipc;

    public OnboardingWindow(App app, IpcClient ipc)
    {
        _app = app;
        _ipc = ipc;

        InitializeComponent();

        SystemBackdrop = new MicaBackdrop { Kind = MicaKind.Base };
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        WindowHelpers.ConfigureWindow(this, logicalWidth: 460, logicalHeight: 530, resizable: false, maximizable: false);

        var logo = WindowHelpers.LoadAppLogo();
        if (logo is not null)
        {
            LogoImage.Source = logo;
        }
    }

    public void ApplyState(StateSnapshot state)
    {
        var ptt = state.Config.PushToTalk?.DisplayString() ?? "Disabled";
        var hf = state.Config.HandsFree?.DisplayString() ?? "Disabled";
        PttKeyLabel.Text = ptt;
        HfKeyLabel.Text = hf;
        var primary = state.Config.PushToTalk?.DisplayString() ?? hf;
        SubtitleText.Text = $"Hold {primary} anywhere to dictate, release to paste.";
        SandboxTextBox.PlaceholderText = $"Click here, hold {primary}, speak, and release to test Yap…";
    }

    private async void OpenSettings_Click(object sender, RoutedEventArgs e)
    {
        await _ipc.SendCompleteOnboardingAsync(openSettings: false);
        _app.ShowMain("settings");
        Close();
    }

    private async void GetStarted_Click(object sender, RoutedEventArgs e)
    {
        await _ipc.SendCompleteOnboardingAsync(openSettings: false);
        Close();
    }
}
