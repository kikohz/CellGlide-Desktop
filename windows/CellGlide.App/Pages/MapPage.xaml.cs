using System.Collections.Specialized;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using CellGlide.App.Hosting;
using CellGlide.App.Shell;
using CellGlide.Core.Desktop;
using CellGlide.Core.Models;
using CellGlide.Core.ViewModels;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Microsoft.Web.WebView2.Core;
using Windows.UI.ViewManagement;

namespace CellGlide.App.Pages;

/// <summary>
/// The destination map (the Mac's MapPage). The list is XAML bound to <see cref="MapViewModel"/>; the globe is
/// Assets\Map\globe.html in a WebView2 that is made when the page comes on screen and closed when it goes
/// (Unloaded, the window minimised or hidden to the tray), together with the view model's Start and Stop.
/// <para>
/// The WebView2 is locked down: its own user data folder (%LOCALAPPDATA%\CellGlide\WebView2) with no HTTP cache
/// and (best effort) no crash dumps, no SmartScreen reputation checks, the app's Assets\Map folder as https://map.cellglide.invalid/ and every request or navigation anywhere else
/// refused, no developer tools, context menu, zoom, status bar, autofill, password saving, accelerator keys,
/// script dialogs, new windows, downloads or permissions. It hears only <see cref="GlobeLink"/>'s messages.
/// </para>
/// </summary>
public sealed partial class MapPage : Page
{
    /// <summary>A minimise does not always raise a size change: the window is looked at this often while shown.</summary>
    static readonly TimeSpan WatchEvery = TimeSpan.FromSeconds(1);

    /// <summary>
    /// No HTTP cache, and (best effort) no crash dumps: a renderer's minidump could hold place ids, and nothing about
    /// destinations may reach the disk. <c>--disable-breakpad</c> is the switch the WebView2 runtime (msedge.dll)
    /// knows; <c>--disable-crash-reporter</c> is not in it, so it is not passed.
    /// No background requests either: the page may reach only geoip.cellglide.com (spec §7), and without
    /// <c>--disable-component-update</c> the runtime's component updater calls edge.microsoft.com about a minute
    /// after start (seen on the 1.2.0 device check). <c>--disable-background-networking</c> stops the other
    /// background fetches. Both are in msedge.dll's switch table.
    /// </summary>
    const string BrowserArguments =
        "--disk-cache-size=1 --disable-breakpad --disable-component-update --disable-background-networking";

    readonly MainWindow _window;
    readonly HistoryRefreshGate _gate = new();
    readonly GlobeLink _link;
    readonly UISettings _ui = new();
    readonly DispatcherTimer _watch = new() { Interval = WatchEvery };
    WebView2? _web;
    /// <summary>Bumped whenever the globe is opened or closed, so an open still on its way gives up.</summary>
    int _generation;
    /// <summary>The globe has been made again after a crash since the page opened (at most once).</summary>
    bool _reopened;
    bool _pageShown;
    string? _hovered;
    IReadOnlyList<ExitRowView>? _exits;
    bool? _wide;

    public MapPage(MapViewModel map, MainWindow window)
    {
        Map = map;
        _window = window;
        InitializeComponent();
        _link = new GlobeLink(Post);
        map.PropertyChanged += OnChanged;
        map.GlobeJson += _link.SetData;
        map.GlobeCleared += _link.ForgetPlaces;
        map.HighlightRequested += _link.SetHighlight;
        map.FocusRequested += _link.SetFocus;
        map.Rows.CollectionChanged += OnRowsChanged;
        _watch.Tick += (_, _) => Follow();
        var queue = DispatcherQueue.GetForCurrentThread();
        try
        {
            // Raised on a background thread when "Animation effects" is switched.
            _ui.AnimationsEnabledChanged += (_, _) => queue.TryEnqueue(ApplyMotion);
        }
        catch (Exception e)
        {
            // Then the setting is read again each time the globe opens.
            Debug.WriteLine("CellGlide: map: animations setting not watched: " + e.Message);
        }
        ActualThemeChanged += (_, _) => ApplyTheme();
        SizeChanged += (_, _) => Layout();
        Loaded += (_, _) =>
        {
            // Loaded can come twice in a row without Unloaded between: take any earlier subscription off first.
            _window.ScreenChanged -= Follow;
            _window.ScreenChanged += Follow;
            if (XamlRoot is { } root)
            {
                root.Changed -= OnRootChanged;
                root.Changed += OnRootChanged;
            }
            _pageShown = true;
            _watch.Start();
            ApplyTheme();
            Layout();
            Render();
            Follow();
        };
        Unloaded += (_, _) =>
        {
            _pageShown = false;
            _watch.Stop();
            Follow();
            _window.ScreenChanged -= Follow;
            if (XamlRoot is { } root)
            {
                root.Changed -= OnRootChanged;
            }
        };
        Render();
    }

