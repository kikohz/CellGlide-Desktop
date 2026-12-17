using System.Diagnostics;
using CellGlide.App.Hosting;
using CellGlide.App.Shell;
using CellGlide.App.Tray;
using CellGlide.Core.Desktop;
using CellGlide.Core.Dispatch;
using CellGlide.Core.Models;
using CellGlide.Core.Native;
using CellGlide.Core.ViewModels;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace CellGlide.App;

/// <summary>
/// The host: starts the DLL in the system's language with its events on the UI thread, builds the
/// view models, shows the main window unless started with <c>--tray</c>, brings it forward when the
/// user starts the app again, opens it when the DLL says a phone was plugged in (only while hidden,
/// and if the preference allows), starts Apple Devices in the background when the DLL says to, and
/// quits in order.
/// </summary>
public partial class App : Application
{
    /// <summary>How long quitting waits for a running test to confirm its cancel.</summary>
    static readonly TimeSpan CancelWait = TimeSpan.FromSeconds(2);

    /// <summary>How often the DLL's word on starting Apple Devices is looked at again between states.</summary>
    static readonly TimeSpan AppleDevicesCheck = TimeSpan.FromSeconds(10);

    readonly LaunchOptions _options;
    readonly HostGate _gate = new();
    DispatcherQueue? _queue;
    AppLifetime? _lifetime;
    MainWindow? _window;
    TrayHost? _tray;
    PanelWindow? _panel;
    DispatcherQueueTimer? _appleTimer;