    public MapViewModel Map { get; }

    /// <summary>A badge's colour from the view's <c>#rrggbb</c> (grey if it is not one).</summary>
    public static Brush Badge(string color)
    {
        if (color is ['#', _, _, _, _, _, _]
            && uint.TryParse(color.AsSpan(1), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var rgb))
        {
            return new SolidColorBrush(Windows.UI.Color.FromArgb(255, (byte)(rgb >> 16), (byte)(rgb >> 8), (byte)rgb));
        }
        return new SolidColorBrush(Windows.UI.Color.FromArgb(255, 0x8e, 0x8e, 0x93));
    }

    /// <summary>Shown when <paramref name="value"/> is false.</summary>
    public static Visibility Unless(bool value) => value ? Visibility.Collapsed : Visibility.Visible;

    // ---- On screen or not: the view model's frames and the WebView2 go together ----

    void OnRootChanged(XamlRoot sender, XamlRootChangedEventArgs args)
    {
        // Not drawn while the window's content cannot be seen; closed altogether when minimised.
        _link.SetPause(!sender.IsHostVisible);
        Follow();
    }

    void Follow()
    {
        switch (_gate.Set(_pageShown, _window.IsShown, _window.IsMinimised))
        {
            case RefreshChange.Start:
                _reopened = false;
                Map.Start();
                OpenGlobe();
                break;
            case RefreshChange.Stop:
                Map.Stop();
                CloseGlobe();
                break;
        }
    }

    async void OpenGlobe()
    {
        CloseGlobe();
        var generation = _generation;
        _link.Reset();
        ApplyTheme();
        ApplyMotion();
        _link.SetPause(XamlRoot is { IsHostVisible: false });
        var (r, g, b) = GlobeLink.Background(ActualTheme != ElementTheme.Light);
        var web = new WebView2
        {
            DefaultBackgroundColor = Windows.UI.Color.FromArgb(255, r, g, b),
            IsTabStop = false,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            VerticalAlignment = VerticalAlignment.Stretch,
        };
        _web = web;
        GlobeHost.Children.Insert(0, web);
        try
        {
            // Throws when the runtime is not installed.
            _ = CoreWebView2Environment.GetAvailableBrowserVersionString();
            var options = new CoreWebView2EnvironmentOptions { AdditionalBrowserArguments = BrowserArguments };
            var environment = await CoreWebView2Environment.CreateWithOptionsAsync("", UserDataFolder(), options);
            if (generation != _generation)
            {
                return;
            }
            await web.EnsureCoreWebView2Async(environment);
            if (generation != _generation)
            {
                return;
            }
            LockDown(web.CoreWebView2, environment);
            Missing.Visibility = Visibility.Collapsed;
            web.CoreWebView2.ProcessFailed += (_, e) => OnProcessFailed(generation, e.ProcessFailedKind);
            web.CoreWebView2.Navigate(GlobeLink.PageFor(ActualTheme != ElementTheme.Light));
        }
        catch (Exception e)
        {
            if (generation != _generation)
            {
                return;
            }
            Debug.WriteLine("CellGlide: map: WebView2 not available: " + e.Message);
            CloseGlobe();
            Missing.Text = Map.WebviewMissing is { Length: > 0 } text ? text : L.T("map.webview_missing");
            Missing.Visibility = Visibility.Visible;
        }
    }

    void CloseGlobe()
    {
        _generation++;
        _link.Reset();
        if (_web is { } web)
        {
            _web = null;
            GlobeHost.Children.Remove(web);
            web.Close();
        }
    }

    /// <summary>
    /// The globe's browser or renderer went away (crashed, killed, or hung): the WebView2 is closed and made again,
    /// once per page open (<see cref="_reopened"/>), so a globe that keeps failing does not loop. After that the globe
    /// stays closed until the page opens again; the list works either way. Other processes (GPU, utility) come back
    /// by themselves.
    /// </summary>
    void OnProcessFailed(int generation, CoreWebView2ProcessFailedKind kind)
    {
        if (generation != _generation
            || kind is not (CoreWebView2ProcessFailedKind.BrowserProcessExited
                or CoreWebView2ProcessFailedKind.RenderProcessExited
                or CoreWebView2ProcessFailedKind.RenderProcessUnresponsive))
        {
            return;
        }
        Debug.WriteLine("CellGlide: map: WebView2 process failed: " + kind);
        var again = !_reopened;
        _reopened = true;
        // Not from inside the WebView2's own event.
        DispatcherQueue.TryEnqueue(() =>
        {
            if (generation != _generation)
            {
                return;
            }
            if (again)
            {
                OpenGlobe();
            }
            else
            {
                CloseGlobe();
            }
        });
    }