    /// <summary>%LOCALAPPDATA%\CellGlide\app.log: the Apple Devices starter, and each phone-plugged event.</summary>
    readonly FileLog _log = new(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "CellGlide", "app.log"));
    Guid _trayId;
    Task? _quit;

    public App(LaunchOptions options)
    {
        _options = options;
        InitializeComponent();
    }

    /// <summary>The running app.</summary>
    public static new App Current => (App)Application.Current;

    public EventHub Hub { get; private set; } = null!;

    public ShellViewModel Shell { get; private set; } = null!;

    public SettingsViewModel Settings { get; private set; } = null!;

    public SpeedViewModel Speed { get; private set; } = null!;

    public LeakViewModel Leak { get; private set; } = null!;

    public HistoryViewModel History { get; private set; } = null!;

    public DiagnosticsViewModel Diagnostics { get; private set; } = null!;

    public AboutViewModel About { get; private set; } = null!;

    /// <summary>The destination map: frames only while its page is on screen.</summary>
    public MapViewModel Map { get; private set; } = null!;

    /// <summary>The wireless connection: the overview, the panel, the settings page and the code dialog.</summary>
    public WirelessViewModel Wireless { get; private set; } = null!;

    /// <summary>The update reminder: the overview's InfoBar, the panel's row, About's line and the dialog.</summary>
    public UpdateViewModel Update { get; private set; } = null!;

    /// <summary>Start at login: our own value in HKCU\...\Run for this executable (StartupApproved is only read).</summary>
    public Autostart Autostart { get; private set; } = null!;

    /// <summary>Starts Apple Devices: by itself in the background, or its window from the user's button.</summary>
    public AppleDevicesStarter AppleDevices { get; private set; } = null!;

    /// <summary>Set once quitting has begun: windows close for real, nothing opens any more.</summary>
    public bool IsQuitting => _gate.IsQuitting;

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var queue = _queue = DispatcherQueue.GetForCurrentThread();
        // A later start of the app (without --tray), on a background thread; one that came before
        // this point was held by the latch and is delivered now. It runs once OnLaunched is done.
        Program.Activations.Attach(() => queue.TryEnqueue(() => ShowWindow(null)));

        // No DLL, so no texts and nothing to show: say the installation is broken, and leave. The gate is
        // quitting before the (modal) message appears, so a start redirected here meanwhile opens nothing.
        var core = _gate.Start(() => NativeCore.Start(""), StartupFailure.Show, out var exitCode);
        if (core is null)
        {
            Program.ExitCode = exitCode;
            Exit();
            return;
        }
        Show.Watch(queue);
        Hub = new EventHub(core, new DispatcherQueueDispatcher(queue));
        L.Hub = Hub;
        Shell = new ShellViewModel(Hub);
        Settings = new SettingsViewModel(Hub);
        Speed = new SpeedViewModel(Hub, Settings) { Caps = _options.SpeedCaps };
        Leak = new LeakViewModel(Hub);
        History = new HistoryViewModel(Hub);
        Diagnostics = new DiagnosticsViewModel(Hub);
        About = new AboutViewModel(Hub);
        Map = new MapViewModel(Hub);
        Wireless = new WirelessViewModel(Hub);
        Update = new UpdateViewModel(Hub);
        Autostart = new Autostart(new RegistryRunKey(), new RegistryStartupApproved(), Environment.ProcessPath!);
        _lifetime = new AppLifetime(Hub, core, Speed, Leak);

        Hub.PhonePlugged += OnPhonePlugged;
        StartAppleDevicesWhenAsked(queue);
        Hub.Fault += message => Debug.WriteLine("CellGlide: fault: " + message);

        _trayId = TrayIdentity.GuidFor(Environment.ProcessPath!);
        _tray = new TrayHost(_trayId, Shell, queue, TogglePanel, () => ShowWindow(null), QuitAsync);

        Observe(Shell.SubscribeAsync(), "subscribe");
        // The automatic check (only while the preference allows; the DLL decides): it reminds, never opens the dialog.
        Observe(Update.WatchCommand.ExecuteAsync(null), "update");
        Observe(Settings.LoadAsync(), "loading preferences");
        if (!_options.Tray)
        {
            ShowWindow(null);
        }
    }

    /// <summary>
    /// The DLL decided a phone was plugged in (that event is the whole decision); open the overview
    /// only if the window is hidden and the user wants it opened. Nothing else is decided here.
    /// </summary>
    void OnPhonePlugged(string serial)
    {
        // Logged (without the serial) so a window that opened at sign-in can be told apart from a real plug-in
        // later: the DLL holds back the iPhones usbmuxd finds while it settles (USBMUXD_SETTLE) and logs nothing.
        var open = _window?.IsShown != true && Settings.Prefs?.OpenOnPlug == true;
        _log.Write(open ? "phone plugged in: opening the window" : "phone plugged in: window already shown or opening on plug-in is off");
        if (open)
        {
            ShowWindow(Section.Overview);
        }
    }

    /// <summary>
    /// Follows the DLL's <see cref="OverviewView.StartAppleDevices"/> (that flag is the whole decision) on every
    /// state and every <see cref="AppleDevicesCheck"/>; the starter keeps the pace and logs to
    /// %LOCALAPPDATA%\CellGlide\app.log.
    /// </summary>
    void StartAppleDevicesWhenAsked(DispatcherQueue queue)
    {
        AppleDevices = new AppleDevicesStarter(new AppleDevicesLauncher(), AppleDevicesStarter.MonotonicNow, _log.Write);
        void Look()
        {
            if (!IsQuitting)
            {
                _ = AppleDevices.Update(Shell.Overview?.StartAppleDevices == true);
            }
        }
        Shell.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(ShellViewModel.Now))
            {
                Look();
            }
        };
        _appleTimer = queue.CreateTimer();
        _appleTimer.Interval = AppleDevicesCheck;
        _appleTimer.Tick += (_, _) => Look();
        _appleTimer.Start();
    }

    /// <summary>Opens (creating it the first time) or brings forward the main window; not while quitting.</summary>
    internal void ShowWindow(Section? section) =>
        _ = _gate.Open(() =>
        {
            _window ??= new MainWindow(Shell);
            _window.ShowAt(section);
        });

    /// <summary>"Check the Code" in the panel: the main window, at the overview, with the code dialog; not while quitting.</summary>
    void ShowCode() =>
        _ = _gate.Open(() =>
        {
            _window ??= new MainWindow(Shell);
            _window.ShowCode();
        });

    /// <summary>The panel's new-version row: the main window, with the update dialog; not while quitting.</summary>
    void ShowUpdate() =>
        _ = _gate.Open(() =>
        {
            _window ??= new MainWindow(Shell);
            _window.ShowUpdate();
        });

    /// <summary>
    /// The tray click or key: opens or closes the panel (created the first time); not while quitting. Opened
    /// from the keyboard, the panel shows where its focus is.
    /// </summary>
    void TogglePanel(bool fromKeyboard)
    {
        if (IsQuitting)
        {
            return;
        }
        _panel ??= new PanelWindow(Shell, Wireless, Update, _trayId, ShowWindow, ShowCode, ShowUpdate, QuitAsync);
        _panel.Toggle(fromKeyboard);
    }

    /// <summary>
    /// Quits, once however often asked: takes the tray icon away and hides the windows first (from
    /// here on nothing reopens them: <see cref="IsQuitting"/>), cancels a running test, stops the
    /// DLL, then exits.
    /// </summary>
    public Task QuitAsync()
    {
        if (_quit is null)
        {
            // Before anything else, so Exit() closing the windows is not taken for a user's close.
            _gate.Quit();
            _quit = QuitInOrderAsync();
        }
        return _quit;
    }

    async Task QuitInOrderAsync()
    {
        try
        {
            _appleTimer?.Stop();
            _tray?.Dispose();
            _panel?.Dismiss();
            _window?.AppWindow.Hide();
            if (_lifetime is not null)
            {
                await _lifetime.QuitAsync(CancelWait);
            }
        }
        catch (Exception e)
        {
            Debug.WriteLine("CellGlide: quitting in order failed: " + e);
        }
        finally
        {
            L.Hub = null;
            Exit();
        }
    }

    /// <summary>
    /// Logs a fire-and-forget command that faulted (a failed reply already sets the view model's
    /// Error); the exception is read, so it is never left unobserved.
    /// </summary>
    static void Observe(Task task, string what) =>
        _ = task.ContinueWith(
            t => Debug.WriteLine("CellGlide: " + what + " failed: " + t.Exception),
            CancellationToken.None,
            TaskContinuationOptions.OnlyOnFaulted,
            TaskScheduler.Default);
}