    static string UserDataFolder() =>
        System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "CellGlide", "WebView2");

    void LockDown(CoreWebView2 core, CoreWebView2Environment environment)
    {
        var settings = core.Settings;
        settings.AreDevToolsEnabled = false;
        settings.AreDefaultContextMenusEnabled = false;
        settings.IsZoomControlEnabled = false;
        settings.IsPinchZoomEnabled = false;
        settings.IsStatusBarEnabled = false;
        settings.IsGeneralAutofillEnabled = false;
        settings.IsPasswordAutosaveEnabled = false;
        settings.AreBrowserAcceleratorKeysEnabled = false;
        settings.AreDefaultScriptDialogsEnabled = false;
        settings.AreHostObjectsAllowed = false;
        settings.IsSwipeNavigationEnabled = false;
        settings.IsBuiltInErrorPageEnabled = false;
        // No SmartScreen lookups: the page is the app's own, and nothing but the GeoIP download may reach the network.
        settings.IsReputationCheckingRequired = false;
        settings.IsScriptEnabled = true;
        settings.IsWebMessageEnabled = true;
        core.SetVirtualHostNameToFolderMapping(
            GlobeLink.HostName, System.IO.Path.Combine(AppContext.BaseDirectory, "Assets", "Map"), CoreWebView2HostResourceAccessKind.DenyCors);
        core.NavigationStarting += (_, e) =>
        {
            if (!GlobeLink.Allowed(e.Uri))
            {
                e.Cancel = true;
            }
        };
        core.FrameNavigationStarting += (_, e) =>
        {
            if (!GlobeLink.Allowed(e.Uri))
            {
                e.Cancel = true;
            }
        };
        core.AddWebResourceRequestedFilter("*", CoreWebView2WebResourceContext.All);
        core.WebResourceRequested += (_, e) =>
        {
            if (!GlobeLink.Allowed(e.Request.Uri))
            {
                e.Response = environment.CreateWebResourceResponse(null, 403, "Forbidden", "");
            }
        };
        core.NewWindowRequested += (_, e) => e.Handled = true;
        core.DownloadStarting += (_, e) => e.Cancel = true;
        core.PermissionRequested += (_, e) => e.State = CoreWebView2PermissionState.Deny;
        core.WebMessageReceived += (_, e) =>
        {
            if (GlobeLink.IsReadyMessage(e.WebMessageAsJson))
            {
                _link.Ready();
            }
        };
    }

    void Post(string json)
    {
        try
        {
            _web?.CoreWebView2?.PostWebMessageAsJson(json);
        }
        catch (Exception e)
        {
            // Closed meanwhile: the next page load says ready again and gets everything.
            Debug.WriteLine("CellGlide: map: message not posted: " + e.Message);
        }
    }

    // ---- Theme and motion ----

    void ApplyTheme()
    {
        var dark = ActualTheme != ElementTheme.Light;
        var (r, g, b) = GlobeLink.Background(dark);
        var color = Windows.UI.Color.FromArgb(255, r, g, b);
        // The globe's own clear colour behind the whole page, so its square doesn't show (as on the Mac).
        Background = new SolidColorBrush(color);
        if (_web is { } web)
        {
            web.DefaultBackgroundColor = color;
        }
        _link.SetTheme(dark);
    }

    void ApplyMotion()
    {
        bool animations;
        try
        {
            animations = _ui.AnimationsEnabled;
        }
        catch (Exception)
        {
            animations = true;
        }
        _link.SetMotion(!animations);
        GlobeHost.OpacityTransition = animations ? new ScalarTransition { Duration = TimeSpan.FromSeconds(0.4) } : null;
    }

    // ---- Layout (spec §3.1) ----

    void Layout()
    {
        var width = ActualWidth;
        var height = ActualHeight;
        if (width <= 0 || height <= 0)
        {
            return;
        }
        var wide = width >= GlobeLink.WideFrom;
        var side = wide ? GlobeLink.WideSide(width, height) : GlobeLink.NarrowSide(width);
        GlobeHost.Width = side;
        GlobeHost.Height = side;
        GlobeBlock.Width = side;
        if (_wide == wide)
        {
            return;
        }
        _wide = wide;
        if (wide)
        {
            // Side by side: the page itself does not scroll; the list does.
            Scroller.VerticalScrollMode = ScrollMode.Disabled;
            Scroller.VerticalScrollBarVisibility = ScrollBarVisibility.Disabled;
            Body.ColumnSpacing = 24;
            Body.RowSpacing = 0;
            TopRow.Height = new GridLength(1, GridUnitType.Star);
            Place(GlobeBlock, row: 0, column: 0, span: 1);
            Place(Details, row: 0, column: 1, span: 1);
            GlobeBlock.HorizontalAlignment = HorizontalAlignment.Left;
            ListScroller.VerticalScrollMode = ScrollMode.Enabled;
            ListScroller.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
            MessageBlock.VerticalAlignment = VerticalAlignment.Center;
        }
        else
        {
            // One above the other: the whole page scrolls.
            Scroller.VerticalScrollMode = ScrollMode.Enabled;
            Scroller.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
            Body.ColumnSpacing = 0;
            Body.RowSpacing = 24;
            TopRow.Height = GridLength.Auto;
            Place(GlobeBlock, row: 0, column: 0, span: 2);
            Place(Details, row: 1, column: 0, span: 2);
            GlobeBlock.HorizontalAlignment = HorizontalAlignment.Center;
            ListScroller.VerticalScrollMode = ScrollMode.Disabled;
            ListScroller.VerticalScrollBarVisibility = ScrollBarVisibility.Disabled;
            MessageBlock.VerticalAlignment = VerticalAlignment.Top;
        }
    }

    static void Place(FrameworkElement element, int row, int column, int span)
    {
        Grid.SetRow(element, row);
        Grid.SetColumn(element, column);
        Grid.SetColumnSpan(element, span);
    }

    // ---- The list ----

    void OnChanged(object? sender, PropertyChangedEventArgs e) => Render();

    void Render()
    {
        var phase = Map.Phase;
        var listed = phase is MapPhase.Live or MapPhase.Idle;
        // Unknown while there is no location data.
        var located = phase is not (MapPhase.Loading or MapPhase.Failed);
        GlobeHost.Opacity = located ? 1 : 0.55;

        ExitsTitle.Text = Map.ExitsTitle;
        if (_exits is null || !_exits.SequenceEqual(Map.Exits) || ExitRows.Tag is not bool shownLocated || shownLocated != located)
        {
            _exits = Map.Exits;
            ExitRows.Tag = located;
            ExitRows.Children.Clear();
            foreach (var exit in Map.Exits)
            {
                ExitRows.Children.Add(ExitRow(exit, located));
            }
        }
        var notes = Map.Notes;
        NotesCard.Visibility = Show.Visible(notes.Count > 0);
        NoteTitle.Text = notes.Count > 0 ? notes[0] : "";
        NoteDetail.Text = notes.Count > 1 ? notes[1] : "";
        NoteDetail.Visibility = Show.Visible(notes.Count > 1);

        ServicesHeader.Visibility = Show.Visible(listed);
        ListScroller.Visibility = Show.Visible(listed);
        ServicesTitle.Text = Map.ServicesTitle;
        ServicesCount.Text = Map.Rows.Count.ToString(CultureInfo.CurrentCulture);

        MessageBlock.Visibility = Show.Visible(!listed);
        Progress.Visibility = Show.Visible(phase == MapPhase.Loading && Map.Progress is not null);
        Progress.Value = Map.Progress ?? 0;
        MessageText.Text = Map.Message ?? "";
        DetailText.Text = Map.Detail ?? "";
        DetailText.Visibility = Show.Visible(Map.Detail);
        RetryButton.Content = Map.Retry ?? "";
        RetryButton.Visibility = Show.Visible(Map.Retry);

        CreditLink.Content = Map.Credit;
        CreditLink.NavigateUri = Uri.TryCreate(Map.CreditUrl, UriKind.Absolute, out var credit) && credit.Scheme == Uri.UriSchemeHttps ? credit : null;
        CreditLink.Visibility = Show.Visible(Map.Credit);
        if (Missing.Visibility == Visibility.Visible && Map.WebviewMissing.Length > 0)
        {
            Missing.Text = Map.WebviewMissing;
        }
    }

    /// <summary>A way out: the blue line, its name and where it is (a dash until known).</summary>
    static Grid ExitRow(ExitRowView exit, bool located)
    {
        var row = new Grid { ColumnSpacing = 8 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(14) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(44) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var line = new Rectangle { Width = 14, Height = 2, RadiusX = 1, RadiusY = 1, VerticalAlignment = VerticalAlignment.Center, Fill = Show.Brush(Tone.Blue) };
        var label = new TextBlock { Text = exit.Label, FontSize = 13, Style = Show.ThemeStyle("SecondaryText") };
        var location = new TextBlock
        {
            Text = located ? exit.Location ?? "—" : "—",
            FontSize = 13,
            TextTrimming = TextTrimming.CharacterEllipsis,
            TextWrapping = TextWrapping.NoWrap,
        };
        Grid.SetColumn(label, 1);
        Grid.SetColumn(location, 2);
        row.Children.Add(line);
        row.Children.Add(label);
        row.Children.Add(location);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(row, exit.Label + " " + location.Text);
        return row;
    }

    void OnRowsChanged(object? sender, NotifyCollectionChangedEventArgs e)
    {
        ServicesCount.Text = Map.Rows.Count.ToString(CultureInfo.CurrentCulture);
        // The hovered row went away without the pointer leaving it: nothing is highlighted any more.
        if (_hovered is { } id && !Map.Rows.Any(r => r.Id == id))
        {
            _hovered = null;
            Map.Highlight(null);
        }
    }

    /// <summary>Hover: the place is highlighted on the globe, which does not turn (the Mac's onHover).</summary>
    void OnRowEntered(object sender, PointerRoutedEventArgs e)
    {
        if (sender is Button { DataContext: MapRowItem item } row)
        {
            SetHover(row, true);
            _hovered = item.Id;
            Map.Highlight(item.Id);
        }
    }

    void OnRowExited(object sender, PointerRoutedEventArgs e)
    {
        if (sender is Button { DataContext: MapRowItem item } row)
        {
            SetHover(row, false);
            if (_hovered == item.Id)
            {
                _hovered = null;
                Map.Highlight(null);
            }
        }
    }

    /// <summary>A click, Enter or Space on a row: the globe turns to that place (the Mac's row Button).</summary>
    void OnRowClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button { DataContext: MapRowItem item })
        {
            Map.Focus(item.Id);
        }
    }

    static void SetHover(Button row, bool on)
    {
        if (row.Content is Grid grid && grid.Children.Count > 0 && grid.Children[0] is Border hover)
        {
            hover.Opacity = on ? 1 : 0;
        }
    }

    void OnRetryClick(object sender, RoutedEventArgs e) => Map.Start();
}
